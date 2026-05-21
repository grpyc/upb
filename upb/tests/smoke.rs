//! Smoke test for the test infrastructure itself.
//!
//! Verifies that the embedded FileDescriptorSet bytes round-trip through
//! `upb::DefPool` and that the schema names we expect are actually in
//! the pool. If this test fails, every other integration test will
//! also fail — fix the fixtures first.

mod common;

#[test]
fn load_simple_descriptor() {
    let pool = common::load_simple_pool();
    let msg = pool
        .find_message("upb_test.simple.Scalars")
        .expect("Scalars message should be in pool");
    assert_eq!(msg.full_name(), "upb_test.simple.Scalars");
}

#[test]
fn load_repeated_and_map_descriptor() {
    let pool = common::load_repeated_and_map_pool();
    assert!(
        pool.find_message("upb_test.repeated_and_map.HasRepeated")
            .is_some(),
        "HasRepeated should be in pool"
    );
    assert!(
        pool.find_message("upb_test.repeated_and_map.HasOneof")
            .is_some(),
        "HasOneof should be in pool"
    );
}

#[test]
fn load_legacy_proto2_descriptor() {
    let pool = common::load_legacy_proto2_pool();
    let msg = pool
        .find_message("upb_test.legacy_proto2.LegacyMsg")
        .expect("LegacyMsg should be in pool");
    assert_eq!(msg.full_name(), "upb_test.legacy_proto2.LegacyMsg");
}

#[test]
fn load_wkt_users_descriptor_includes_transitive_wkt() {
    let pool = common::load_wkt_users_pool();
    // User schema is present.
    assert!(
        pool.find_message("upb_test.wkt_users.Event").is_some(),
        "Event should be in pool"
    );
    // Transitive WKT descriptors are present courtesy of
    // --include_imports during fixture generation.
    assert!(
        pool.find_message("google.protobuf.Timestamp").is_some(),
        "google.protobuf.Timestamp should be pulled in by --include_imports"
    );
    assert!(
        pool.find_message("google.protobuf.Duration").is_some(),
        "google.protobuf.Duration should be pulled in by --include_imports"
    );
    assert!(
        pool.find_message("google.protobuf.Any").is_some(),
        "google.protobuf.Any should be pulled in by --include_imports"
    );
}

/// Sanity check that doesn't depend on the wrappers landing: the
/// embedded byte slices are non-empty. If `include_bytes!` somehow
/// resolved to an empty file (e.g. a corrupted commit), we want to
/// catch that early rather than in a confusing decode-time error.
#[test]
fn fixture_bytes_are_non_empty() {
    assert!(!common::SIMPLE_FDS.is_empty(), "simple.fds embedded empty");
    assert!(
        !common::REPEATED_AND_MAP_FDS.is_empty(),
        "repeated_and_map.fds embedded empty"
    );
    assert!(
        !common::LEGACY_PROTO2_FDS.is_empty(),
        "legacy_proto2.fds embedded empty"
    );
    assert!(
        !common::WKT_USERS_FDS.is_empty(),
        "wkt_users.fds embedded empty"
    );
}
