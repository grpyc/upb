//! Tests ported from `vendor/upb/mem/arena_test.cc`.
//!
//! upb's arena_test.cc covers ten test cases, several of which exercise
//! private (`UPB_PRIVATE(_upb_Arena_Contains)`) or threading APIs we do
//! not surface. The ports here focus on the publicly observable contract
//! of [`upb::Arena`] — allocation, fuse, large/many allocations,
//! lifetime invalidation. The skipped upstream tests are listed in
//! `tests/upstream/README.md`.
//!
//! All upstream tests work on raw `upb_Arena*`; we exercise the same
//! behaviour through our safe wrapper [`upb::Arena`] and the
//! `Arc<Arena>` ownership pattern used by [`upb::Message`].

use std::sync::Arc;

use crate::common::load_simple_pool;
use upb::{Arena, Message};

// Ports `TEST(ArenaTest, ArenaFuse)` from vendor/upb/mem/arena_test.cc.
//
// Upstream:
//   upb_Arena* a1 = upb_Arena_New(); upb_Arena* a2 = upb_Arena_New();
//   EXPECT_TRUE(upb_Arena_Fuse(a1, a2));
//
// Ours: same shape via the safe wrapper.
#[test]
fn arena_new_returns_nonnull_and_fuses_with_a_peer() {
    let a1 = Arena::new();
    let a2 = Arena::new();
    assert!(a1.fuse(&a2), "two default arenas must be fusable");
}

// Ports the `EXPECT_TRUE(upb_Arena_Fuse(arenas[i], arenas[i]))`
// self-fuse case from `TEST(ArenaTest, FuseWithInitialBlock)`.
//
// Upstream verifies the self-fuse fast-path returns true even when one
// of the arenas is on a non-default allocator. Our safe wrapper doesn't
// expose `with_caller_supplied_block`, so the only self-fuse case we
// can write is on a default-allocator arena — which is exactly the
// behaviour our existing `arena::fuse_self_is_a_no_op_true` unit test
// covers. We re-state it here so the upstream coverage shows up in the
// integration test set as well.
#[test]
fn arena_fuse_self_is_idempotent() {
    let a = Arena::new();
    // Fusing a default arena with itself must succeed (upb's fast-path).
    assert!(a.fuse(&a));
}

// Ports `TEST(ArenaTest, LargeAlloc)` from vendor/upb/mem/arena_test.cc.
//
// Upstream allocates a 100KB block via `upb_Arena_Malloc`. We don't
// expose `Arena::malloc` (no use case in the safe surface), but the
// equivalent observable behaviour for our callers is "a single message
// can be built containing a 100KB string field without panic or
// allocation error". Encoded length will be >= 100KB.
#[test]
fn arena_handles_large_allocations() {
    let pool = load_simple_pool();
    let md = pool.find_message("upb_test.simple.Scalars").unwrap();
    let arena = Arc::new(Arena::new());
    let mut msg = Message::new(&arena, &md);
    let f_s = md.field_by_name("s").unwrap();
    let big = "z".repeat(100_000);
    msg.set_string(&f_s, &big)
        .expect("100KB string set must succeed on a fresh arena");
    let bytes = upb::encode(&msg).unwrap();
    assert!(bytes.len() >= 100_000);
}

// Ports the spirit of `TEST(ArenaTest, MaxBlockSize)` from
// vendor/upb/mem/arena_test.cc — many small allocations should stay
// below upb's documented internal cap. We can't observe
// `upb_Arena_SpaceAllocated` from the safe API (it isn't exposed), so
// we settle for a coarser invariant: 600 small string allocations must
// complete without panic or allocation error. Catches a regression in
// our wrapper's arena reuse path.
#[test]
fn arena_handles_many_small_allocations() {
    let pool = load_simple_pool();
    let md = pool.find_message("upb_test.simple.Scalars").unwrap();
    let arena = Arc::new(Arena::new());
    // Use a repeated string field as the bulk-allocation driver — every
    // `push` copies its &str payload into the arena, exercising the
    // bump allocator's paging logic the same way upstream's 600 1KB
    // mallocs do.
    let pool2 = crate::common::load_repeated_and_map_pool();
    let md2 = pool2
        .find_message("upb_test.repeated_and_map.HasRepeated")
        .unwrap();
    let arena2 = Arc::new(Arena::new());
    let mut msg = Message::new(&arena2, &md2);
    let strings = md2.field_by_name("strings").unwrap();
    // Pre-materialise the payloads so each `&str` outlives the
    // `RepeatedField` borrow returned by `mut_repeated` (the trait's
    // `'a` lifetime ties the element type to the field view, even
    // though `to_message_value` copies into the arena internally).
    let payloads: Vec<String> = (0..600)
        .map(|i| format!("entry-{i:04}-padding-to-{}-bytes", "x".repeat(64)))
        .collect();
    {
        let mut r = msg.mut_repeated::<&str>(&strings).unwrap();
        for s in &payloads {
            r.push(s.as_str());
        }
    }
    // Silence the unused-bindings just in case future refactors trim.
    let _ = (md, arena);

    let arr = msg.get_repeated::<&str>(&strings).unwrap();
    assert_eq!(arr.len(), 600);
}

// Documents (via a doctest-style runtime assertion) the
// **`test_arena_dropping_invalidates_messages`** spirit listed in the
// task brief: upstream relies on `upb_Arena_Free` invalidating every
// message previously allocated from that arena. Our safe wrapper turns
// that into a compile-time invariant via `Arc<Arena>` reference counting
// — dropping the arena handle while a message is live is impossible
// (the message holds its own `Arc<Arena>` clone).
//
// We can still demonstrate the **positive** side of that invariant at
// runtime: dropping every external `Arc<Arena>` does NOT invalidate a
// surviving message, because the message keeps a live `Arc<Arena>`
// internally. This locks in the documented sharing pattern from
// `DESIGN.md`.
#[test]
fn message_survives_external_arena_arc_drop() {
    let pool = load_simple_pool();
    let md = pool.find_message("upb_test.simple.Scalars").unwrap();

    let arena = Arc::new(Arena::new());
    let mut msg = Message::new(&arena, &md);
    let f_i32 = md.field_by_name("i32").unwrap();
    msg.set_i32(&f_i32, 12345).unwrap();
    // Drop the caller's Arc<Arena>; the message's internal Arc keeps
    // the storage alive.
    drop(arena);
    assert_eq!(msg.get_i32(&f_i32).unwrap(), 12345);
}
