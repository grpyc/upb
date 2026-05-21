#![no_main]
//! Fuzz the `decode → encode → decode → encode` cycle.
//!
//! **Invariants**:
//!
//! 1. If the initial decode succeeds, re-encoding must also succeed.
//!    A decoded `Message` that the encoder rejects would be evidence
//!    of an internal inconsistency between the two halves of the codec.
//! 2. If we then decode the re-encoded bytes, that decode must also
//!    succeed (encoder/decoder asymmetry would be a serious bug).
//! 3. Re-encoding the result of step 2 must yield byte-identical
//!    output to step 1's re-encoded bytes — i.e. encode is a *fixed
//!    point* once we've gone through one decode round.
//!
//! We target `upb_test.simple.Scalars` rather than `HasRepeated` because
//! map iteration order in upb is implementation-defined, so map-bearing
//! messages would legitimately re-encode to non-identical bytes (see
//! `tests/roundtrip.rs::encode_then_decode_then_encode_is_bijective_for_non_map_message`
//! which documents the same constraint). `Scalars` has no maps, so the
//! deterministic re-encode assertion holds.

use libfuzzer_sys::fuzz_target;
use std::sync::Arc;

const FDS: &[u8] = include_bytes!("../../tests/fixtures/simple.fds");

fuzz_target!(|bytes: &[u8]| {
    let pool = upb::DefPool::new();
    pool.add_serialized_set(FDS)
        .expect("fixture FDS must load (regression if not)");
    let msg_def = pool
        .find_message("upb_test.simple.Scalars")
        .expect("Scalars must exist in simple.fds");

    // Step 1: decode. Most arbitrary bytes are malformed; bail.
    let arena1 = Arc::new(upb::Arena::new());
    let Ok(msg1) = upb::decode(bytes, &msg_def, &arena1) else {
        return;
    };

    // Step 2: re-encode. Must succeed — we just decoded this into a
    // valid Message; encoding it shouldn't fail.
    let re_encoded = upb::encode(&msg1).expect("re-encode after successful decode");

    // Step 3: decode the re-encoded bytes. Must succeed — encoder/
    // decoder asymmetry is a bug.
    let arena2 = Arc::new(upb::Arena::new());
    let msg2 = upb::decode(&re_encoded, &msg_def, &arena2)
        .expect("re-encoded bytes must round-trip back through decode");

    // Step 4: re-encode again. For `Scalars` (no maps) encoding is
    // deterministic, so bytes must be identical.
    let re_encoded_2 = upb::encode(&msg2).expect("second re-encode must succeed");
    assert_eq!(
        re_encoded, re_encoded_2,
        "encode-decode-encode is not bijective on Scalars"
    );
});
