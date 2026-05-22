//! Safe Rust wrapper around Google's upb protobuf runtime.
//!
//! See `DESIGN.md` for architecture and conventions. See `README.md`
//! for a user-oriented quick start.
//!
//! ## Modules
//!
//! - [`arena`] — bulk allocator for messages
//! - [`def_pool`] — descriptor pool + per-message/field/enum descriptors
//! - [`message`] — safe `Message` with typed and reflection-style accessors
//! - [`value`] — `Value`/`FieldType` for reflection-style access
//! - [`mod@decode`] — wire-format bytes → [`Message`]
//! - [`mod@encode`] — [`Message`] → wire-format bytes
//! - [`error`] — error types
//!
//! The raw FFI surface lives in the sibling `upb-sys` crate and is
//! re-aliased privately here as `sys`; users of this crate never touch
//! raw upb pointers.
//!
//! ## Cardinal rules
//!
//! - **No `unsafe fn` in the public API.** Every wrapper module
//!   contains `unsafe` only inside private function bodies with an
//!   accompanying `// SAFETY:` comment.
//! - **Lifetimes enforced by the borrow checker.** A `MessageDef`
//!   borrowed from a `DefPool` cannot outlive the pool; a `Message`
//!   cannot outlive its `Arena`.

#![doc(html_root_url = "https://docs.rs/upb/0.0.1")]
// `Arena` is intentionally !Send + !Sync (upb arenas are not
// thread-safe), but our public API uses `Arc<Arena>` for shared
// ownership of an arena's lifetime by multiple Messages. clippy's
// arc_with_non_send_sync flags every such site; silence it crate-wide
// because that ownership pattern is the documented design.
#![allow(clippy::arc_with_non_send_sync)]

// The raw FFI layer lives in the sibling `upb-sys` crate. Alias it as
// `sys` so existing `crate::sys::*` paths inside the wrapper modules
// keep resolving without any per-module rewrites. The lint-allow
// attributes that used to ride the inline `mod sys { include!(...) }`
// block now live in `upb-sys/src/lib.rs`, next to the generated code
// they apply to.
use upb_sys as sys;

pub mod arena;
pub mod decode;
pub mod def_pool;
pub mod encode;
pub mod error;
pub mod message;
pub mod value;

// Re-exports matching DESIGN.md's "Public API sketch". The `mini_table`
// re-exports land in a follow-up phase.
pub use arena::Arena;
pub use decode::{
    decode, decode_merge_raw, decode_merge_raw_with_options, decode_options, decode_raw_new,
    decode_raw_new_with_options,
};
pub use def_pool::{DefPool, EnumDef, FieldDef, FileDef, MessageDef};
pub use encode::{encode, encode_into, encode_raw, encode_with_options, encode_with_options_into};
pub use error::{DecodeStatus, EncodeStatus, Error, Result};
pub use message::{
    MapField, MapFieldIter, MapKey, MapValue, Message, RepeatedElement, RepeatedField,
    RepeatedFieldIter,
};
pub use value::{FieldType, Value};

#[cfg(test)]
mod tests {
    use crate::sys;

    #[test]
    fn crate_compiles() {
        // Sentinel: agents fill in real tests as modules land.
    }

    #[test]
    fn arena_create_and_free() {
        // Pure FFI smoke test — proves the vendored upb C archive is
        // linked and bindgen produced callable symbols. The
        // type-checked equivalent now lives in `arena::tests`.
        unsafe {
            let arena = sys::upb_Arena_New();
            assert!(!arena.is_null(), "upb_Arena_New returned null");
            sys::upb_Arena_Free(arena);
        }
    }
}
