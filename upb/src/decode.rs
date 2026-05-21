//! Wire-format decode: bytes → [`Message`].
//!
//! The free function [`decode`] is the safe entry point; it wraps
//! `upb_Decode`, returning typed errors instead of raw status codes.
//!
//! ## Lifetime relationship
//!
//! The returned [`Message`] borrows storage from `arena`. The arena
//! must therefore stay alive at least as long as the message (and any
//! sub-message / repeated / map view drawn out of it). [`Message`]
//! holds an `Arc<Arena>` internally for exactly this reason — the
//! caller's `Arc<Arena>` and the message's `Arc<Arena>` share the
//! same underlying allocator.
//!
//! ## Borrow semantics for string/bytes
//!
//! The default decode path used here copies wire string/bytes into the
//! arena before storing them inside the message. Callers can therefore
//! drop the source `bytes` slice immediately — the decoded message has
//! its own copy.
//!
//! ## Pool-lifetime invariant
//!
//! `msg_def` is borrowed for the duration of the call only. Internally
//! we read out its mini-table pointer (which lives with the parent
//! `DefPool`, not with the `MessageDef` value); the resulting
//! [`Message`] therefore retains a raw pointer into that pool. The
//! caller must keep the pool alive for as long as the message lives —
//! the same invariant documented on [`Message::new`].

use std::ptr::NonNull;
use std::sync::Arc;

use crate::arena::Arena;
use crate::def_pool::MessageDef;
use crate::error::{Error, Result};
use crate::message::Message;
use crate::sys;

/// Decode wire bytes into a fresh [`Message`] allocated in `arena`.
///
/// Returns a [`Message`] whose storage lives in `arena`. The arena
/// pointer is shared via `Arc`, so the caller's `arena` handle may be
/// dropped freely — the message keeps its own reference.
///
/// # Errors
///
/// - [`Error::Decode`] with the matching [`crate::DecodeStatus`] if upb
///   rejects the wire bytes (malformed, bad UTF-8, max depth, OOM).
///
/// Never panics on garbage input. Truncated, oversized, or otherwise
/// adversarial bytes all surface as `Err`.
///
/// # Example
///
/// ```ignore
/// // Pseudocode — actual usage needs a populated DefPool.
/// let arena = std::sync::Arc::new(upb::Arena::new());
/// let msg = upb::decode(&wire_bytes, &msg_def, &arena)?;
/// ```
pub fn decode<'pool>(
    bytes: &[u8],
    msg_def: &MessageDef<'pool>,
    arena: &Arc<Arena>,
) -> Result<Message> {
    let mini_table = msg_def.mini_table();
    // SAFETY: `mini_table` was produced by upb for a live MessageDef
    // borrowed from a live DefPool; `arena.as_ptr()` is a live
    // `upb_Arena*`. `upb_Message_New` returns null only on OOM.
    let raw_msg = unsafe { sys::upb_Message_New(mini_table, arena.as_ptr()) };
    let raw_msg =
        NonNull::new(raw_msg).ok_or(Error::Decode(crate::error::DecodeStatus::OutOfMemory))?;

    // Handle the empty-input case explicitly: upb is happy to decode an
    // empty message body, but `bytes.as_ptr()` for a zero-length slice
    // can legally be a non-null dangling pointer; pass NULL instead so
    // the C side receives a well-defined input.
    let (buf_ptr, buf_len) = if bytes.is_empty() {
        (std::ptr::null(), 0usize)
    } else {
        (bytes.as_ptr() as *const std::os::raw::c_char, bytes.len())
    };

    // SAFETY: `bytes` is a live slice (or empty, handled above);
    // `raw_msg` is a fresh message allocated in `arena`; `mini_table`
    // is a `'static`-like pool pointer. The extension registry is
    // explicitly null (Phase 2 territory); options are 0 (defaults).
    // upb may allocate from `arena` for string copies / sub-messages.
    let status = unsafe {
        sys::upb_Decode(
            buf_ptr,
            buf_len,
            raw_msg.as_ptr(),
            mini_table,
            std::ptr::null(),
            0,
            arena.as_ptr(),
        )
    };

    if status != sys::upb_DecodeStatus::kUpb_DecodeStatus_Ok {
        return Err(Error::Decode(status.into()));
    }

    Ok(Message::from_parts(Arc::clone(arena), raw_msg, mini_table))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::def_pool::DefPool;
    use crate::encode::encode;

    const SIMPLE_FDS: &[u8] = include_bytes!("../tests/fixtures/simple.fds");

    fn simple_pool() -> DefPool {
        let pool = DefPool::new();
        pool.add_serialized_set(SIMPLE_FDS)
            .expect("load simple.fds");
        pool
    }

    #[test]
    fn decode_empty_message_succeeds() {
        // Zero-length wire input is a valid empty message of any type.
        let pool = simple_pool();
        let md = pool.find_message("upb_test.simple.Scalars").unwrap();
        let arena = Arc::new(Arena::new());
        let msg = decode(&[], &md, &arena).expect("empty body decodes");
        // Every field reads back as default zero.
        let f_i32 = md.field_by_name("i32").unwrap();
        assert_eq!(msg.get_i32(&f_i32).unwrap(), 0);
    }

    #[test]
    fn decode_then_read_scalar_roundtrip() {
        // Round-trip a hand-encoded message and verify the decoded
        // scalar matches.
        let pool = simple_pool();
        let md = pool.find_message("upb_test.simple.Scalars").unwrap();
        let arena = Arc::new(Arena::new());
        let mut src = Message::new(&arena, &md);
        let f_i32 = md.field_by_name("i32").unwrap();
        src.set_i32(&f_i32, -7).unwrap();
        let bytes = encode(&src).unwrap();
        assert!(!bytes.is_empty(), "encoded i32=-7 should not be empty");

        let arena2 = Arc::new(Arena::new());
        let decoded = decode(&bytes, &md, &arena2).unwrap();
        assert_eq!(decoded.get_i32(&f_i32).unwrap(), -7);
    }

    #[test]
    fn decode_garbage_returns_err_not_panic() {
        // Random high-bit bytes are not valid wire format and must be
        // rejected with a typed error, never a panic.
        let pool = simple_pool();
        let md = pool.find_message("upb_test.simple.Scalars").unwrap();
        let arena = Arc::new(Arena::new());
        // A run of continuation bytes — invalid varint (overlong / no
        // terminator), guaranteed Malformed.
        let garbage: &[u8] = &[0xff; 64];
        let err = decode(garbage, &md, &arena).unwrap_err();
        assert!(matches!(err, Error::Decode(_)));
    }

    #[test]
    fn decode_truncated_returns_err() {
        // Encode a string field, lop off the last byte so the
        // length-delimited payload is short, expect Malformed.
        let pool = simple_pool();
        let md = pool.find_message("upb_test.simple.Scalars").unwrap();
        let arena = Arc::new(Arena::new());
        let mut src = Message::new(&arena, &md);
        let f_s = md.field_by_name("s").unwrap();
        src.set_string(&f_s, "abcdef").unwrap();
        let bytes = encode(&src).unwrap();
        assert!(bytes.len() >= 2);

        let truncated = &bytes[..bytes.len() - 1];
        let arena2 = Arc::new(Arena::new());
        let err = decode(truncated, &md, &arena2).unwrap_err();
        assert!(matches!(err, Error::Decode(_)));
    }
}
