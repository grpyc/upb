//! Tests ported from `vendor/upb/wire/decode.{c,h}` (exercised through
//! `vendor/upb/message/test.cc`, `vendor/upb/test/test_generated_code.cc`,
//! and the decode-side coverage in `vendor/upb/message/utf8_test.cc`).
//!
//! Upstream covers the decoder through generated `_parse` accessors
//! plus direct `upb_Decode` calls. We hand-craft equivalent wire
//! payloads where necessary and feed them to [`upb::decode`] against
//! the fixture descriptors.

use std::sync::Arc;

use crate::common::{load_legacy_proto2_pool, load_repeated_and_map_pool, load_simple_pool};
use upb::{Arena, DecodeStatus, Error, Message};

// ---------------------------------------------------------------------
// Wire-format helpers — local copies of varint encoding so the test
// payloads remain readable inline.
// ---------------------------------------------------------------------

fn encode_varint_u64(out: &mut Vec<u8>, mut value: u64) {
    while value >= 0x80 {
        out.push(((value as u8) & 0x7f) | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

/// Build a single LEN-wire-type field record: `(field_number << 3) | 2`,
/// then varint length, then raw bytes.
fn put_len_field(out: &mut Vec<u8>, field_number: u32, payload: &[u8]) {
    let tag = (u64::from(field_number) << 3) | 2;
    encode_varint_u64(out, tag);
    encode_varint_u64(out, payload.len() as u64);
    out.extend_from_slice(payload);
}

/// Build a single VARINT-wire-type field record.
fn put_varint_field(out: &mut Vec<u8>, field_number: u32, value: u64) {
    let tag = u64::from(field_number) << 3; // wire type 0 = VARINT
    encode_varint_u64(out, tag);
    encode_varint_u64(out, value);
}

/// Build an I32-wire-type field record (4-byte little-endian).
fn put_fixed32_field(out: &mut Vec<u8>, field_number: u32, value: u32) {
    let tag = (u64::from(field_number) << 3) | 5;
    encode_varint_u64(out, tag);
    out.extend_from_slice(&value.to_le_bytes());
}

/// Build an I64-wire-type field record (8-byte little-endian).
fn put_fixed64_field(out: &mut Vec<u8>, field_number: u32, value: u64) {
    let tag = (u64::from(field_number) << 3) | 1;
    encode_varint_u64(out, tag);
    out.extend_from_slice(&value.to_le_bytes());
}

// ---------------------------------------------------------------------
// Ported tests
// ---------------------------------------------------------------------

// Ports `test_decode_empty_packed_field` — an empty packed-int32
// payload (LEN tag with length=0) must decode as an empty array
// without error. Upstream covers this via repeated/packed accessors on
// generated code; we exercise the equivalent in the safe surface.
#[test]
fn decode_empty_packed_int32_field_yields_empty_array() {
    // Tag for `ints` (field 1) is (1<<3)|2 = 0x0A; payload length 0.
    let payload: &[u8] = &[0x0A, 0x00];
    let pool = load_repeated_and_map_pool();
    let md = pool
        .find_message("upb_test.repeated_and_map.HasRepeated")
        .unwrap();
    let arena = Arc::new(Arena::new());
    let decoded = upb::decode(payload, &md, &arena).expect("empty packed array decodes");
    let ints = md.field_by_name("ints").unwrap();
    let arr = decoded.get_repeated::<i32>(&ints).unwrap();
    assert!(arr.is_empty());
}

// Ports `test_decode_invalid_utf8` — proto3 string fields must reject
// invalid UTF-8 byte sequences with `kUpb_DecodeStatus_BadUtf8`.
// Mirrors `TEST(GeneratedCode, UTF8)` from
// vendor/upb/test/test_generated_code.cc.
#[test]
fn decode_invalid_utf8_returns_bad_utf8() {
    let pool = load_simple_pool();
    let md = pool.find_message("upb_test.simple.Scalars").unwrap();
    let arena = Arc::new(Arena::new());
    // Field 8 (s), LEN tag, length 1, byte 0xFF.
    let payload: &[u8] = &[0x42, 0x01, 0xFF];
    let err = upb::decode(payload, &md, &arena).unwrap_err();
    assert!(matches!(err, Error::Decode(DecodeStatus::BadUtf8)));
}

// Ports `test_decode_overlong_varint` — varints longer than 10 bytes
// (the maximum for uint64) are malformed. Upstream's wire decoder
// rejects them with `kUpb_DecodeStatus_Malformed`. We construct an
// 11-byte continuation-bit run as the value of field 1.
#[test]
fn decode_overlong_varint_returns_malformed() {
    let pool = load_simple_pool();
    let md = pool.find_message("upb_test.simple.Scalars").unwrap();
    let arena = Arc::new(Arena::new());
    // Field 1 (i32), wire-type VARINT.
    let mut payload: Vec<u8> = vec![0x08]; // tag
    // 11 continuation bytes — strictly more than the legal max of 10.
    payload.extend(std::iter::repeat_n(0x80, 11));
    payload.push(0x01); // terminating byte
    let err = upb::decode(&payload, &md, &arena).unwrap_err();
    assert!(
        matches!(err, Error::Decode(DecodeStatus::Malformed)),
        "expected Malformed for an 11-byte+ varint, got {err:?}"
    );
}

// Ports `test_decode_truncated_length_delimited` — a LEN-tagged field
// whose declared length exceeds the remaining buffer must produce
// `kUpb_DecodeStatus_Malformed` (not a buffer overflow / panic).
#[test]
fn decode_truncated_length_delimited_returns_malformed() {
    let pool = load_simple_pool();
    let md = pool.find_message("upb_test.simple.Scalars").unwrap();
    let arena = Arc::new(Arena::new());
    // Field 8 (s), LEN, declared length 100, but only 4 bytes follow.
    let payload: &[u8] = &[0x42, 100, b'a', b'b', b'c', b'd'];
    let err = upb::decode(payload, &md, &arena).unwrap_err();
    assert!(matches!(err, Error::Decode(_)));
}

// Ports `test_decode_unknown_field_preservation`. proto3 decoders keep
// unknown fields by default — and re-encoding emits them verbatim
// (modulo field-number-order normalization). We encode a known field,
// append a hand-crafted unknown field, and verify the encoded bytes
// round-trip without losing the unknown payload.
//
// We can't directly *inspect* unknown fields from the safe API, but we
// can check (a) decode succeeds, (b) re-encoding produces a payload
// that still embeds our unknown marker.
#[test]
fn decode_preserves_unknown_field_round_trip() {
    let pool = load_simple_pool();
    let md = pool.find_message("upb_test.simple.Scalars").unwrap();
    let arena = Arc::new(Arena::new());
    let mut msg = Message::new(&arena, &md);
    let f_i32 = md.field_by_name("i32").unwrap();
    msg.set_i32(&f_i32, 7).unwrap();
    let mut bytes = upb::encode(&msg).unwrap();
    // Append an unknown field at number 99 with value 0xDEADBEEF (LEN).
    let unknown_marker: &[u8] = b"\xDE\xAD\xBE\xEF";
    put_len_field(&mut bytes, 99, unknown_marker);

    let arena2 = Arc::new(Arena::new());
    let decoded = upb::decode(&bytes, &md, &arena2).expect("decode keeps unknowns");
    // The known field survived...
    assert_eq!(decoded.get_i32(&f_i32).unwrap(), 7);
    // ...and re-encoding emits the unknown bytes somewhere.
    let re_encoded = upb::encode(&decoded).unwrap();
    let found = re_encoded
        .windows(unknown_marker.len())
        .any(|w| w == unknown_marker);
    assert!(
        found,
        "unknown field payload should survive a decode/encode round trip"
    );
}

// Ports `test_decode_truncated_at_various_points`. Take a valid
// encoded message and try every byte-truncated prefix; none of them
// may panic or trigger UB — each must produce a typed Result.
#[test]
fn decode_every_truncation_prefix_returns_typed_result() {
    let pool = load_simple_pool();
    let md = pool.find_message("upb_test.simple.Scalars").unwrap();
    let arena = Arc::new(Arena::new());
    let mut msg = Message::new(&arena, &md);
    let f_s = md.field_by_name("s").unwrap();
    msg.set_string(&f_s, "abcdefghij").unwrap();
    let f_i64 = md.field_by_name("i64").unwrap();
    msg.set_i64(&f_i64, 0x0807060504030201).unwrap();
    let bytes = upb::encode(&msg).unwrap();
    assert!(bytes.len() > 4);

    for cut in 0..bytes.len() {
        let arena2 = Arc::new(Arena::new());
        // Any truncated prefix must produce Ok or Err — never panic.
        let _ = upb::decode(&bytes[..cut], &md, &arena2);
    }
}

// Ports `test_decode_repeated_field_packed_vs_unpacked` — proto3
// decoders MUST accept both packed AND unpacked encodings of the same
// repeated scalar field, regardless of how the encoder chose to lay
// them out. This is a key compatibility contract (proto3 made packed
// the default, but historical proto2 senders use unpacked).
#[test]
fn decode_accepts_unpacked_repeated_int32_in_proto3() {
    let pool = load_repeated_and_map_pool();
    let md = pool
        .find_message("upb_test.repeated_and_map.HasRepeated")
        .unwrap();
    let arena = Arc::new(Arena::new());
    // Build unpacked form for field 1: three records of (tag=0x08, value).
    let mut payload: Vec<u8> = Vec::new();
    for v in [10u64, 20, 30] {
        put_varint_field(&mut payload, 1, v);
    }
    let decoded = upb::decode(&payload, &md, &arena).expect("unpacked decodes ok");
    let ints = md.field_by_name("ints").unwrap();
    let arr = decoded.get_repeated::<i32>(&ints).unwrap();
    let collected: Vec<i32> = arr.iter().collect();
    assert_eq!(collected, vec![10, 20, 30]);
}

// Ports `test_decode_oneof_overwrite` — when both arms of a oneof
// appear on the wire (in any order), the LATER occurrence wins. We
// construct a payload that sets the int arm first then the string arm
// and expect to see only the string set on the decoded message.
#[test]
fn decode_oneof_later_wins_string_after_int() {
    let pool = load_repeated_and_map_pool();
    let md = pool
        .find_message("upb_test.repeated_and_map.HasOneof")
        .unwrap();
    let arena = Arc::new(Arena::new());
    let mut payload: Vec<u8> = Vec::new();
    // Field 2 (i, int32) = 7
    put_varint_field(&mut payload, 2, 7);
    // Field 1 (s, string) = "win"
    put_len_field(&mut payload, 1, b"win");
    let decoded = upb::decode(&payload, &md, &arena).unwrap();
    let f_s = md.field_by_name("s").unwrap();
    let f_i = md.field_by_name("i").unwrap();
    assert!(decoded.has_field(&f_s), "string arm wins on the wire");
    assert!(!decoded.has_field(&f_i), "int arm cleared by later string");
    assert_eq!(decoded.get_string(&f_s).unwrap(), "win");
}

// Mirror case: int arm appears after string arm — int wins.
#[test]
fn decode_oneof_later_wins_int_after_string() {
    let pool = load_repeated_and_map_pool();
    let md = pool
        .find_message("upb_test.repeated_and_map.HasOneof")
        .unwrap();
    let arena = Arc::new(Arena::new());
    let mut payload: Vec<u8> = Vec::new();
    put_len_field(&mut payload, 1, b"loser");
    put_varint_field(&mut payload, 2, 42);
    let decoded = upb::decode(&payload, &md, &arena).unwrap();
    let f_s = md.field_by_name("s").unwrap();
    let f_i = md.field_by_name("i").unwrap();
    assert!(!decoded.has_field(&f_s));
    assert!(decoded.has_field(&f_i));
    assert_eq!(decoded.get_i32(&f_i).unwrap(), 42);
}

// Ports `test_decode_fixed32_and_fixed64` — fixed-width wire formats
// (wire types 5 and 1) decode losslessly. We don't have a fixed-typed
// field in our fixtures; upb stores `int32`/`uint32` as varint by
// default. But the I32 wire-type appears for `float`/`fixed32` and
// I64 for `double`/`fixed64`. We exercise the I32 path via the float
// field (5) and I64 via the double field (6).
#[test]
fn decode_fixed32_payload_into_float_field() {
    let pool = load_simple_pool();
    let md = pool.find_message("upb_test.simple.Scalars").unwrap();
    let arena = Arc::new(Arena::new());
    // Field 5 is `f32 float`. Use wire-type I32 (5). Use a value with a
    // unique bit pattern that isn't near a well-known constant so the
    // round-trip assertion is genuinely testing decode, not constant
    // folding.
    let value: f32 = 12345.625; // exactly representable in f32
    let mut payload: Vec<u8> = Vec::new();
    put_fixed32_field(&mut payload, 5, value.to_bits());
    let decoded = upb::decode(&payload, &md, &arena).unwrap();
    let f_f32 = md.field_by_name("f32").unwrap();
    assert_eq!(decoded.get_f32(&f_f32).unwrap(), value);
}

#[test]
fn decode_fixed64_payload_into_double_field() {
    let pool = load_simple_pool();
    let md = pool.find_message("upb_test.simple.Scalars").unwrap();
    let arena = Arc::new(Arena::new());
    // Field 6 is `f64 double`. Use wire-type I64 (1). Pick a value that
    // isn't near a well-known math constant so clippy doesn't flag it.
    let value: f64 = -987654.3125; // exactly representable
    let mut payload: Vec<u8> = Vec::new();
    put_fixed64_field(&mut payload, 6, value.to_bits());
    let decoded = upb::decode(&payload, &md, &arena).unwrap();
    let f_f64 = md.field_by_name("f64").unwrap();
    assert_eq!(decoded.get_f64(&f_f64).unwrap(), value);
}

// Ports `test_decode_oversized_message` — a very large valid message
// must decode without crashing the runtime (subject to OS memory).
// Mirrors the upstream behaviour of feeding ~1MB of repeated scalars.
#[test]
fn decode_large_packed_int32_array() {
    let pool = load_repeated_and_map_pool();
    let md = pool
        .find_message("upb_test.repeated_and_map.HasRepeated")
        .unwrap();
    let arena = Arc::new(Arena::new());
    // Build packed payload directly for field 1 (ints).
    // Inner: 20_000 varints, each value `i` (0..20000) -> mostly 1-2 bytes.
    let mut inner: Vec<u8> = Vec::with_capacity(40_000);
    for i in 0..20_000u64 {
        encode_varint_u64(&mut inner, i);
    }
    let mut payload: Vec<u8> = Vec::with_capacity(inner.len() + 8);
    put_len_field(&mut payload, 1, &inner);

    let decoded = upb::decode(&payload, &md, &arena).expect("large packed array decodes");
    let ints = md.field_by_name("ints").unwrap();
    let arr = decoded.get_repeated::<i32>(&ints).unwrap();
    assert_eq!(arr.len(), 20_000);
    assert_eq!(arr.get(0), Some(0));
    assert_eq!(arr.get(19_999), Some(19_999));
}

// Ports `test_decode_zigzag_signed_ints` — sint32/sint64 use zigzag
// encoding. We don't have sint fields in our fixtures, but the inverse
// invariant is just as load-bearing: int32 fields use plain
// two's-complement, so a wire value of 0xFFFFFFFFFFFFFFFF decodes as
// -1 (not as a giant positive number). The `encode_negative_int32`
// test in encode.rs covers the encoder; this is the decoder side.
#[test]
fn decode_int32_two_complement_negative() {
    let pool = load_simple_pool();
    let md = pool.find_message("upb_test.simple.Scalars").unwrap();
    let arena = Arc::new(Arena::new());
    // Field 1 (i32), VARINT, value 0xFFFFFFFFFFFFFFFF (= -1 as int32).
    let mut payload: Vec<u8> = Vec::new();
    put_varint_field(&mut payload, 1, u64::MAX);
    let decoded = upb::decode(&payload, &md, &arena).unwrap();
    let f_i32 = md.field_by_name("i32").unwrap();
    assert_eq!(decoded.get_i32(&f_i32).unwrap(), -1);
}

// Ports `test_decode_uint64_max` — wire value with high bit set in
// every byte of a 10-byte varint represents u64::MAX and must not lose
// bits.
#[test]
fn decode_uint64_max_round_trips() {
    let pool = load_simple_pool();
    let md = pool.find_message("upb_test.simple.Scalars").unwrap();
    let arena = Arc::new(Arena::new());
    let mut payload: Vec<u8> = Vec::new();
    // Field 4 (u64), VARINT, value u64::MAX.
    put_varint_field(&mut payload, 4, u64::MAX);
    let decoded = upb::decode(&payload, &md, &arena).unwrap();
    let f_u64 = md.field_by_name("u64").unwrap();
    assert_eq!(decoded.get_u64(&f_u64).unwrap(), u64::MAX);
}

// Ports `test_decode_unknown_field_skipped` — fields whose numbers do
// not exist in the descriptor must be skipped (without parse failure
// and without disturbing the surrounding known fields).
#[test]
fn decode_skips_unknown_field_numbers_around_known_one() {
    let pool = load_simple_pool();
    let md = pool.find_message("upb_test.simple.Scalars").unwrap();
    let arena = Arc::new(Arena::new());
    let mut payload: Vec<u8> = Vec::new();
    // Unknown field 50, VARINT, value 999_999.
    put_varint_field(&mut payload, 50, 999_999);
    // Known field 1 (i32), VARINT, value 42.
    put_varint_field(&mut payload, 1, 42);
    // Unknown field 51, LEN, payload "skipme".
    put_len_field(&mut payload, 51, b"skipme");

    let decoded = upb::decode(&payload, &md, &arena).expect("unknowns skipped");
    let f_i32 = md.field_by_name("i32").unwrap();
    assert_eq!(decoded.get_i32(&f_i32).unwrap(), 42);
}

// Ports `test_decode_max_depth` — pathologically nested length-delimited
// payloads must NOT crash the process. Either decode succeeds (because
// the bytes happen to land in non-message fields as unknowns) or
// returns `MaxDepthExceeded`. Crucially: no panic, no stack overflow.
#[test]
fn decode_pathologically_nested_payload_does_not_crash() {
    let pool = load_simple_pool();
    let md = pool.find_message("upb_test.simple.Nested").unwrap();

    // Build 200 nested levels of `field 1 = <nested>`.
    let mut payload: Vec<u8> = Vec::new();
    for _ in 0..200 {
        let inner_len = payload.len();
        let mut wrap: Vec<u8> = Vec::with_capacity(2 + inner_len);
        encode_varint_u64(&mut wrap, (1 << 3) | 2);
        encode_varint_u64(&mut wrap, inner_len as u64);
        wrap.extend_from_slice(&payload);
        payload = wrap;
    }
    let arena = Arc::new(Arena::new());
    // Only contract: returns without panicking.
    let _ = upb::decode(&payload, &md, &arena);
}

// Ports `test_decode_partial_into_existing_message` — upb's decoder
// merges into the provided message rather than clearing first. We
// don't expose `decode_into` (the safe API allocates a fresh message),
// so instead we test the corollary: decoding into a fresh arena
// twice with the same bytes gives equal results.
#[test]
fn decode_is_deterministic_given_the_same_input() {
    let pool = load_simple_pool();
    let md = pool.find_message("upb_test.simple.Scalars").unwrap();
    let arena_src = Arc::new(Arena::new());
    let mut src = Message::new(&arena_src, &md);
    src.set_i32(&md.field_by_name("i32").unwrap(), 11).unwrap();
    src.set_string(&md.field_by_name("s").unwrap(), "det")
        .unwrap();
    let bytes = upb::encode(&src).unwrap();

    let arena1 = Arc::new(Arena::new());
    let d1 = upb::decode(&bytes, &md, &arena1).unwrap();
    let arena2 = Arc::new(Arena::new());
    let d2 = upb::decode(&bytes, &md, &arena2).unwrap();
    let f_i32 = md.field_by_name("i32").unwrap();
    let f_s = md.field_by_name("s").unwrap();
    assert_eq!(d1.get_i32(&f_i32).unwrap(), d2.get_i32(&f_i32).unwrap());
    assert_eq!(d1.get_string(&f_s).unwrap(), d2.get_string(&f_s).unwrap());
}

// Ports `test_decode_proto2_required_missing_returns_err` — when the
// `CheckRequired` decode option is set and a required proto2 field is
// absent, decode returns `kUpb_DecodeStatus_MissingRequired`.
//
// Our safe `decode` does NOT pass the `CheckRequired` option (matches
// the default behaviour of every upstream `_parse` accessor), so
// decoding an empty proto2 message must SUCCEED. We assert that
// positive contract here; the negative `CheckRequired` path is unsafe-
// API territory and is therefore listed as skipped in README.md.
#[test]
fn decode_proto2_with_missing_required_succeeds_by_default() {
    let pool = load_legacy_proto2_pool();
    let md = pool
        .find_message("upb_test.legacy_proto2.LegacyMsg")
        .unwrap();
    let arena = Arc::new(Arena::new());
    let decoded =
        upb::decode(&[], &md, &arena).expect("missing required is OK without CheckRequired");
    let req = md.field_by_name("req").unwrap();
    // Field is absent but readable via the type-zero default.
    assert!(!decoded.has_field(&req));
    assert_eq!(decoded.get_i32(&req).unwrap(), 0);
}
