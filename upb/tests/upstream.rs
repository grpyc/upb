// `Arena` is intentionally !Send + !Sync; `Arc<Arena>` is the documented
// sharing pattern. Suppress clippy's lint accordingly.
#![allow(clippy::arc_with_non_send_sync)]

//! Integration test binary that hosts every test ported from upb's own
//! upstream C/C++ test suite (`vendor/upb/**/*_test.cc`).
//!
//! Rust's integration test harness only auto-discovers `tests/*.rs` (not
//! `tests/<dir>/*.rs`), so this file is the single binary entry point.
//! It uses `#[path]` to pull in the per-category submodules sitting in
//! `tests/upstream/` rather than declaring `mod upstream;` directly —
//! that would collide with this very file's name and trigger Rust's
//! E0761 ("module found at both …") diagnostic. See
//! `tests/upstream/README.md` for the catalogue of ported tests and
//! their upstream sources.

// Shared fixture helpers used by the upstream submodules. We reach over
// to `tests/common/mod.rs` via `#[path]` exactly the way `roundtrip.rs`
// does, so the same `load_*_pool` helpers are available without
// duplicating descriptor-loading boilerplate.
#[path = "common/mod.rs"]
pub mod common;

#[path = "upstream/arena.rs"]
mod arena;
#[path = "upstream/decode.rs"]
mod decode;
#[path = "upstream/encode.rs"]
mod encode;
#[path = "upstream/message_compare.rs"]
mod message_compare;
#[path = "upstream/reflection.rs"]
mod reflection;
