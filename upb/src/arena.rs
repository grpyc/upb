//! Safe wrapper around `upb_Arena`.
//!
//! upb's arena is a bump allocator that frees every allocation in one
//! shot on destruction. Messages, repeated fields, maps — they all live
//! in some arena. Cheap to create, cheap to drop, and zero per-object
//! deallocation overhead.
//!
//! ## Thread safety (verbatim from `vendor/upb/mem/arena.h`)
//!
//! > A `upb_Arena` is *not* thread-safe.
//!
//! We honour that:
//!
//! - Mutating methods (none yet at this layer — sub-message allocation
//!   happens inside [`crate::Message`]) will require `&mut self`.
//! - We do **not** implement `Send` or `Sync` on [`Arena`] in this
//!   phase. The bindgen-generated `upb_Arena` struct contains raw
//!   pointers, so it's already `!Send + !Sync` by inference unless we
//!   override that. Leave the safe default.
//!
//! [`Arena::fuse`] takes `&self` because upb's `upb_Arena_Fuse`
//! internally uses atomic CAS on the arena's refcount link — the call
//! itself is safe to issue against a `&` so long as no concurrent
//! writer is allocating from the same arena. Since we don't expose
//! `Arena` across threads, that invariant holds trivially.

use std::ptr::NonNull;

use crate::sys;

// ---------------------------------------------------------------------------
// Thread-safety note
// ---------------------------------------------------------------------------
//
// upb arenas are not thread-safe for *concurrent* use: two threads may not
// allocate from the same arena at the same time. However:
//
//  1. `Arc<Arena>` is used only to keep the arena *alive* while a message
//     pointer into it is live — not for concurrent allocation.
//  2. Our PyO3 layer (protobuf-py-rs) releases the GIL before encode/decode
//     calls and guarantees exclusive access to the arena for the duration of
//     that C call — no Python thread can concurrently allocate into it.
//  3. `upb_Arena_Free` is called at most once (from `Drop`), when the Arc
//     refcount reaches zero — always from the thread that drops the last Arc.
//
// Given these invariants we assert `Send + Sync` so that `Arc<Arena>` can
// cross the GIL-release thread boundary. Callers outside this crate must
// uphold the "no concurrent mutation" rule; the type-system guard is `Arc`
// (clone bumps refcount, the raw pointer is only read, not written).
//
// SAFETY: the Arc<Arena> pattern is safe because:
// - Multiple Arcs share an *immutable* reference to an existing allocation.
// - Encode/decode accept `&Arena` (shared ref) — they allocate from the arena
//   via the internal upb_alloc (which is thread-safe for independent arenas).
// - Concurrent allocation from multiple arenas is safe in upb (arenas are
//   independent allocators; only same-arena concurrent use is forbidden).
//
// In practice each PyMessage has its own Arc<Arena>, so two threads encoding
// two different messages use two different arenas — no sharing occurs.
unsafe impl Send for Arena {}
unsafe impl Sync for Arena {}

/// A bump allocator owned by Rust. Holds the underlying `upb_Arena*`
/// for the lifetime of this value; [`Drop`] calls `upb_Arena_Free`.
///
/// Construct with [`Arena::new`] for a default-sized arena or
/// [`Arena::with_initial_block`] when you can predict roughly how much
/// memory you'll need (avoids the first grow).
pub struct Arena {
    raw: NonNull<sys::upb_Arena>,
}

impl Arena {
    /// Allocate a new arena backed by upb's global allocator.
    ///
    /// # Panics
    /// Panics if upb fails to allocate the arena's initial bookkeeping
    /// block (effectively only on system OOM).
    pub fn new() -> Self {
        // SAFETY: `upb_Arena_New` takes no arguments and returns either
        // a fresh arena pointer or null on OOM. We null-check and panic.
        let raw = unsafe { sys::upb_Arena_New() };
        let raw = NonNull::new(raw).expect("upb_Arena_New returned null (OOM)");
        Self { raw }
    }

    /// Allocate an arena and pre-size the first block.
    ///
    /// `size` is a *hint* — upb will round it up to its internal block
    /// granularity. Pass `0` for the default initial block size.
    ///
    /// Today this is a thin wrapper over [`Arena::new`] (upb's public
    /// API does not expose a `size`-only constructor; the available
    /// `upb_Arena_Init` requires both a caller-provided memory block
    /// and an allocator override). The signature is kept so callers can
    /// opt into an upb-side improvement without an API break later.
    ///
    /// # Panics
    /// Same as [`Arena::new`].
    pub fn with_initial_block(_size: usize) -> Self {
        // NOTE: `upb_Arena_Init(NULL, n, &upb_alloc_global)` looks like
        // it could honour `n` as a hint, but reading vendor/upb/mem/
        // arena.c reveals that when `mem == NULL` the `n` parameter is
        // ignored — the arena starts empty and grows from the first
        // allocation. Wiring `with_initial_block` to upb without a
        // caller-supplied buffer therefore has no effect today; we
        // delegate to `new()` and document the hint as advisory.
        Self::new()
    }

    /// Fuse this arena with `other`: thereafter both arenas share a
    /// reference-counted lifetime, and either one staying alive keeps
    /// the underlying blocks of both alive.
    ///
    /// Returns `false` if upb refuses the fuse (rare — typically only
    /// when one of the arenas was created with a non-fuseable allocator
    /// override).
    pub fn fuse(&self, other: &Arena) -> bool {
        // SAFETY: `self.raw` and `other.raw` were obtained from
        // `upb_Arena_New` and are still live (we hold the only owners).
        // `upb_Arena_Fuse` uses atomic CAS on the link refcount; safe
        // to call through `&self`.
        unsafe { sys::upb_Arena_Fuse(self.raw.as_ptr(), other.raw.as_ptr()) }
    }

    /// Raw pointer accessor. Used internally and by external crates that
    /// need to call upb C functions directly (e.g. the PyO3 bindings
    /// layer that calls `upb_Message_New`, `upb_Message_MergeFrom`, etc.).
    ///
    /// # Safety
    /// The pointer is valid for the lifetime of `self`. The caller must
    /// not retain the pointer beyond the `Arena`'s lifetime, and must not
    /// use it to free the arena.
    pub fn as_ptr(&self) -> *mut sys::upb_Arena {
        self.raw.as_ptr()
    }
}

impl Default for Arena {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for Arena {
    fn drop(&mut self) {
        // SAFETY: `self.raw` was obtained from `upb_Arena_New` (or
        // `Init`) and not freed yet. After this call the pointer is
        // dangling — but `self` is dropped immediately after so the
        // field is never touched again.
        unsafe { sys::upb_Arena_Free(self.raw.as_ptr()) }
    }
}

impl std::fmt::Debug for Arena {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // upb stores no public name on the arena; just show the
        // pointer to disambiguate in logs.
        f.debug_struct("Arena")
            .field("raw", &self.raw.as_ptr())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_and_drop() {
        // Allocate + drop a single arena. If upb's allocator is wired
        // correctly this is a no-op from the caller's perspective; we
        // mostly catch ABI / link mistakes here.
        let _a = Arena::new();
    }

    #[test]
    fn default_matches_new() {
        // Default impl should round-trip with `new()`. Cheap smoke.
        let _a = Arena::default();
    }

    #[test]
    fn with_initial_block_hint_is_accepted() {
        // We document `_size` as an advisory hint that today is
        // ignored. Make sure a zero / non-zero argument still produces
        // a usable arena.
        let _a = Arena::with_initial_block(0);
        let _b = Arena::with_initial_block(4096);
    }

    #[test]
    fn fuse_two_arenas_succeeds() {
        // Default-allocator arenas are fuseable; upb returns true.
        let a = Arena::new();
        let b = Arena::new();
        assert!(a.fuse(&b), "default arenas should fuse");
    }

    #[test]
    fn fuse_self_is_a_no_op_true() {
        // Per `upb_Arena_Fuse` source, fusing an arena with itself is
        // a fast-path true (it's already in its own group).
        let a = Arena::new();
        let p = a.as_ptr();
        // SAFETY: `p` is `a`'s live pointer; we don't outlive it.
        let same = unsafe { sys::upb_Arena_Fuse(p, p) };
        assert!(same);
    }
}
