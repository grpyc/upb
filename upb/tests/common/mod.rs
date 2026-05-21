//! Shared test helpers for the upb-rs integration test suite.
//!
//! Loaded by integration tests via:
//!
//! ```ignore
//! mod common;
//! use common::{load_simple_pool, load_repeated_and_map_pool, ...};
//! ```
//!
//! The four `*_FDS` byte slices are embedded at compile time from
//! `tests/fixtures/`. Tests therefore never touch the filesystem at
//! runtime — important for sandboxed CI runners and for fuzzing
//! harnesses that can't open files.
//!
//! Each `load_*_pool` returns a fresh [`DefPool`] populated with the
//! corresponding schema. We deliberately do NOT share a global pool
//! across tests: pools are cheap to build, and a per-test pool keeps
//! tests independent and avoids surprising add-twice errors.
//!
//! ## API binding
//!
//! The Phase 1a foundational wrappers landed (`src/def_pool.rs`,
//! `src/error.rs`, …) so we now use `upb::DefPool` directly. Fixtures
//! are `FileDescriptorSet` blobs (one or more `FileDescriptorProto`s);
//! we therefore call [`DefPool::add_serialized_set`] rather than the
//! single-file `add_serialized_file` variant — see the note on
//! `wkt_users.fds`, which depends on transitive WKT descriptors that
//! protoc bundled in via `--include_imports`.

#![allow(dead_code)] // Not every integration test uses every helper.

use upb::DefPool;

// --- embedded descriptors ----------------------------------------------------

/// proto3 scalars + nested message. See `fixtures/simple.proto`.
pub const SIMPLE_FDS: &[u8] = include_bytes!("../fixtures/simple.fds");

/// proto3 repeated + map + oneof. See `fixtures/repeated_and_map.proto`.
pub const REPEATED_AND_MAP_FDS: &[u8] = include_bytes!("../fixtures/repeated_and_map.fds");

/// proto2 required/optional/defaults + extensions. See
/// `fixtures/legacy_proto2.proto`.
pub const LEGACY_PROTO2_FDS: &[u8] = include_bytes!("../fixtures/legacy_proto2.fds");

/// proto3 using google.protobuf.{Timestamp, Duration, Any}. The
/// transitive WKT descriptors are bundled in via
/// `--include_imports`. See `fixtures/wkt_users.proto`.
pub const WKT_USERS_FDS: &[u8] = include_bytes!("../fixtures/wkt_users.fds");

// --- pool builders -----------------------------------------------------------

/// Build a `DefPool` containing the `simple.proto` types.
///
/// Panics if the descriptor fails to load — the fixture is committed to
/// the repo and any failure is a regression worth surfacing loudly.
pub fn load_simple_pool() -> DefPool {
    let pool = DefPool::new();
    pool.add_serialized_set(SIMPLE_FDS)
        .expect("load simple.fds into DefPool");
    pool
}

/// Build a `DefPool` containing the `repeated_and_map.proto` types.
pub fn load_repeated_and_map_pool() -> DefPool {
    let pool = DefPool::new();
    pool.add_serialized_set(REPEATED_AND_MAP_FDS)
        .expect("load repeated_and_map.fds into DefPool");
    pool
}

/// Build a `DefPool` containing the `legacy_proto2.proto` types.
pub fn load_legacy_proto2_pool() -> DefPool {
    let pool = DefPool::new();
    pool.add_serialized_set(LEGACY_PROTO2_FDS)
        .expect("load legacy_proto2.fds into DefPool");
    pool
}

/// Build a `DefPool` containing `wkt_users.proto` *plus* the
/// transitive Well-Known-Type descriptors (Timestamp, Duration, Any).
///
/// Because `wkt_users.fds` was generated with `--include_imports`, the
/// single `FileDescriptorSet` already carries all dependencies — one
/// `add_serialized_set` call is enough.
pub fn load_wkt_users_pool() -> DefPool {
    let pool = DefPool::new();
    pool.add_serialized_set(WKT_USERS_FDS)
        .expect("load wkt_users.fds into DefPool");
    pool
}
