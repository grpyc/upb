//! Tests ported from the spirit of `upb_Message_IsEqual` coverage in
//! `vendor/upb/message/compare_test.cc` (which we don't list directly
//! because that file would require the private compare API to assert
//! bit-equality directly). Our safe surface doesn't expose
//! `Message_IsEqual` yet, so we exercise the equivalent field-by-field
//! invariants through the public accessors.
//!
//! The upstream contract being mirrored:
//!
//! 1. Two messages with identical field values must encode to
//!    bit-identical bytes (for non-map messages).
//! 2. Repeated-field element order is semantically significant — two
//!    arrays with the same elements in a different order must encode
//!    to different bytes.
//! 3. Map iteration order is not significant for equality — two maps
//!    with the same key/value pairs must compare equal field-by-field,
//!    even if their on-wire byte representations happen to differ.

use std::sync::Arc;

use crate::common::{load_repeated_and_map_pool, load_simple_pool};
use upb::{Arena, Message};

// Ports the spirit of `IsEqualScalarsRoundTrip` from upstream's
// compare_test.cc: two messages built with the same scalar values must
// encode to the same bytes.
#[test]
fn identical_scalar_messages_encode_to_identical_bytes() {
    let pool = load_simple_pool();
    let md = pool.find_message("upb_test.simple.Scalars").unwrap();
    let arena_a = Arc::new(Arena::new());
    let arena_b = Arc::new(Arena::new());

    let mut a = Message::new(&arena_a, &md);
    let mut b = Message::new(&arena_b, &md);
    // i32 / u32 setters are type-strict in our safe API — use each one
    // through its matching field.
    let f_i32 = md.field_by_name("i32").unwrap();
    let f_u32 = md.field_by_name("u32").unwrap();
    a.set_i32(&f_i32, 7).unwrap();
    b.set_i32(&f_i32, 7).unwrap();
    a.set_u32(&f_u32, 99).unwrap();
    b.set_u32(&f_u32, 99).unwrap();
    a.set_string(&md.field_by_name("s").unwrap(), "same")
        .unwrap();
    b.set_string(&md.field_by_name("s").unwrap(), "same")
        .unwrap();

    let bytes_a = upb::encode(&a).unwrap();
    let bytes_b = upb::encode(&b).unwrap();
    assert_eq!(bytes_a, bytes_b);
}

// Ports the `IsEqualScalarsDiffer` invariant — a single differing
// scalar value must produce a different encoded payload (different
// bytes is the canonical not-equal signal).
#[test]
fn differing_scalar_messages_encode_to_different_bytes() {
    let pool = load_simple_pool();
    let md = pool.find_message("upb_test.simple.Scalars").unwrap();
    let arena = Arc::new(Arena::new());

    let mut a = Message::new(&arena, &md);
    let mut b = Message::new(&arena, &md);
    a.set_i32(&md.field_by_name("i32").unwrap(), 1).unwrap();
    b.set_i32(&md.field_by_name("i32").unwrap(), 2).unwrap();
    assert_ne!(upb::encode(&a).unwrap(), upb::encode(&b).unwrap());
}

// Ports the spirit of `IsEqualRepeatedOrderMatters` — repeated field
// order is semantically significant. [1, 2, 3] and [3, 2, 1] are
// different messages and must encode differently.
#[test]
fn repeated_int32_with_different_orders_encodes_differently() {
    let pool = load_repeated_and_map_pool();
    let md = pool
        .find_message("upb_test.repeated_and_map.HasRepeated")
        .unwrap();
    let arena = Arc::new(Arena::new());

    let mut a = Message::new(&arena, &md);
    {
        let mut r = a
            .mut_repeated::<i32>(&md.field_by_name("ints").unwrap())
            .unwrap();
        for v in [1, 2, 3] {
            r.push(v);
        }
    }
    let mut b = Message::new(&arena, &md);
    {
        let mut r = b
            .mut_repeated::<i32>(&md.field_by_name("ints").unwrap())
            .unwrap();
        for v in [3, 2, 1] {
            r.push(v);
        }
    }
    assert_ne!(
        upb::encode(&a).unwrap(),
        upb::encode(&b).unwrap(),
        "repeated field order is on-the-wire significant"
    );
}

// Ports the spirit of `IsEqualRepeatedSameOrderEqualBytes` — same
// elements in same order must encode identically.
#[test]
fn repeated_int32_with_same_order_encodes_identically() {
    let pool = load_repeated_and_map_pool();
    let md = pool
        .find_message("upb_test.repeated_and_map.HasRepeated")
        .unwrap();
    let arena = Arc::new(Arena::new());

    let make = || {
        let mut m = Message::new(&arena, &md);
        let mut r = m
            .mut_repeated::<i32>(&md.field_by_name("ints").unwrap())
            .unwrap();
        for v in [10, 20, 30, 40, 50] {
            r.push(v);
        }
        drop(r);
        m
    };
    let a = make();
    let b = make();
    assert_eq!(upb::encode(&a).unwrap(), upb::encode(&b).unwrap());
}

// Ports the spirit of `IsEqualMapEqualByKeyValue`. Map iteration is
// non-deterministic in upb, so byte-equality across two map messages
// is NOT a reliable signal of structural equality. Instead, port the
// upstream notion of "field-by-field equality" by collecting both
// maps into sorted Vecs and comparing those.
//
// Build two maps containing the same entries in different insertion
// orders. They should be structurally equal even if byte-equality
// might or might not hold.
#[test]
fn maps_with_same_entries_compare_equal_field_by_field() {
    let pool = load_repeated_and_map_pool();
    let md = pool
        .find_message("upb_test.repeated_and_map.HasRepeated")
        .unwrap();
    let arena = Arc::new(Arena::new());
    let by_name = md.field_by_name("by_name").unwrap();

    let mut a = Message::new(&arena, &md);
    {
        let mut m = a.mut_map::<&str, i32>(&by_name).unwrap();
        for (k, v) in [("alpha", 1), ("beta", 2), ("gamma", 3)] {
            m.insert(k, v);
        }
    }
    let mut b = Message::new(&arena, &md);
    {
        let mut m = b.mut_map::<&str, i32>(&by_name).unwrap();
        // Insert in opposite order.
        for (k, v) in [("gamma", 3), ("beta", 2), ("alpha", 1)] {
            m.insert(k, v);
        }
    }
    let to_sorted = |msg: &Message| {
        let m = msg.get_map::<&str, i32>(&by_name).unwrap();
        let mut pairs: Vec<(String, i32)> = m.iter().map(|(k, v)| (k.to_string(), v)).collect();
        pairs.sort_by(|x, y| x.0.cmp(&y.0));
        pairs
    };
    assert_eq!(to_sorted(&a), to_sorted(&b));
}

// Ports `IsEqualMapDifferingValues` — two maps with the same keys but
// different values must NOT be structurally equal.
#[test]
fn maps_with_same_keys_different_values_are_not_equal() {
    let pool = load_repeated_and_map_pool();
    let md = pool
        .find_message("upb_test.repeated_and_map.HasRepeated")
        .unwrap();
    let arena = Arc::new(Arena::new());
    let by_name = md.field_by_name("by_name").unwrap();

    let mut a = Message::new(&arena, &md);
    {
        let mut m = a.mut_map::<&str, i32>(&by_name).unwrap();
        m.insert("key", 1);
    }
    let mut b = Message::new(&arena, &md);
    {
        let mut m = b.mut_map::<&str, i32>(&by_name).unwrap();
        m.insert("key", 2);
    }
    let av: Vec<(&str, i32)> = a.get_map::<&str, i32>(&by_name).unwrap().iter().collect();
    let bv: Vec<(&str, i32)> = b.get_map::<&str, i32>(&by_name).unwrap().iter().collect();
    assert_ne!(av, bv);
}

// Ports `IsEqualNestedMessageRoundTrip` — two messages with identical
// sub-messages must compare equal at the wire level.
#[test]
fn identical_nested_messages_encode_to_identical_bytes() {
    let pool = load_simple_pool();
    let outer = pool.find_message("upb_test.simple.Nested").unwrap();
    let inner_def = outer
        .field_by_name("inner")
        .unwrap()
        .message_subtype()
        .unwrap();
    let arena = Arc::new(Arena::new());

    let build = || {
        let mut m = Message::new(&arena, &outer);
        m.set_string(&outer.field_by_name("label").unwrap(), "tag")
            .unwrap();
        {
            let mut inner = m
                .mut_message(&outer.field_by_name("inner").unwrap())
                .unwrap();
            inner
                .set_i32(&inner_def.field_by_name("i32").unwrap(), 5)
                .unwrap();
            inner
                .set_string(&inner_def.field_by_name("s").unwrap(), "child")
                .unwrap();
        }
        m
    };
    let a = build();
    let b = build();
    assert_eq!(upb::encode(&a).unwrap(), upb::encode(&b).unwrap());
}

// Ports `IsEqualPresenceDiffers` — a proto2 field that's "set to zero"
// vs "absent" must NOT compare equal: presence is semantically
// significant in proto2. We can't directly call `is_equal`, but we
// CAN observe that the presence bit differs (`has_field`) and that the
// encoded payloads differ (set-to-zero emits the tag; unset omits it).
#[test]
fn proto2_set_to_zero_differs_from_absent() {
    let pool = crate::common::load_legacy_proto2_pool();
    let md = pool
        .find_message("upb_test.legacy_proto2.LegacyMsg")
        .unwrap();
    let arena = Arc::new(Arena::new());

    let req = md.field_by_name("req").unwrap();
    let opt = md.field_by_name("opt").unwrap();

    // Message A: required set to 1, optional UNset.
    let mut a = Message::new(&arena, &md);
    a.set_i32(&req, 1).unwrap();

    // Message B: required set to 1, optional explicitly set to "" (empty).
    let mut b = Message::new(&arena, &md);
    b.set_i32(&req, 1).unwrap();
    b.set_string(&opt, "").unwrap();

    // Presence diverges.
    assert!(!a.has_field(&opt));
    assert!(b.has_field(&opt));

    // ...and the encoded bytes differ (b emits the opt tag, a doesn't).
    assert_ne!(upb::encode(&a).unwrap(), upb::encode(&b).unwrap());
}
