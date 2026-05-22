#![no_main]
//! Fuzz `DefPool::add_serialized_set` with random bytes.
//!
//! This exercises the upb mini-descriptor builder + def-pool insertion
//! paths via the public API: arbitrary bytes are interpreted as a
//! serialised `FileDescriptorSet`. The wrapper varint-scans the wire
//! envelope and hands each contained `FileDescriptorProto` to upb's
//! `upb_DefPool_AddFile`, which in turn invokes the mini-table builder
//! (`upb_MiniTable_Build`) for every message in the file.
//!
//! **Invariant**: malformed bytes must surface as `Err(_)`, never as a
//! panic, abort, or memory-unsafety condition. The bin is named
//! `mini_descriptor` to match the public crate's mental model — what
//! we're really stressing is the chain from "raw `FileDescriptorSet`
//! bytes" all the way through to mini-descriptor construction.

use libfuzzer_sys::fuzz_target;

fuzz_target!(|bytes: &[u8]| {
    let pool = upb::DefPool::new();
    // Errors are fine and expected for arbitrary input. The contract is
    // only that we don't crash.
    let _ = pool.add_serialized_set(bytes);
});
