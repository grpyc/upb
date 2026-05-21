//! Tests ported from upstream's reflection coverage:
//! `vendor/upb/reflection/internal/def_builder_test.cc` (private API,
//! mostly out of scope) and the reflection-facing tests scattered
//! across `vendor/upb/message/test.cc` / `vendor/upb/test/proto3_test.cc`.
//!
//! Upstream tests exercise `upb::DefPool` / `upb::MessageDefPtr` from
//! C++. We port the publicly observable invariants to Rust, calling
//! into our [`upb::DefPool`] + [`upb::MessageDef`] surface.

use crate::common::{
    load_legacy_proto2_pool, load_repeated_and_map_pool, load_simple_pool, load_wkt_users_pool,
};
use upb::{DefPool, Error};

// Ports the spirit of `TEST(Proto3Test, SyntheticOneofExtension)` from
// vendor/upb/test/proto3_test.cc, which asserts the message's field
// count is exactly the schema-declared value (a regression caught a
// case where synthetic oneofs inflated the count).
//
// We assert the field count for `upb_test.simple.Scalars` (9 declared
// fields) and for `upb_test.simple.Nested` (2 declared fields).
#[test]
fn message_def_field_count_matches_schema() {
    let pool = load_simple_pool();
    let scalars = pool.find_message("upb_test.simple.Scalars").unwrap();
    assert_eq!(scalars.field_count(), 9);

    let nested = pool.find_message("upb_test.simple.Nested").unwrap();
    assert_eq!(nested.field_count(), 2);
}

// New: covers the upstream contract that `find_message` returns null /
// None for a name that was never added. Upstream sprinkles this through
// many tests via `ASSERT_TRUE(m.ptr() != nullptr)`; we make it explicit.
//
// Ports the negative case of `upb_DefPool_FindMessageByName` (vendor/
// upb/reflection/def_pool.c: returns null for absent names).
#[test]
fn def_pool_find_message_returns_none_for_missing() {
    let pool = load_simple_pool();
    assert!(pool.find_message("does.not.exist").is_none());
    // Lookup with empty string must also return None without UB.
    assert!(pool.find_message("").is_none());
    // A CString-incompatible name (interior NUL) is rejected gracefully.
    assert!(pool.find_message("bad\0name").is_none());
}

// Ports `TEST(DefBuilderTest, ...)` style coverage from
// vendor/upb/reflection/internal/def_builder_test.cc — specifically the
// invariant that adding garbage bytes to a DefPool must produce an
// error (not panic / not UB). The upstream test exercises the internal
// `_upb_DefBuilder_*` API which we don't expose; the public path
// (`add_serialized_file`) is the equivalent surface.
#[test]
fn add_serialized_file_rejects_garbage() {
    let pool = DefPool::new();
    let bogus = [0u8, 1, 2, 3, 4, 5];
    let err = pool
        .add_serialized_file(&bogus)
        .expect_err("garbage must not decode as FileDescriptorProto");
    match err {
        Error::Decode(_) | Error::PoolAdd { .. } => {}
        other => panic!("unexpected error variant: {other:?}"),
    }
}

// Ports the invariant that adding an empty FileDescriptorSet payload
// yields a clean error (no crash). Upstream covers this in passing via
// `upb_DefPool_AddFile(pool, nullptr, ...)` callsites that must not
// dereference the null input.
#[test]
fn add_serialized_set_rejects_empty_input() {
    let pool = DefPool::new();
    let err = pool
        .add_serialized_set(&[])
        .expect_err("empty FileDescriptorSet must not be silently accepted");
    assert!(matches!(err, Error::PoolAdd { .. } | Error::Decode(_)));
}

// Ports `test_message_def_field_by_name_handles_camelcase_and_snake_case`
// — upstream verifies that proto field lookup is **only** by the
// declared snake_case name (no JSON-style camelCase fallback in this
// API). Our schema declares `by_name`; looking up `byName` must miss.
#[test]
fn field_by_name_is_snake_case_only() {
    let pool = load_repeated_and_map_pool();
    let md = pool
        .find_message("upb_test.repeated_and_map.HasRepeated")
        .unwrap();
    assert!(md.field_by_name("by_name").is_some());
    assert!(
        md.field_by_name("byName").is_none(),
        "FindFieldByNameWithSize is exact-match, no camelCase rewrite"
    );
}

// Ports the spirit of `test_field_def_message_subtype_returns_correct_def`
// — upstream verifies `upb_FieldDef_MessageSubDef` returns the right
// sub-message descriptor for message-typed fields and null otherwise.
#[test]
fn field_def_message_subtype_returns_correct_def() {
    let pool = load_simple_pool();
    let nested = pool.find_message("upb_test.simple.Nested").unwrap();
    let inner = nested.field_by_name("inner").unwrap();
    let sub = inner
        .message_subtype()
        .expect("Nested.inner is a message-typed field");
    assert_eq!(sub.full_name(), "upb_test.simple.Scalars");

    // Scalar field must report None for message_subtype.
    let label = nested.field_by_name("label").unwrap();
    assert!(label.message_subtype().is_none());
}

// Ports `test_field_by_number` style coverage from
// vendor/upb/reflection/internal/def_builder_test.cc — accessing a
// field by its tag number must agree with by-name lookup, and missing
// numbers must yield None.
#[test]
fn field_by_number_round_trips_with_by_name() {
    let pool = load_simple_pool();
    let md = pool.find_message("upb_test.simple.Scalars").unwrap();
    for name in ["i32", "i64", "u32", "u64", "f32", "f64", "b", "s", "by"] {
        let by_name = md.field_by_name(name).unwrap();
        let by_num = md.field_by_number(by_name.number()).unwrap();
        assert_eq!(by_name.name(), by_num.name());
        assert_eq!(by_name.number(), by_num.number());
    }
    // Unknown tag yields None (not panic, not stale pointer).
    assert!(md.field_by_number(99_999).is_none());
}

// Ports the spirit of `test_def_pool_handles_circular_imports`. The
// `wkt_users.fds` fixture embeds the transitive WKT graph (Timestamp,
// Duration, Any all import descriptor.proto), proving the DefPool
// handles a non-trivial import graph without rejecting on cycles or
// repeated dependencies. Upstream covers the same code path via
// `upb_DefPool_AddFile` called repeatedly on related files; our
// `add_serialized_set` calls it for every embedded file.
#[test]
fn def_pool_handles_multi_file_import_graph() {
    // Loading must succeed — covered by load_wkt_users_pool's `expect`.
    let pool = load_wkt_users_pool();
    // The user message and every well-known type must be findable.
    assert!(pool.find_message("upb_test.wkt_users.Event").is_some());
    assert!(pool.find_message("google.protobuf.Timestamp").is_some());
    assert!(pool.find_message("google.protobuf.Duration").is_some());
    assert!(pool.find_message("google.protobuf.Any").is_some());
}

// Ports the invariant from `upb::MessageDef::fields()` upstream usage —
// iterating over fields must yield exactly `field_count()` entries, in
// declaration order, with no nulls.
#[test]
fn message_def_fields_iterator_matches_field_count() {
    let pool = load_simple_pool();
    let md = pool.find_message("upb_test.simple.Scalars").unwrap();
    let names: Vec<&str> = md.fields().map(|f| f.name()).collect();
    assert_eq!(names.len(), md.field_count());
    assert_eq!(
        names,
        vec!["i32", "i64", "u32", "u64", "f32", "f64", "b", "s", "by"]
    );
}

// Ports the legacy_proto2 invariant: proto2 extensions are visible as
// part of the pool (upb registers them at AddFile time). The extension
// itself is named `ext_field` in our schema. While our safe surface
// doesn't expose extension *access* yet, the descriptor must at least
// load without error — that's the upstream invariant for AddFile on a
// file declaring extensions.
#[test]
fn proto2_file_with_extensions_loads_without_error() {
    let pool = load_legacy_proto2_pool();
    let md = pool
        .find_message("upb_test.legacy_proto2.LegacyMsg")
        .unwrap();
    // The base fields are visible by name. (Extensions are visible only
    // via the extension registry in upb's C API, which we haven't
    // surfaced yet — see DESIGN.md.)
    assert!(md.field_by_name("req").is_some());
    assert!(md.field_by_name("opt").is_some());
}
