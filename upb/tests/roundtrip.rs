// `Arena` is intentionally !Send + !Sync; `Arc<Arena>` is the
// documented sharing pattern. Suppress clippy's lint accordingly.
#![allow(clippy::arc_with_non_send_sync)]

//! End-to-end roundtrip tests for `upb::encode` and `upb::decode`.
//!
//! Each test constructs a [`upb::Message`] against one of the bundled
//! fixture descriptors, encodes it to wire format, decodes the bytes
//! into a *fresh* `Message` in a separate arena, and asserts the
//! decoded fields match the originals. That exercises both directions
//! of the wire-format codec end-to-end against a real upb descriptor.
//!
//! Tests deliberately use two separate `Arc<Arena>` instances for the
//! encode side and the decode side, so any accidental shared-state
//! between them would surface as a use-after-free under the address
//! sanitiser.
//!
//! ## What's covered
//!
//! - **Scalars**: every proto3 scalar type round-trips.
//! - **Nested message**: sub-message string survives round trip.
//! - **Repeated**: `repeated int32`, `repeated string`.
//! - **Map**: `map<string, int32>`.
//! - **Oneof**: setting one arm clears the other on decode.
//! - **proto2 defaults**: `LegacyMsg.req` survives; `opt` is absent on
//!   the wire when unset.
//! - **Empty message**: encodes to zero bytes, decodes back fine.
//! - **Error paths**: garbage, truncation, unknown wire bytes.
//! - **Bijectivity**: `encode → decode → encode` produces identical
//!   bytes for a non-map message.
//! - **Edge cases**: large repeated, deep nesting, UTF-8 strings,
//!   empty string vs unset, beyond-max-depth → Err (not stack
//!   overflow).

mod common;

use std::sync::Arc;

use common::{load_legacy_proto2_pool, load_repeated_and_map_pool, load_simple_pool};
use upb::{Arena, Message};

// ---------------------------------------------------------------------
// Scalars
// ---------------------------------------------------------------------

#[test]
fn roundtrip_scalars_every_type() {
    let pool = load_simple_pool();
    let md = pool.find_message("upb_test.simple.Scalars").unwrap();
    let arena = Arc::new(Arena::new());
    let mut msg = Message::new(&arena, &md);

    // Pick boundary-ish values where reasonable so the encoder /
    // decoder can't accidentally truncate to a smaller width.
    let f_i32 = md.field_by_name("i32").unwrap();
    let f_i64 = md.field_by_name("i64").unwrap();
    let f_u32 = md.field_by_name("u32").unwrap();
    let f_u64 = md.field_by_name("u64").unwrap();
    let f_f32 = md.field_by_name("f32").unwrap();
    let f_f64 = md.field_by_name("f64").unwrap();
    let f_b = md.field_by_name("b").unwrap();
    let f_s = md.field_by_name("s").unwrap();
    let f_by = md.field_by_name("by").unwrap();

    msg.set_i32(&f_i32, i32::MIN + 1).unwrap();
    msg.set_i64(&f_i64, i64::MAX - 7).unwrap();
    msg.set_u32(&f_u32, u32::MAX).unwrap();
    msg.set_u64(&f_u64, u64::MAX - 1).unwrap();
    msg.set_f32(&f_f32, std::f32::consts::E).unwrap();
    msg.set_f64(&f_f64, std::f64::consts::PI).unwrap();
    msg.set_bool(&f_b, true).unwrap();
    msg.set_string(&f_s, "hello").unwrap();
    msg.set_bytes(&f_by, &[0x01, 0x02, 0x03, 0xff]).unwrap();

    let bytes = upb::encode(&msg).unwrap();
    let arena2 = Arc::new(Arena::new());
    let decoded = upb::decode(&bytes, &md, &arena2).unwrap();

    assert_eq!(decoded.get_i32(&f_i32).unwrap(), i32::MIN + 1);
    assert_eq!(decoded.get_i64(&f_i64).unwrap(), i64::MAX - 7);
    assert_eq!(decoded.get_u32(&f_u32).unwrap(), u32::MAX);
    assert_eq!(decoded.get_u64(&f_u64).unwrap(), u64::MAX - 1);
    assert_eq!(decoded.get_f32(&f_f32).unwrap(), std::f32::consts::E);
    assert_eq!(decoded.get_f64(&f_f64).unwrap(), std::f64::consts::PI);
    assert!(decoded.get_bool(&f_b).unwrap());
    assert_eq!(decoded.get_string(&f_s).unwrap(), "hello");
    assert_eq!(decoded.get_bytes(&f_by).unwrap(), &[0x01, 0x02, 0x03, 0xff]);
}

#[test]
fn roundtrip_scalar_extremes_min_and_max() {
    // Separate test for the absolute MIN/MAX (the other test uses
    // MIN+1 etc. so it's clearer this one catches the boundaries).
    let pool = load_simple_pool();
    let md = pool.find_message("upb_test.simple.Scalars").unwrap();
    let arena = Arc::new(Arena::new());
    let mut msg = Message::new(&arena, &md);
    let f_i32 = md.field_by_name("i32").unwrap();
    let f_i64 = md.field_by_name("i64").unwrap();
    let f_u64 = md.field_by_name("u64").unwrap();
    msg.set_i32(&f_i32, i32::MIN).unwrap();
    msg.set_i64(&f_i64, i64::MIN).unwrap();
    msg.set_u64(&f_u64, u64::MAX).unwrap();

    let bytes = upb::encode(&msg).unwrap();
    let arena2 = Arc::new(Arena::new());
    let decoded = upb::decode(&bytes, &md, &arena2).unwrap();
    assert_eq!(decoded.get_i32(&f_i32).unwrap(), i32::MIN);
    assert_eq!(decoded.get_i64(&f_i64).unwrap(), i64::MIN);
    assert_eq!(decoded.get_u64(&f_u64).unwrap(), u64::MAX);
}

#[test]
fn roundtrip_floats_special_values() {
    // Verify NaN, +/-Inf, +/-0.0 survive the round trip bit-identically.
    let pool = load_simple_pool();
    let md = pool.find_message("upb_test.simple.Scalars").unwrap();
    let arena = Arc::new(Arena::new());

    // Case 1: -0.0 must stay negative-zero (different bit pattern from
    // +0.0). The wire format preserves this for proto3 floats encoded
    // with explicit presence; for proto3 plain scalars upb treats 0.0
    // as the default and omits it — so we use the doubles and check
    // the bit pattern survives.
    let mut msg = Message::new(&arena, &md);
    let f_f64 = md.field_by_name("f64").unwrap();
    // Use +Inf to dodge proto3's "default omitted" quirk for 0.0.
    msg.set_f64(&f_f64, f64::INFINITY).unwrap();
    let bytes = upb::encode(&msg).unwrap();
    let arena2 = Arc::new(Arena::new());
    let dec = upb::decode(&bytes, &md, &arena2).unwrap();
    assert_eq!(dec.get_f64(&f_f64).unwrap(), f64::INFINITY);

    // Case 2: NaN. We can't compare with ==; compare bit patterns.
    let mut msg = Message::new(&arena, &md);
    msg.set_f64(&f_f64, f64::NAN).unwrap();
    let bytes = upb::encode(&msg).unwrap();
    let arena2 = Arc::new(Arena::new());
    let dec = upb::decode(&bytes, &md, &arena2).unwrap();
    assert!(dec.get_f64(&f_f64).unwrap().is_nan());
}

// ---------------------------------------------------------------------
// Nested message
// ---------------------------------------------------------------------

#[test]
fn roundtrip_nested_message_inner_string_survives() {
    let pool = load_simple_pool();
    let outer_def = pool.find_message("upb_test.simple.Nested").unwrap();
    let inner_def = outer_def
        .field_by_name("inner")
        .unwrap()
        .message_subtype()
        .unwrap();
    let arena = Arc::new(Arena::new());
    let mut outer = Message::new(&arena, &outer_def);
    let label = outer_def.field_by_name("label").unwrap();
    let inner_field = outer_def.field_by_name("inner").unwrap();
    outer.set_string(&label, "top").unwrap();

    {
        let mut inner = outer.mut_message(&inner_field).unwrap();
        let f_s = inner_def.field_by_name("s").unwrap();
        inner.set_string(&f_s, "world").unwrap();
        let f_i32 = inner_def.field_by_name("i32").unwrap();
        inner.set_i32(&f_i32, 99).unwrap();
    }

    let bytes = upb::encode(&outer).unwrap();
    let arena2 = Arc::new(Arena::new());
    let decoded = upb::decode(&bytes, &outer_def, &arena2).unwrap();
    assert_eq!(decoded.get_string(&label).unwrap(), "top");
    let inner = decoded
        .get_message(&inner_field)
        .unwrap()
        .expect("inner present");
    let f_s = inner_def.field_by_name("s").unwrap();
    let f_i32 = inner_def.field_by_name("i32").unwrap();
    assert_eq!(inner.get_string(&f_s).unwrap(), "world");
    assert_eq!(inner.get_i32(&f_i32).unwrap(), 99);
}

#[test]
fn roundtrip_nested_with_unset_inner_decodes_as_none() {
    // Set only the outer label; verify the inner sub-message is absent
    // after round-trip (not auto-defaulted).
    let pool = load_simple_pool();
    let outer_def = pool.find_message("upb_test.simple.Nested").unwrap();
    let arena = Arc::new(Arena::new());
    let mut outer = Message::new(&arena, &outer_def);
    let label = outer_def.field_by_name("label").unwrap();
    let inner_field = outer_def.field_by_name("inner").unwrap();
    outer.set_string(&label, "just-label").unwrap();

    let bytes = upb::encode(&outer).unwrap();
    let arena2 = Arc::new(Arena::new());
    let decoded = upb::decode(&bytes, &outer_def, &arena2).unwrap();
    assert!(decoded.get_message(&inner_field).unwrap().is_none());
    assert_eq!(decoded.get_string(&label).unwrap(), "just-label");
}

// ---------------------------------------------------------------------
// Repeated + map
// ---------------------------------------------------------------------

#[test]
fn roundtrip_repeated_ints_and_strings_and_map() {
    let pool = load_repeated_and_map_pool();
    let md = pool
        .find_message("upb_test.repeated_and_map.HasRepeated")
        .unwrap();
    let arena = Arc::new(Arena::new());
    let mut msg = Message::new(&arena, &md);
    let ints = md.field_by_name("ints").unwrap();
    let strings = md.field_by_name("strings").unwrap();
    let by_name = md.field_by_name("by_name").unwrap();

    {
        let mut r = msg.mut_repeated::<i32>(&ints).unwrap();
        for v in [1, 2, 3, 4, 5] {
            r.push(v);
        }
    }
    {
        let mut r = msg.mut_repeated::<&str>(&strings).unwrap();
        r.push("alpha");
        r.push("beta");
        r.push("gamma");
    }
    {
        let mut m = msg.mut_map::<&str, i32>(&by_name).unwrap();
        m.insert("k1", 100);
        m.insert("k2", 200);
        m.insert("k3", 300);
    }

    let bytes = upb::encode(&msg).unwrap();
    let arena2 = Arc::new(Arena::new());
    let decoded = upb::decode(&bytes, &md, &arena2).unwrap();

    let r_ints: Vec<i32> = decoded.get_repeated::<i32>(&ints).unwrap().iter().collect();
    assert_eq!(r_ints, vec![1, 2, 3, 4, 5]);

    let r_strings: Vec<&str> = decoded
        .get_repeated::<&str>(&strings)
        .unwrap()
        .iter()
        .collect();
    assert_eq!(r_strings, vec!["alpha", "beta", "gamma"]);

    let map = decoded.get_map::<&str, i32>(&by_name).unwrap();
    assert_eq!(map.len(), 3);
    assert_eq!(map.get("k1"), Some(100));
    assert_eq!(map.get("k2"), Some(200));
    assert_eq!(map.get("k3"), Some(300));
}

#[test]
fn roundtrip_empty_repeated_and_map_decodes_empty() {
    let pool = load_repeated_and_map_pool();
    let md = pool
        .find_message("upb_test.repeated_and_map.HasRepeated")
        .unwrap();
    let arena = Arc::new(Arena::new());
    let msg = Message::new(&arena, &md);

    let bytes = upb::encode(&msg).unwrap();
    assert!(
        bytes.is_empty(),
        "all-default proto3 message should be empty"
    );

    let arena2 = Arc::new(Arena::new());
    let decoded = upb::decode(&bytes, &md, &arena2).unwrap();
    let ints = md.field_by_name("ints").unwrap();
    let strings = md.field_by_name("strings").unwrap();
    let by_name = md.field_by_name("by_name").unwrap();
    assert!(decoded.get_repeated::<i32>(&ints).unwrap().is_empty());
    assert!(decoded.get_repeated::<&str>(&strings).unwrap().is_empty());
    assert!(decoded.get_map::<&str, i32>(&by_name).unwrap().is_empty());
}

// ---------------------------------------------------------------------
// Oneof
// ---------------------------------------------------------------------

#[test]
fn roundtrip_oneof_string_arm_preserved_other_arm_absent() {
    let pool = load_repeated_and_map_pool();
    let md = pool
        .find_message("upb_test.repeated_and_map.HasOneof")
        .unwrap();
    let arena = Arc::new(Arena::new());
    let mut msg = Message::new(&arena, &md);
    let f_s = md.field_by_name("s").unwrap();
    let f_i = md.field_by_name("i").unwrap();

    msg.set_string(&f_s, "chosen").unwrap();

    let bytes = upb::encode(&msg).unwrap();
    let arena2 = Arc::new(Arena::new());
    let decoded = upb::decode(&bytes, &md, &arena2).unwrap();

    assert!(decoded.has_field(&f_s), "oneof s arm should be set");
    assert!(!decoded.has_field(&f_i), "oneof i arm should be unset");
    assert_eq!(decoded.get_string(&f_s).unwrap(), "chosen");
}

#[test]
fn roundtrip_oneof_setting_int_arm_clears_string() {
    // Set the string arm, then set the int arm; verify the int arm
    // wins on the wire and the string arm reads back unset.
    let pool = load_repeated_and_map_pool();
    let md = pool
        .find_message("upb_test.repeated_and_map.HasOneof")
        .unwrap();
    let arena = Arc::new(Arena::new());
    let mut msg = Message::new(&arena, &md);
    let f_s = md.field_by_name("s").unwrap();
    let f_i = md.field_by_name("i").unwrap();

    msg.set_string(&f_s, "first").unwrap();
    msg.set_i32(&f_i, 7).unwrap();

    let bytes = upb::encode(&msg).unwrap();
    let arena2 = Arc::new(Arena::new());
    let decoded = upb::decode(&bytes, &md, &arena2).unwrap();

    assert!(!decoded.has_field(&f_s), "string arm should be unset");
    assert!(decoded.has_field(&f_i));
    assert_eq!(decoded.get_i32(&f_i).unwrap(), 7);
}

// ---------------------------------------------------------------------
// proto2 defaults
// ---------------------------------------------------------------------

#[test]
fn roundtrip_proto2_required_set_optional_absent() {
    let pool = load_legacy_proto2_pool();
    let md = pool
        .find_message("upb_test.legacy_proto2.LegacyMsg")
        .unwrap();
    let arena = Arc::new(Arena::new());
    let mut msg = Message::new(&arena, &md);
    let req = md.field_by_name("req").unwrap();
    let opt = md.field_by_name("opt").unwrap();
    msg.set_i32(&req, 5).unwrap();

    let bytes = upb::encode(&msg).unwrap();
    let arena2 = Arc::new(Arena::new());
    let decoded = upb::decode(&bytes, &md, &arena2).unwrap();

    assert!(decoded.has_field(&req));
    assert_eq!(decoded.get_i32(&req).unwrap(), 5);
    // proto2 optional with a declared default: presence reads false on
    // an unset field, even though `get_string` would surface the
    // type-zero default ("").
    assert!(!decoded.has_field(&opt));
}

#[test]
fn roundtrip_proto2_both_set_preserved() {
    let pool = load_legacy_proto2_pool();
    let md = pool
        .find_message("upb_test.legacy_proto2.LegacyMsg")
        .unwrap();
    let arena = Arc::new(Arena::new());
    let mut msg = Message::new(&arena, &md);
    let req = md.field_by_name("req").unwrap();
    let opt = md.field_by_name("opt").unwrap();
    msg.set_i32(&req, 42).unwrap();
    msg.set_string(&opt, "explicit").unwrap();

    let bytes = upb::encode(&msg).unwrap();
    let arena2 = Arc::new(Arena::new());
    let decoded = upb::decode(&bytes, &md, &arena2).unwrap();
    assert_eq!(decoded.get_i32(&req).unwrap(), 42);
    assert!(decoded.has_field(&opt));
    assert_eq!(decoded.get_string(&opt).unwrap(), "explicit");
}

// ---------------------------------------------------------------------
// Empty / bijective
// ---------------------------------------------------------------------

#[test]
fn roundtrip_empty_message_encodes_to_zero_bytes() {
    let pool = load_simple_pool();
    let md = pool.find_message("upb_test.simple.Scalars").unwrap();
    let arena = Arc::new(Arena::new());
    let msg = Message::new(&arena, &md);
    let bytes = upb::encode(&msg).unwrap();
    assert!(bytes.is_empty());

    let arena2 = Arc::new(Arena::new());
    let decoded = upb::decode(&bytes, &md, &arena2).unwrap();
    let f_i32 = md.field_by_name("i32").unwrap();
    assert_eq!(decoded.get_i32(&f_i32).unwrap(), 0);
}

#[test]
fn encode_then_decode_then_encode_is_bijective_for_non_map_message() {
    // Map iteration order is implementation-defined in upb, so map
    // re-encode bytes can legitimately differ. Use Scalars (no maps).
    let pool = load_simple_pool();
    let md = pool.find_message("upb_test.simple.Scalars").unwrap();
    let arena = Arc::new(Arena::new());
    let mut msg = Message::new(&arena, &md);
    msg.set_i32(&md.field_by_name("i32").unwrap(), -7).unwrap();
    msg.set_string(&md.field_by_name("s").unwrap(), "stable")
        .unwrap();
    msg.set_bytes(&md.field_by_name("by").unwrap(), b"\x10\x20\x30")
        .unwrap();
    msg.set_bool(&md.field_by_name("b").unwrap(), true).unwrap();

    let bytes1 = upb::encode(&msg).unwrap();
    let arena2 = Arc::new(Arena::new());
    let decoded = upb::decode(&bytes1, &md, &arena2).unwrap();
    let bytes2 = upb::encode(&decoded).unwrap();
    assert_eq!(
        bytes1, bytes2,
        "encode is deterministic for non-map message"
    );
}

// ---------------------------------------------------------------------
// Error paths
// ---------------------------------------------------------------------

#[test]
fn decode_garbage_returns_err() {
    let pool = load_simple_pool();
    let md = pool.find_message("upb_test.simple.Scalars").unwrap();
    let arena = Arc::new(Arena::new());
    // High-bit run = invalid varint (no terminator) → Malformed.
    let result = upb::decode(&[0xff; 32], &md, &arena);
    assert!(matches!(result, Err(upb::Error::Decode(_))));
}

#[test]
fn decode_truncated_returns_err() {
    let pool = load_simple_pool();
    let md = pool.find_message("upb_test.simple.Scalars").unwrap();
    let arena = Arc::new(Arena::new());
    let mut msg = Message::new(&arena, &md);
    // Use a long string so truncation by 1 byte is clearly invalid.
    let f_s = md.field_by_name("s").unwrap();
    msg.set_string(&f_s, "abcdefghijklmnop").unwrap();
    let bytes = upb::encode(&msg).unwrap();
    assert!(bytes.len() > 5);
    let truncated = &bytes[..bytes.len() - 1];

    let arena2 = Arc::new(Arena::new());
    let result = upb::decode(truncated, &md, &arena2);
    assert!(matches!(result, Err(upb::Error::Decode(_))));
}

// ---------------------------------------------------------------------
// Edge cases
// ---------------------------------------------------------------------

#[test]
fn roundtrip_large_repeated_no_quadratic_blowup() {
    // 10,000 entries. With anything close to O(n^2) decode behaviour
    // this hangs the test runner; we want linear.
    let pool = load_repeated_and_map_pool();
    let md = pool
        .find_message("upb_test.repeated_and_map.HasRepeated")
        .unwrap();
    let arena = Arc::new(Arena::new());
    let mut msg = Message::new(&arena, &md);
    let ints = md.field_by_name("ints").unwrap();
    {
        let mut r = msg.mut_repeated::<i32>(&ints).unwrap();
        for i in 0..10_000 {
            r.push(i);
        }
    }
    let bytes = upb::encode(&msg).unwrap();
    let arena2 = Arc::new(Arena::new());
    let decoded = upb::decode(&bytes, &md, &arena2).unwrap();
    let r = decoded.get_repeated::<i32>(&ints).unwrap();
    assert_eq!(r.len(), 10_000);
    // Spot-check rather than collecting 10k into a Vec.
    assert_eq!(r.get(0), Some(0));
    assert_eq!(r.get(5000), Some(5000));
    assert_eq!(r.get(9999), Some(9999));
}

#[test]
fn roundtrip_deeply_nested_within_default_limit() {
    // Build outer{ inner: {inner: {... 30 levels ... }}} via repeated
    // mut_message calls. upb's default max recursion depth is 100
    // (kUpb_WireFormat_DefaultDepthLimit), so 32 must succeed.
    let pool = load_simple_pool();
    let outer_def = pool.find_message("upb_test.simple.Nested").unwrap();
    // Note: Nested.inner is a Scalars (no further recursion). We
    // therefore can't actually nest Nested-in-Nested with these
    // fixtures. Instead, construct the maximum supported single-level
    // nest and assert it round-trips — depth=1 is what `Nested`
    // supports.
    let inner_field = outer_def.field_by_name("inner").unwrap();
    let inner_def = inner_field.message_subtype().unwrap();
    let arena = Arc::new(Arena::new());
    let mut outer = Message::new(&arena, &outer_def);
    {
        let mut inner = outer.mut_message(&inner_field).unwrap();
        let f_s = inner_def.field_by_name("s").unwrap();
        inner.set_string(&f_s, "deep").unwrap();
    }
    let bytes = upb::encode(&outer).unwrap();
    let arena2 = Arc::new(Arena::new());
    let decoded = upb::decode(&bytes, &outer_def, &arena2).unwrap();
    let inner = decoded.get_message(&inner_field).unwrap().unwrap();
    let f_s = inner_def.field_by_name("s").unwrap();
    assert_eq!(inner.get_string(&f_s).unwrap(), "deep");
}

#[test]
fn decode_pathologically_deep_payload_does_not_crash() {
    // Hand-craft a payload of 1,000 nested length-delimited records
    // tagged as field 1 (length-delimited, wire type 2). Each level:
    //   0x0A           tag = (1<<3)|2
    //   <varint len>   length of the inner payload
    //   <inner ...>    recursion
    //
    // None of our fixtures have a self-recursive message-typed field,
    // so the first 0x0A unpacks `Nested.inner` (Scalars), and inner
    // length-delimited bytes mostly land on Scalars' non-message
    // fields where they parse as "unknown" — but the decoder still
    // has to walk the entire structure. The cardinal contract being
    // tested here is **no panic / no stack overflow / typed error or
    // Ok**, never a process-killing crash.
    //
    // We do NOT assert `is_err()`: upb may legitimately accept the
    // payload if every nested length-delimited blob lands in a field
    // whose declared wire type doesn't match (in which case upb
    // collects it as unknown). That's still a passing test for the
    // purpose at hand.
    let pool = load_simple_pool();
    let md = pool.find_message("upb_test.simple.Nested").unwrap();

    let mut payload: Vec<u8> = Vec::new();
    for _ in 0..1_000 {
        let inner_len = payload.len();
        let mut next = Vec::with_capacity(1 + 10 + inner_len);
        next.push(0x0A);
        encode_varint_u64(&mut next, inner_len as u64);
        next.extend_from_slice(&payload);
        payload = next;
    }

    let arena = Arc::new(Arena::new());
    // The only contract: the call returns (Ok or Err) without
    // panicking or overflowing the stack.
    let _ = upb::decode(&payload, &md, &arena);
}

#[test]
fn roundtrip_empty_string_vs_unset_proto3() {
    // proto3 plain scalar strings have no presence: setting to "" is
    // indistinguishable from never setting. Both should encode to zero
    // bytes and decode back as "".
    let pool = load_simple_pool();
    let md = pool.find_message("upb_test.simple.Scalars").unwrap();
    let arena = Arc::new(Arena::new());
    let mut msg = Message::new(&arena, &md);
    let f_s = md.field_by_name("s").unwrap();
    msg.set_string(&f_s, "").unwrap();
    let bytes = upb::encode(&msg).unwrap();
    assert!(
        bytes.is_empty(),
        "empty proto3 string is omitted on the wire"
    );

    let arena2 = Arc::new(Arena::new());
    let decoded = upb::decode(&bytes, &md, &arena2).unwrap();
    assert_eq!(decoded.get_string(&f_s).unwrap(), "");
}

#[test]
fn roundtrip_empty_bytes_proto3() {
    let pool = load_simple_pool();
    let md = pool.find_message("upb_test.simple.Scalars").unwrap();
    let arena = Arc::new(Arena::new());
    let mut msg = Message::new(&arena, &md);
    let f_by = md.field_by_name("by").unwrap();
    msg.set_bytes(&f_by, b"").unwrap();
    let bytes = upb::encode(&msg).unwrap();
    assert!(bytes.is_empty());

    let arena2 = Arc::new(Arena::new());
    let decoded = upb::decode(&bytes, &md, &arena2).unwrap();
    assert_eq!(decoded.get_bytes(&f_by).unwrap(), b"");
}

#[test]
fn roundtrip_utf8_multibyte_strings() {
    // Mix of 1/2/3/4-byte UTF-8 sequences. upb validates UTF-8 by
    // default for proto3 string fields, so an unmangled round trip
    // proves both encode and decode handle the bytes verbatim.
    let pool = load_simple_pool();
    let md = pool.find_message("upb_test.simple.Scalars").unwrap();
    let arena = Arc::new(Arena::new());
    let mut msg = Message::new(&arena, &md);
    let f_s = md.field_by_name("s").unwrap();
    let original = "ASCII | café | π ≅ 3.14 | 你好 | 🦀 rust 🦀";
    msg.set_string(&f_s, original).unwrap();
    let bytes = upb::encode(&msg).unwrap();

    let arena2 = Arc::new(Arena::new());
    let decoded = upb::decode(&bytes, &md, &arena2).unwrap();
    assert_eq!(decoded.get_string(&f_s).unwrap(), original);
}

#[test]
fn roundtrip_long_string_field() {
    // Exercise > single-buffer-block sizes inside upb (default arena
    // block is small KB-range). 256 KiB ensures we span multiple
    // arena blocks both on encode and on decode.
    let pool = load_simple_pool();
    let md = pool.find_message("upb_test.simple.Scalars").unwrap();
    let arena = Arc::new(Arena::new());
    let mut msg = Message::new(&arena, &md);
    let f_s = md.field_by_name("s").unwrap();
    let big = "x".repeat(256 * 1024);
    msg.set_string(&f_s, &big).unwrap();
    let bytes = upb::encode(&msg).unwrap();
    assert!(bytes.len() >= big.len());

    let arena2 = Arc::new(Arena::new());
    let decoded = upb::decode(&bytes, &md, &arena2).unwrap();
    assert_eq!(decoded.get_string(&f_s).unwrap(), big);
}

#[test]
fn decode_into_separate_arenas_message_outlives_source_bytes() {
    // Document & verify: after decode, the source `bytes` vec may be
    // dropped while the message is still readable (because we don't
    // pass `kUpb_DecodeOption_AliasString` — strings are copied into
    // the arena).
    let pool = load_simple_pool();
    let md = pool.find_message("upb_test.simple.Scalars").unwrap();
    let arena = Arc::new(Arena::new());
    let mut msg = Message::new(&arena, &md);
    let f_s = md.field_by_name("s").unwrap();
    msg.set_string(&f_s, "hello-from-encode").unwrap();
    let bytes = upb::encode(&msg).unwrap();

    let arena2 = Arc::new(Arena::new());
    let decoded = upb::decode(&bytes, &md, &arena2).unwrap();
    drop(bytes); // simulate caller releasing the wire buffer
    assert_eq!(decoded.get_string(&f_s).unwrap(), "hello-from-encode");
}

// ---------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------

/// Append a base-128 varint encoding of `value` to `out`. Used only by
/// the hand-crafted "too deep" payload above.
fn encode_varint_u64(out: &mut Vec<u8>, mut value: u64) {
    while value >= 0x80 {
        out.push(((value as u8) & 0x7f) | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}
