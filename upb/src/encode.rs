//! Wire-format encode: [`Message`] → bytes.
//!
//! Two entry points:
//!
//! - [`encode`] — convenience wrapper that produces a freshly-allocated
//!   `Vec<u8>` owned by the caller. The arena that backs the message
//!   may be dropped immediately after — the returned `Vec` is a copy.
//! - [`encode_into`] — re-uses a caller-supplied `Vec<u8>` (clears it
//!   first). Lets the caller amortise allocations across encodes.
//!
//! Both call into upb's `upb_Encode`, which writes into the message's
//! own arena. We always copy the result out so callers don't have to
//! reason about arena lifetimes for the encoded bytes.
//!
//! ## Errors
//!
//! upb's encode path can only fail in three documented ways
//! ([`EncodeStatus`]): OutOfMemory, MaxDepthExceeded, MissingRequired.
//! Each maps onto an [`Error::Encode`] variant. There are no other
//! failure modes — in particular, encode does not validate wire-format
//! invariants on the way out (data inside the message is trusted).
//!
//! [`EncodeStatus`]: crate::EncodeStatus

use std::os::raw::c_char;

use crate::error::{Error, Result};
use crate::message::Message;
use crate::sys;

/// Encode `msg` to a freshly-allocated `Vec<u8>`.
///
/// The returned `Vec` is owned by the caller; the message's arena may
/// be dropped independently afterwards.
///
/// # Errors
///
/// Returns [`Error::Encode`] with the matching [`crate::EncodeStatus`]
/// on upb-level failure. Won't panic on any valid `Message`.
pub fn encode(msg: &Message) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    encode_into(msg, &mut out)?;
    Ok(out)
}

/// Encode `msg` to a freshly-allocated `Vec<u8>` with option flags.
///
/// `options` is a bitmask of `kUpb_EncodeOption_*` constants:
/// - `kUpb_EncodeOption_Deterministic` (1): produce canonical field
///   ordering for reproducible output across runs/platforms.
/// - `kUpb_EncodeOption_CheckRequired` (4): fail with
///   [`crate::EncodeStatus::MissingRequired`] if any `required` proto2
///   field is absent.
///
/// # Errors
///
/// Same as [`encode`]. `MissingRequired` is surfaced as an error rather
/// than panic when `CheckRequired` is in `options`.
pub fn encode_with_options(msg: &Message, options: i32) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    encode_with_options_into(msg, options, &mut out)?;
    Ok(out)
}

/// Encode `msg` into the caller-supplied buffer with option flags.
///
/// See [`encode_with_options`] for available options. `dest` is
/// cleared first.
pub fn encode_with_options_into(msg: &Message, options: i32, dest: &mut Vec<u8>) -> Result<()> {
    dest.clear();

    let mut buf: *mut c_char = std::ptr::null_mut();
    let mut size: usize = 0;

    // SAFETY: same as `encode_into`; `options` is a plain int bitmask
    // that upb interprets but never retains.
    let status = unsafe {
        sys::upb_Encode(
            msg.raw() as *const sys::upb_Message,
            msg.mini_table(),
            options,
            msg.arena().as_ptr(),
            &mut buf,
            &mut size,
        )
    };

    if status != sys::upb_EncodeStatus::kUpb_EncodeStatus_Ok {
        return Err(Error::Encode(status.into()));
    }

    if size == 0 {
        return Ok(());
    }
    debug_assert!(!buf.is_null());

    // SAFETY: upb wrote `size` bytes into the message's arena.
    unsafe {
        let src = std::slice::from_raw_parts(buf as *const u8, size);
        dest.extend_from_slice(src);
    }
    Ok(())
}

/// Encode a raw `upb_Message*` / mini-table pair without constructing a
/// safe [`Message`] wrapper. This is used by the PyO3 layer where we
/// have raw pointers but no safe handle.
///
/// The encoded bytes are written into `msg_arena` (the message's own arena)
/// and immediately copied into a `Vec<u8>` that the caller owns.
///
/// # Safety
/// - `raw_msg` must be a live `upb_Message*` allocated in (or sharing)
///   `msg_arena`. Sub-messages are also expected to be within the same
///   arena chain.
/// - `mini_table` must be the mini-table that `raw_msg` was created against.
/// - `msg_arena` must remain live for the duration of this call.
pub unsafe fn encode_raw(
    raw_msg: *const sys::upb_Message,
    mini_table: *const sys::upb_MiniTable,
    options: i32,
    encode_arena: &crate::Arena,
) -> Result<Vec<u8>> {
    // `encode_arena` is used for the encoded output buffer allocation.
    // Callers should pass a fresh scratch arena to avoid contending with
    // the message's own arena during encoding.
    let mut buf: *mut c_char = std::ptr::null_mut();
    let mut size: usize = 0;

    // SAFETY: caller guarantees raw_msg / mini_table are valid.
    let status = unsafe {
        sys::upb_Encode(
            raw_msg,
            mini_table,
            options,
            encode_arena.as_ptr(),
            &mut buf,
            &mut size,
        )
    };

    if status != sys::upb_EncodeStatus::kUpb_EncodeStatus_Ok {
        return Err(Error::Encode(status.into()));
    }

    if size == 0 {
        return Ok(Vec::new());
    }
    debug_assert!(!buf.is_null());

    // Copy the encoded bytes out. The buffer lives in msg_arena which the
    // caller keeps alive, but we copy anyway so the Vec is self-contained.
    let mut out = Vec::with_capacity(size);
    // SAFETY: upb allocated `size` bytes in msg_arena.
    unsafe {
        let src = std::slice::from_raw_parts(buf as *const u8, size);
        out.extend_from_slice(src);
    }
    Ok(out)
}

/// Encode `msg` into the caller-supplied buffer.
///
/// `dest` is cleared first so the encoded bytes always start at index
/// zero. If `dest`'s existing `capacity` already covers the encoded
/// size, no allocation happens during the copy.
///
/// # Errors
///
/// Same as [`encode`].
pub fn encode_into(msg: &Message, dest: &mut Vec<u8>) -> Result<()> {
    dest.clear();

    // upb_Encode writes the result into the message's arena. We copy
    // out and let the arena hold onto the buffer for the rest of its
    // life (arenas free in one shot on drop).
    let mut buf: *mut c_char = std::ptr::null_mut();
    let mut size: usize = 0;

    // SAFETY: `msg.raw()` is a live `upb_Message*` whose backing arena
    // is the one we pass for the encoder's scratch allocations.
    // `msg.mini_table()` is the matching mini-table (set when the
    // message was constructed). `buf` / `size` are out-parameters upb
    // writes to.
    let status = unsafe {
        sys::upb_Encode(
            msg.raw() as *const sys::upb_Message,
            msg.mini_table(),
            0,
            msg.arena().as_ptr(),
            &mut buf,
            &mut size,
        )
    };

    if status != sys::upb_EncodeStatus::kUpb_EncodeStatus_Ok {
        return Err(Error::Encode(status.into()));
    }

    // size==0 is legal (empty message): buf is unspecified in that
    // case; skip the copy.
    if size == 0 {
        return Ok(());
    }
    debug_assert!(!buf.is_null(), "upb_Encode returned size>0 with NULL buf");

    dest.reserve(size);
    // SAFETY: `buf` points to `size` bytes of valid memory inside the
    // message's arena (upb guarantees this on Ok). The slice is
    // non-overlapping with `dest`'s storage (separate allocations).
    // `dest` has reserved capacity above; we set_len after copying.
    unsafe {
        let src = std::slice::from_raw_parts(buf as *const u8, size);
        dest.extend_from_slice(src);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arena::Arena;
    use crate::decode::decode;
    use crate::def_pool::DefPool;
    use std::sync::Arc;

    const SIMPLE_FDS: &[u8] = include_bytes!("../tests/fixtures/simple.fds");

    fn simple_pool() -> DefPool {
        let pool = DefPool::new();
        pool.add_serialized_set(SIMPLE_FDS)
            .expect("load simple.fds");
        pool
    }

    #[test]
    fn encode_empty_message_is_zero_bytes() {
        let pool = simple_pool();
        let md = pool.find_message("upb_test.simple.Scalars").unwrap();
        let arena = Arc::new(Arena::new());
        let msg = Message::new(&arena, &md);
        let bytes = encode(&msg).unwrap();
        assert!(
            bytes.is_empty(),
            "empty proto3 message encodes to zero bytes"
        );
    }

    #[test]
    fn encode_then_decode_roundtrip_single_field() {
        let pool = simple_pool();
        let md = pool.find_message("upb_test.simple.Scalars").unwrap();
        let arena = Arc::new(Arena::new());
        let mut msg = Message::new(&arena, &md);
        let f_s = md.field_by_name("s").unwrap();
        msg.set_string(&f_s, "encode-me").unwrap();

        let bytes = encode(&msg).unwrap();
        assert!(!bytes.is_empty());

        let arena2 = Arc::new(Arena::new());
        let decoded = decode(&bytes, &md, &arena2).unwrap();
        assert_eq!(decoded.get_string(&f_s).unwrap(), "encode-me");
    }

    #[test]
    fn encode_into_reuses_buffer_and_clears_old_data() {
        let pool = simple_pool();
        let md = pool.find_message("upb_test.simple.Scalars").unwrap();
        let arena = Arc::new(Arena::new());
        let mut msg = Message::new(&arena, &md);
        let f_i32 = md.field_by_name("i32").unwrap();
        msg.set_i32(&f_i32, 42).unwrap();

        let mut buf: Vec<u8> = vec![0xDE, 0xAD, 0xBE, 0xEF, 0xCA, 0xFE];
        let cap_before = buf.capacity();
        encode_into(&msg, &mut buf).unwrap();
        // Buffer is cleared and refilled — the original 0xDEADBEEFCAFE
        // must be gone (the encoded bytes for `i32 = 42` are short).
        assert!(!buf.starts_with(&[0xDE, 0xAD, 0xBE, 0xEF]));
        // Reusing a same-cap Vec shouldn't have shrunk it.
        assert!(buf.capacity() >= cap_before);
    }
}
