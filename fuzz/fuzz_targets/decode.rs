#![no_main]
//! Fuzz `upb::decode` against arbitrary input.
//!
//! **Invariant**: `upb::decode` must NEVER panic, abort, or trigger UB
//! on arbitrary bytes. Every error case (malformed varint, truncated
//! length-delimited payload, recursion-depth blowup, OOM, …) must
//! return `Err(_)`. Catching a panic here would be evidence of a
//! contract violation in the safe wrapper, since upb's C code itself
//! returns a status code rather than aborting.
//!
//! ## Why a fresh `DefPool` per iteration
//!
//! `DefPool` and `Arena` are `!Send + !Sync` (they wrap raw
//! `NonNull<upb_*>` pointers; see `src/def_pool.rs` and `src/arena.rs`).
//! That means they can't live in a `static OnceLock<...>` even behind a
//! `Mutex` — `Mutex<T>: Sync` requires `T: Send`. The cheap fix is to
//! rebuild the pool each call. The integration tests in
//! `tests/common/mod.rs` do exactly the same ("pools are cheap to
//! build, and a per-test pool keeps tests independent"), so we're
//! consistent with project convention. Pool construction is microseconds;
//! libfuzzer-sys iterations are dominated by `upb_Decode` itself.

use libfuzzer_sys::fuzz_target;
use std::sync::Arc;

// Embed the fixture descriptor at compile time so the harness has zero
// filesystem dependency (libfuzzer reads `/dev/null`-style sandboxes
// elsewhere; bake the descriptor in to be safe).
const FDS: &[u8] = include_bytes!("../../tests/fixtures/repeated_and_map.fds");

fuzz_target!(|bytes: &[u8]| {
    let pool = upb::DefPool::new();
    pool.add_serialized_set(FDS)
        .expect("fixture FDS must load (regression if not)");
    let msg_def = pool
        .find_message("upb_test.repeated_and_map.HasRepeated")
        .expect("HasRepeated must exist in repeated_and_map.fds");
    let arena = Arc::new(upb::Arena::new());
    // We don't care what the result is — we just demand no panic, no
    // UB, no abort. Errors are the expected and accepted outcome.
    let _ = upb::decode(bytes, &msg_def, &arena);
});
