//! Safe `Message` wrapper with typed and reflection-style accessors.
//!
//! A [`Message`] holds an `Arc<Arena>` plus a raw `upb_Message*` pointing
//! into that arena. The Arc keeps the backing memory alive for as long
//! as *any* handle (parent, sub-message view, repeated/map view) is
//! still around.
//!
//! ## Two access styles
//!
//! - **Typed** (`get_i32`, `set_string`, `get_repeated_i32`, …) — caller
//!   knows the field's type at compile time. Mismatch returns
//!   [`Error::FieldTypeMismatch`].
//! - **Reflection** ([`Message::get_field`], [`Message::set_field`]) —
//!   caller dispatches on a [`Value`] enum. Slower (one extra match) but
//!   handy for generic code.
//!
//! ## Defaults
//!
//! For proto3 scalars upb returns the type's zero value when a field has
//! never been set on the wire. We surface that as-is — the safe API does
//! **not** synthesise `Option<T>` for unset scalars. Use [`has_field`]
//! for explicit presence (proto2 fields or proto3 message-typed fields).
//!
//! ## Borrowed strings / bytes
//!
//! [`get_string`] and [`get_bytes`] return slices whose lifetime is tied
//! to `&self`. The borrow checker therefore refuses any use after the
//! message is dropped or re-borrowed mutably.
//!
//! [`get_string`]: Message::get_string
//! [`get_bytes`]: Message::get_bytes
//! [`has_field`]: Message::has_field

use std::marker::PhantomData;
use std::os::raw::c_char;
use std::ptr::NonNull;
use std::sync::Arc;

use crate::arena::Arena;
use crate::def_pool::{FieldDef, MessageDef};
use crate::error::Error;
use crate::sys;
use crate::value::{FieldType, Value};

// ---------------------------------------------------------------------
// Message
// ---------------------------------------------------------------------

/// A protobuf message allocated inside a [`crate::Arena`].
///
/// Owns an `Arc<Arena>` so sub-message views can outlive the parent
/// `Message` (the arena stays alive as long as any view does). The raw
/// `upb_Message*` is owned by that arena — `Message` itself has no
/// `Drop` work.
///
/// ## Construction & lifetime relationship with the descriptor
///
/// [`Message::new`] takes `&Arc<Arena>` and `&MessageDef`. The arena
/// supplies storage; the `MessageDef` supplies the mini-table that upb
/// uses to interpret the bytes. **Only the mini-table pointer is
/// retained** — the `MessageDef` reference itself is dropped after the
/// call.
///
/// The mini-table lives inside the [`DefPool`] that produced
/// `MessageDef`. The caller must keep that pool alive for as long as the
/// `Message` (and any of its sub-messages, repeated/map views, etc.) is
/// in use. This crate cannot enforce that with lifetimes because the
/// pool's lifetime is logically separate from the arena's, but the
/// invariant is exactly the same as the standard upb usage pattern:
/// long-lived pool, many short-lived arenas/messages.
///
/// [`DefPool`]: crate::DefPool
pub struct Message {
    /// Arc so sub-messages can outlive the parent `Message` while still
    /// holding live pointers into the shared arena.
    arena: Arc<Arena>,
    /// Raw pointer into `arena`. Never observably null.
    raw: NonNull<sys::upb_Message>,
    /// Mini-table for this message — used for whole-message ops like
    /// `Clear` and for closed-enum sets. Points into the `DefPool`'s
    /// internal arena; the pool's lifetime invariant (documented on
    /// [`Message::new`]) keeps it alive.
    mini_table: *const sys::upb_MiniTable,
}

impl Message {
    /// Construct a new empty message of the given type, allocated in
    /// `arena`.
    ///
    /// `arena` is taken by `&Arc<Arena>` so the caller doesn't have to
    /// clone explicitly; internally we bump the refcount. `msg_def` is
    /// borrowed only for the construction call — only its mini-table
    /// pointer is retained. See the [type-level docs](Self) for the
    /// pool-lifetime invariant.
    ///
    /// # Panics
    /// Panics on arena OOM (matches the panic policy of [`Arena::new`]).
    ///
    /// [`Arena::new`]: crate::Arena::new
    pub fn new(arena: &Arc<Arena>, msg_def: &MessageDef<'_>) -> Self {
        let mini_table = msg_def.mini_table();
        // SAFETY: `mini_table` was produced by upb for a live MessageDef
        // borrowed from a live DefPool; `arena.as_ptr()` is a live
        // `upb_Arena*`. `upb_Message_New` returns null only on OOM —
        // which we treat as a panic, matching `Arena::new`.
        let raw = unsafe { sys::upb_Message_New(mini_table, arena.as_ptr()) };
        let raw = NonNull::new(raw).expect("upb_Message_New returned null (OOM)");
        Self {
            arena: Arc::clone(arena),
            raw,
            mini_table,
        }
    }

    /// Construct a `Message` from already-allocated parts. Used by the
    /// decode path (which calls `upb_Decode` into a freshly-allocated
    /// `upb_Message*`) and by sub-message accessors.
    ///
    /// `mini_table` must be the mini-table that `raw` was constructed
    /// against; mixing them is UB. All call sites in this crate read it
    /// straight back out of the originating `MessageDef`.
    pub(crate) fn from_parts(
        arena: Arc<Arena>,
        raw: NonNull<sys::upb_Message>,
        mini_table: *const sys::upb_MiniTable,
    ) -> Self {
        Self {
            arena,
            raw,
            mini_table,
        }
    }

    /// Borrow the arena backing this message. Useful when allocating
    /// strings or sub-messages that need to share the same lifetime.
    pub fn arena(&self) -> &Arena {
        &self.arena
    }

    /// Clone the underlying `Arc<Arena>`. `pub(crate)` so sub-message
    /// views can re-share ownership without forcing the caller to do it.
    #[allow(dead_code)]
    pub(crate) fn arena_arc(&self) -> Arc<Arena> {
        Arc::clone(&self.arena)
    }

    /// Raw `upb_Message*` accessor. `pub(crate)` so internal accessors
    /// and encode/decode can hand the pointer to upb without exposing it.
    pub(crate) fn raw(&self) -> *mut sys::upb_Message {
        self.raw.as_ptr()
    }

    /// Mini-table pointer accessor. `pub(crate)` for the encode path
    /// (which needs `upb_Encode(msg, mini_table, ...)`).
    #[allow(dead_code)]
    pub(crate) fn mini_table(&self) -> *const sys::upb_MiniTable {
        self.mini_table
    }

    // ---------------------------------------------------------------
    // has / clear
    // ---------------------------------------------------------------

    /// True iff the field is explicitly set on the wire. Returns the
    /// underlying upb hasbit / submessage-pointer state, so:
    ///
    /// - proto2 fields with explicit presence (`optional`, `required`)
    ///   report set/unset accurately.
    /// - proto3 *scalar* fields without `optional` always report `false`
    ///   from upb (proto3 strips presence for plain scalars).
    /// - proto3 *message* fields and proto3 `optional` scalars report
    ///   set/unset accurately.
    pub fn has_field(&self, field: &FieldDef<'_>) -> bool {
        let mt = field_mini_table(field);
        // SAFETY: `self.raw` is a live message of `self.mini_table` shape;
        // `mt` belongs to the same descriptor graph as `self.mini_table`
        // (the caller is expected to use a FieldDef from the same pool —
        // we cannot statically prove it, but mixing pools is the same
        // class of misuse as feeding upb a stale pointer). The C call
        // reads only the message header + the field's hasbit slot.
        unsafe { sys::upb_Message_HasBaseField(self.raw.as_ptr(), mt) }
    }

    /// Clear a single field. Equivalent to upb's
    /// `upb_Message_ClearBaseField`.
    pub fn clear_field(&mut self, field: &FieldDef<'_>) {
        let mt = field_mini_table(field);
        // SAFETY: see `has_field`. The set/clear bit of one field is the
        // only state touched.
        unsafe { sys::upb_Message_ClearBaseField(self.raw.as_ptr(), mt) }
    }
}

// ---------------------------------------------------------------------
// Typed scalar accessors
// ---------------------------------------------------------------------

/// Generates a typed get/set pair for a scalar field.
///
/// - `$rust`: the Rust primitive type (e.g. `i32`).
/// - `$variant`: the [`FieldType`] variant the field must report.
/// - `$get_sym` / `$set_sym`: the upb C functions to dispatch to.
/// - `$default`: the upb default value passed into the `Get*` call
///   (matches the type's zero).
macro_rules! impl_scalar_accessor {
    (
        $(#[$gattr:meta])*
        $get_name:ident,
        $(#[$sattr:meta])*
        $set_name:ident,
        $rust:ty,
        $variant:expr,
        $get_sym:path,
        $set_sym:path,
        $default:expr $(,)?
    ) => {
        $(#[$gattr])*
        pub fn $get_name(&self, field: &FieldDef<'_>) -> crate::Result<$rust> {
            type_check(field, $variant)?;
            scalar_repeated_guard(field)?;
            let mt = field_mini_table(field);
            // SAFETY: `self.raw` is a live `upb_Message*`; `mt` is the
            // matching mini-table-field pointer (caller-supplied via
            // FieldDef from the same pool as `self.mini_table`). The
            // upb getter only reads.
            Ok(unsafe { $get_sym(self.raw.as_ptr(), mt, $default) })
        }

        $(#[$sattr])*
        pub fn $set_name(&mut self, field: &FieldDef<'_>, value: $rust) -> crate::Result<()> {
            type_check(field, $variant)?;
            scalar_repeated_guard(field)?;
            let mt = field_mini_table(field);
            // SAFETY: as above. The universal setter (`upb_Message_Set*`)
            // can allocate on the message arena to grow the extension
            // table when needed; we pass our own arena pointer for that.
            // It returns false only on alloc failure — surface as
            // Encode/OOM-style error? upb's `upb_Message_SetInt32` (and
            // the rest of the universal setters) only allocate for
            // extension fields; for base fields they're infallible.
            // Treat a false return as OOM mapped to PoolAdd-style; we
            // don't have a direct enum but `Error::Decode(OutOfMemory)`
            // is the closest fit *and* the same status upb internally
            // uses elsewhere for arena OOM.
            let ok = unsafe { $set_sym(self.raw.as_ptr(), mt, value, self.arena.as_ptr()) };
            if ok {
                Ok(())
            } else {
                Err(Error::Decode(crate::error::DecodeStatus::OutOfMemory))
            }
        }
    };
}

impl Message {
    impl_scalar_accessor!(
        /// Get a `bool` field. Returns `false` for unset proto3 scalars.
        get_bool,
        /// Set a `bool` field.
        set_bool,
        bool,
        FieldType::Bool,
        sys::upb_Message_GetBool,
        sys::upb_Message_SetBool,
        false,
    );

    impl_scalar_accessor!(
        /// Get an `int32` field. Returns `0` for unset proto3 scalars.
        get_i32,
        /// Set an `int32` field.
        set_i32,
        i32,
        FieldType::Int32,
        sys::upb_Message_GetInt32,
        sys::upb_Message_SetInt32,
        0,
    );

    impl_scalar_accessor!(
        /// Get an `int64` field. Returns `0` for unset proto3 scalars.
        get_i64,
        /// Set an `int64` field.
        set_i64,
        i64,
        FieldType::Int64,
        sys::upb_Message_GetInt64,
        sys::upb_Message_SetInt64,
        0,
    );

    impl_scalar_accessor!(
        /// Get a `uint32` field. Returns `0` for unset proto3 scalars.
        get_u32,
        /// Set a `uint32` field.
        set_u32,
        u32,
        FieldType::UInt32,
        sys::upb_Message_GetUInt32,
        sys::upb_Message_SetUInt32,
        0,
    );

    impl_scalar_accessor!(
        /// Get a `uint64` field. Returns `0` for unset proto3 scalars.
        get_u64,
        /// Set a `uint64` field.
        set_u64,
        u64,
        FieldType::UInt64,
        sys::upb_Message_GetUInt64,
        sys::upb_Message_SetUInt64,
        0,
    );

    impl_scalar_accessor!(
        /// Get a `float` field. Returns `0.0` for unset proto3 scalars.
        get_f32,
        /// Set a `float` field.
        set_f32,
        f32,
        FieldType::Float,
        sys::upb_Message_GetFloat,
        sys::upb_Message_SetFloat,
        0.0,
    );

    impl_scalar_accessor!(
        /// Get a `double` field. Returns `0.0` for unset proto3 scalars.
        get_f64,
        /// Set a `double` field.
        set_f64,
        f64,
        FieldType::Double,
        sys::upb_Message_GetDouble,
        sys::upb_Message_SetDouble,
        0.0,
    );

    // -----------------------------------------------------------------
    // string / bytes (borrowed-return semantics)
    // -----------------------------------------------------------------

    /// Get a `string` field. Returns `""` for unset proto3 scalars.
    ///
    /// The returned slice borrows from this message's arena and is
    /// valid for the lifetime of `&self`. Mutating the message (or
    /// dropping all `Arc<Arena>` handles to its arena) invalidates the
    /// borrow — the borrow checker enforces both.
    pub fn get_string(&self, field: &FieldDef<'_>) -> crate::Result<&str> {
        type_check(field, FieldType::String)?;
        scalar_repeated_guard(field)?;
        let bytes = self.get_string_or_bytes_raw(field);
        std::str::from_utf8(bytes).map_err(|_| {
            // upb decode rejects bad UTF-8 by default; reaching here
            // means the user previously set raw bytes via the (unsafe)
            // FFI surface. Surface as a decode-time bad-utf8.
            Error::Decode(crate::error::DecodeStatus::BadUtf8)
        })
    }

    /// Get a `bytes` field. Returns `b""` for unset proto3 scalars.
    ///
    /// Same lifetime semantics as [`get_string`](Self::get_string).
    pub fn get_bytes(&self, field: &FieldDef<'_>) -> crate::Result<&[u8]> {
        type_check(field, FieldType::Bytes)?;
        scalar_repeated_guard(field)?;
        Ok(self.get_string_or_bytes_raw(field))
    }

    /// Internal: identical wire behaviour for `string` and `bytes`,
    /// differing only in the public type returned.
    fn get_string_or_bytes_raw(&self, field: &FieldDef<'_>) -> &[u8] {
        let mt = field_mini_table(field);
        let default = sys::upb_StringView {
            data: std::ptr::null(),
            size: 0,
        };
        // SAFETY: `self.raw` + `mt` live as discussed. The returned
        // `upb_StringView` borrows from the message's arena, so the
        // resulting slice is valid for the lifetime of `&self`.
        let sv = unsafe { sys::upb_Message_GetString(self.raw.as_ptr(), mt, default) };
        unsafe { string_view_to_slice(sv) }
    }

    /// Set a `string` field (copies into the arena).
    pub fn set_string(&mut self, field: &FieldDef<'_>, value: &str) -> crate::Result<()> {
        type_check(field, FieldType::String)?;
        scalar_repeated_guard(field)?;
        self.set_string_or_bytes_raw(field, value.as_bytes())
    }

    /// Set a `bytes` field (copies into the arena).
    pub fn set_bytes(&mut self, field: &FieldDef<'_>, value: &[u8]) -> crate::Result<()> {
        type_check(field, FieldType::Bytes)?;
        scalar_repeated_guard(field)?;
        self.set_string_or_bytes_raw(field, value)
    }

    fn set_string_or_bytes_raw(&mut self, field: &FieldDef<'_>, bytes: &[u8]) -> crate::Result<()> {
        let mt = field_mini_table(field);
        // upb's setter copies `bytes` into the message arena. The
        // `upb_StringView` we hand in is a (ptr, len) pair; upb never
        // retains it past the call.
        let sv = sys::upb_StringView {
            data: bytes.as_ptr() as *const c_char,
            size: bytes.len(),
        };
        // SAFETY: `self.raw` + `mt` live; `sv` is a (ptr,len) pair into
        // caller memory that upb reads before returning. Pass our own
        // arena for the copy.
        let ok =
            unsafe { sys::upb_Message_SetString(self.raw.as_ptr(), mt, sv, self.arena.as_ptr()) };
        if ok {
            Ok(())
        } else {
            Err(Error::Decode(crate::error::DecodeStatus::OutOfMemory))
        }
    }

    // -----------------------------------------------------------------
    // sub-message
    // -----------------------------------------------------------------

    /// Get a view of a sub-message field. Returns `None` if the field
    /// is unset.
    ///
    /// The returned [`Message`] shares this message's arena via `Arc`
    /// bump, so it can outlive `&self` if the caller stashes it.
    pub fn get_message(&self, field: &FieldDef<'_>) -> crate::Result<Option<Message>> {
        type_check(field, FieldType::Message)?;
        scalar_repeated_guard(field)?;
        let mt = field_mini_table(field);
        // SAFETY: `self.raw` + `mt` live; the getter returns either a
        // pointer into our arena or null.
        let raw = unsafe { sys::upb_Message_GetMessage(self.raw.as_ptr(), mt) };
        if raw.is_null() {
            return Ok(None);
        }
        let sub_mt = field
            .message_subtype()
            .ok_or(Error::InvalidDescriptor)?
            .mini_table();
        // SAFETY: the C API hands back `*const upb_Message`; we get a
        // `*mut` for storage but only ever return it through accessors
        // that take `&self`/`&mut self` appropriately.
        let raw_nn = NonNull::new(raw as *mut sys::upb_Message).expect("checked non-null above");
        Ok(Some(Message::from_parts(
            Arc::clone(&self.arena),
            raw_nn,
            sub_mt,
        )))
    }

    /// Replace a sub-message field with `value`. `value`'s arena is
    /// fused into this message's arena so both stay alive together.
    pub fn set_message(&mut self, field: &FieldDef<'_>, value: Message) -> crate::Result<()> {
        type_check(field, FieldType::Message)?;
        scalar_repeated_guard(field)?;
        let mt = field_mini_table(field);
        // upb requires the sub-message's storage to live as long as the
        // parent. The cheapest way is `upb_Arena_Fuse` — afterwards both
        // arenas share a refcount group. We keep our own Arc<Arena> as
        // well (so we don't rely on `value` outliving us).
        if !self.arena.fuse(value.arena()) {
            return Err(Error::Decode(crate::error::DecodeStatus::OutOfMemory));
        }
        // SAFETY: arenas are fused; `value.raw()` will remain valid as
        // long as our arena does. `upb_Message_SetMessage` writes only
        // the field's slot.
        unsafe { sys::upb_Message_SetMessage(self.raw.as_ptr(), mt, value.raw()) };
        Ok(())
    }

    /// Create (if absent) and return a mutable view of a sub-message
    /// field. Equivalent to upb's `Mutable` accessor.
    pub fn mut_message(&mut self, field: &FieldDef<'_>) -> crate::Result<Message> {
        type_check(field, FieldType::Message)?;
        scalar_repeated_guard(field)?;
        let mt = field_mini_table(field);
        let sub_def = field.message_subtype().ok_or(Error::InvalidDescriptor)?;
        let sub_mt = sub_def.mini_table();
        // SAFETY: live message + mini-table. `GetOrCreateMutableMessage`
        // either returns the existing sub-message or allocates a fresh
        // one in our arena.
        let raw = unsafe {
            sys::upb_Message_GetOrCreateMutableMessage(
                self.raw.as_ptr(),
                sub_mt,
                mt,
                self.arena.as_ptr(),
            )
        };
        let raw =
            NonNull::new(raw).ok_or(Error::Decode(crate::error::DecodeStatus::OutOfMemory))?;
        Ok(Message::from_parts(Arc::clone(&self.arena), raw, sub_mt))
    }

    // -----------------------------------------------------------------
    // enum
    // -----------------------------------------------------------------

    /// Get an enum field as its raw `i32` value. Use
    /// [`EnumDef::name_by_value`](crate::EnumDef::name_by_value) to
    /// recover the symbolic name.
    pub fn get_enum(&self, field: &FieldDef<'_>) -> crate::Result<i32> {
        type_check(field, FieldType::Enum)?;
        scalar_repeated_guard(field)?;
        let mt = field_mini_table(field);
        // Enums are stored as int32 in the wire format and in upb's
        // accessors. SAFETY: as for the scalar getters.
        Ok(unsafe { sys::upb_Message_GetInt32(self.raw.as_ptr(), mt, 0) })
    }

    /// Set an enum field by its raw `i32` value.
    pub fn set_enum(&mut self, field: &FieldDef<'_>, value: i32) -> crate::Result<()> {
        type_check(field, FieldType::Enum)?;
        scalar_repeated_guard(field)?;
        let mt = field_mini_table(field);
        // SAFETY: as for the scalar setters. Enum storage is int32.
        let ok =
            unsafe { sys::upb_Message_SetInt32(self.raw.as_ptr(), mt, value, self.arena.as_ptr()) };
        if ok {
            Ok(())
        } else {
            Err(Error::Decode(crate::error::DecodeStatus::OutOfMemory))
        }
    }

    // -----------------------------------------------------------------
    // reflection-style untyped access
    // -----------------------------------------------------------------

    /// Read a field generically, returning a [`Value`] tagged with the
    /// field's runtime type. Slower than the typed `get_*` family —
    /// prefer those when you know the type at compile time.
    ///
    /// Returns [`Error::FieldNotFound`] for unsupported field shapes
    /// (today: repeated and map fields, which have their own dedicated
    /// accessors).
    pub fn get_field(&self, field: &FieldDef<'_>) -> crate::Result<Value<'_>> {
        if field.is_repeated() || field.is_map() {
            return Err(Error::FieldNotFound {
                name: format!(
                    "{}: reflection-style get_field does not support repeated/map fields",
                    field.name()
                ),
            });
        }
        match field.field_type() {
            FieldType::Bool => self.get_bool(field).map(Value::Bool),
            FieldType::Int32 => self.get_i32(field).map(Value::Int32),
            FieldType::Int64 => self.get_i64(field).map(Value::Int64),
            FieldType::UInt32 => self.get_u32(field).map(Value::UInt32),
            FieldType::UInt64 => self.get_u64(field).map(Value::UInt64),
            FieldType::Float => self.get_f32(field).map(Value::Float),
            FieldType::Double => self.get_f64(field).map(Value::Double),
            FieldType::String => self.get_string(field).map(Value::String),
            FieldType::Bytes => self.get_bytes(field).map(Value::Bytes),
            FieldType::Enum => self.get_enum(field).map(Value::Enum),
            FieldType::Message => {
                // Note: returns Value::Message even when unset (yields a
                // freshly-allocated empty sub-message via Mutable). This
                // matches the reflective semantics most callers expect;
                // if you need to discriminate unset, use `has_field`.
                let sub = self.get_message(field)?;
                match sub {
                    Some(m) => Ok(Value::Message(m)),
                    None => {
                        // For an unset message field, fabricate an empty
                        // detached view in a fresh arena. The user can
                        // tell it's a "default" by calling `has_field`.
                        let sub_def = field.message_subtype().ok_or(Error::InvalidDescriptor)?;
                        let arena = Arc::new(Arena::new());
                        Ok(Value::Message(Message::new(&arena, &sub_def)))
                    }
                }
            }
        }
    }

    /// Write a field generically. The runtime type of `value` must
    /// match the field's declared type; otherwise returns
    /// [`Error::FieldTypeMismatch`].
    ///
    /// Repeated and map fields are not addressable through this entry
    /// point — use the dedicated `get_repeated_*` / `get_map_*`
    /// accessors instead.
    pub fn set_field(&mut self, field: &FieldDef<'_>, value: Value<'_>) -> crate::Result<()> {
        if field.is_repeated() || field.is_map() {
            return Err(Error::FieldNotFound {
                name: format!(
                    "{}: reflection-style set_field does not support repeated/map fields",
                    field.name()
                ),
            });
        }
        let want = field.field_type();
        let got = value.field_type();
        if want != got {
            return Err(Error::FieldTypeMismatch {
                name: field.name().to_string(),
                want,
                got,
            });
        }
        match value {
            Value::Bool(v) => self.set_bool(field, v),
            Value::Int32(v) => self.set_i32(field, v),
            Value::Int64(v) => self.set_i64(field, v),
            Value::UInt32(v) => self.set_u32(field, v),
            Value::UInt64(v) => self.set_u64(field, v),
            Value::Float(v) => self.set_f32(field, v),
            Value::Double(v) => self.set_f64(field, v),
            Value::String(v) => self.set_string(field, v),
            Value::Bytes(v) => self.set_bytes(field, v),
            Value::Enum(v) => self.set_enum(field, v),
            Value::Message(m) => self.set_message(field, m),
        }
    }

    // -----------------------------------------------------------------
    // equality / clone / merge
    // -----------------------------------------------------------------

    /// True iff the two messages have the same descriptor (mini-table)
    /// and identical field values, ignoring unknown fields.
    ///
    /// Both messages must have been constructed from the **same**
    /// `MessageDef` (or at least a `MessageDef` that produced the same
    /// mini-table). Comparing messages from different descriptors is not
    /// UB but may produce incorrect results.
    pub fn is_equal(&self, other: &Message) -> bool {
        if self.mini_table != other.mini_table {
            return false;
        }
        // SAFETY: both messages are live and share the same mini-table.
        // `options = 0` means "ignore unknown fields", matching the
        // upstream Python `__eq__` behaviour.
        unsafe {
            sys::upb_Message_IsEqual(
                self.raw.as_ptr(),
                other.raw.as_ptr(),
                self.mini_table,
                0,
            )
        }
    }

    /// Deep-clone this message into a fresh arena. The returned message
    /// is independent of the original (separate `Arc<Arena>` + copy of
    /// all field data).
    ///
    /// Returns `None` only on arena OOM (extremely rare).
    pub fn deep_clone(&self) -> Option<Message> {
        let new_arena = Arc::new(Arena::new());
        // SAFETY: `self.raw` is a live message; `new_arena.as_ptr()` is
        // a live arena. `upb_Message_DeepClone` copies all field data
        // into the new arena and returns a fresh `upb_Message*`, or null
        // on OOM.
        let raw = unsafe {
            sys::upb_Message_DeepClone(self.raw.as_ptr(), self.mini_table, new_arena.as_ptr())
        };
        let raw = NonNull::new(raw)?;
        Some(Message::from_parts(new_arena, raw, self.mini_table))
    }

    /// Merge fields from `src` into `self`. Fields set in `src` overwrite
    /// fields in `self`; unset fields in `src` are left unchanged in
    /// `self`. Both messages must share the same mini-table.
    ///
    /// Returns `false` on arena OOM (in which case `self` is partially
    /// modified — upb does not roll back on OOM).
    pub fn merge_from(&mut self, src: &Message) -> bool {
        // SAFETY: both messages are live; we pass our own arena for any
        // allocations needed when copying string/bytes/sub-message fields.
        // `extreg = null` means "no extension registry" — extension fields
        // are not merged (they are uncommon and P5 work).
        unsafe {
            sys::upb_Message_MergeFrom(
                self.raw.as_ptr(),
                src.raw.as_ptr(),
                self.mini_table,
                std::ptr::null(),
                self.arena.as_ptr(),
            )
        }
    }
}

impl std::fmt::Debug for Message {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // We deliberately don't print field values (could recurse
        // unboundedly through self-referential message graphs). The raw
        // pointer plus mini-table address is enough to disambiguate
        // identical-looking messages in logs.
        f.debug_struct("Message")
            .field("raw", &self.raw.as_ptr())
            .field("mini_table", &self.mini_table)
            .finish()
    }
}

// ---------------------------------------------------------------------
// RepeatedField
// ---------------------------------------------------------------------

/// Trait for types that can live in a [`RepeatedField`]. Implemented for
/// all proto scalar primitives, `&str`, `&[u8]`, and [`Message`].
///
/// `pub(crate)` constructors and FFI conversions keep this trait sealed
/// from external implementation — users only see the type-level
/// constraint when constructing a `RepeatedField<T>`.
pub trait RepeatedElement<'a>: Sized + sealed::Sealed {
    /// The [`FieldType`] this element kind corresponds to. Used to type-
    /// check the field at runtime.
    fn field_type() -> FieldType;

    /// Convert from an upb message value just read out of the array.
    ///
    /// `arena` is the parent message's arena — needed for `Message`
    /// elements so the sub-message handle shares the same Arc.
    /// `_mini_table` is the element's mini-table (for `Message`); other
    /// types ignore it.
    ///
    /// # Safety
    /// `val` must have been read from a `upb_Array` of the matching
    /// element type; e.g. reading an `i32` array element through the
    /// `Bytes` impl would be UB.
    unsafe fn from_message_value(
        val: sys::upb_MessageValue,
        arena: &Arc<Arena>,
        mini_table: *const sys::upb_MiniTable,
    ) -> Self;

    /// Convert into an upb message value suitable for
    /// `upb_Array_Append`. May copy into `arena` (e.g. string elements
    /// are copied so the array can outlive the source slice). Returns
    /// `None` only on arena OOM.
    fn to_message_value(self, arena: &Arena) -> Option<sys::upb_MessageValue>;
}

mod sealed {
    pub trait Sealed {}
}

impl sealed::Sealed for bool {}
impl sealed::Sealed for i32 {}
impl sealed::Sealed for i64 {}
impl sealed::Sealed for u32 {}
impl sealed::Sealed for u64 {}
impl sealed::Sealed for f32 {}
impl sealed::Sealed for f64 {}
impl sealed::Sealed for &str {}
impl sealed::Sealed for &[u8] {}
impl sealed::Sealed for crate::Message {}

macro_rules! impl_repeated_primitive {
    ($rust:ty, $variant:expr, $field:ident) => {
        impl<'a> RepeatedElement<'a> for $rust {
            fn field_type() -> FieldType {
                $variant
            }

            unsafe fn from_message_value(
                val: sys::upb_MessageValue,
                _arena: &Arc<Arena>,
                _mini_table: *const sys::upb_MiniTable,
            ) -> Self {
                // SAFETY: caller asserts `val` was read from an array of
                // matching element type, so the named union field is
                // initialised.
                unsafe { val.$field }
            }

            fn to_message_value(self, _arena: &Arena) -> Option<sys::upb_MessageValue> {
                let mut v = unsafe { sys::upb_MessageValue_Zero() };
                v.$field = self;
                Some(v)
            }
        }
    };
}

impl_repeated_primitive!(bool, FieldType::Bool, bool_val);
impl_repeated_primitive!(i32, FieldType::Int32, int32_val);
impl_repeated_primitive!(i64, FieldType::Int64, int64_val);
impl_repeated_primitive!(u32, FieldType::UInt32, uint32_val);
impl_repeated_primitive!(u64, FieldType::UInt64, uint64_val);
impl_repeated_primitive!(f32, FieldType::Float, float_val);
impl_repeated_primitive!(f64, FieldType::Double, double_val);

impl<'a> RepeatedElement<'a> for &'a str {
    fn field_type() -> FieldType {
        FieldType::String
    }

    unsafe fn from_message_value(
        val: sys::upb_MessageValue,
        _arena: &Arc<Arena>,
        _mini_table: *const sys::upb_MiniTable,
    ) -> Self {
        // SAFETY: caller asserts `val` is a `upb_StringView` whose
        // `data` points into a live arena (the parent message's, kept
        // alive by `_arena`'s Arc).
        let sv = unsafe { val.str_val };
        unsafe {
            std::str::from_utf8(string_view_to_slice(sv))
                .expect("upb returned non-UTF-8 in a string array (BadUtf8 should be caught at decode time)")
        }
    }

    fn to_message_value(self, arena: &Arena) -> Option<sys::upb_MessageValue> {
        // upb_Array_Append doesn't copy string data — it stores the
        // (ptr,len) verbatim, expecting the bytes to outlive the array
        // (which means outliving the arena). We copy into the arena
        // ourselves to satisfy that.
        let copied = arena_copy_bytes(arena, self.as_bytes())?;
        let sv = sys::upb_StringView {
            data: copied.as_ptr() as *const c_char,
            size: copied.len(),
        };
        let mut v = unsafe { sys::upb_MessageValue_Zero() };
        v.str_val = sv;
        Some(v)
    }
}

impl<'a> RepeatedElement<'a> for &'a [u8] {
    fn field_type() -> FieldType {
        FieldType::Bytes
    }

    unsafe fn from_message_value(
        val: sys::upb_MessageValue,
        _arena: &Arc<Arena>,
        _mini_table: *const sys::upb_MiniTable,
    ) -> Self {
        // SAFETY: as for the &str impl, but no UTF-8 check.
        let sv = unsafe { val.str_val };
        unsafe { string_view_to_slice(sv) }
    }

    fn to_message_value(self, arena: &Arena) -> Option<sys::upb_MessageValue> {
        let copied = arena_copy_bytes(arena, self)?;
        let sv = sys::upb_StringView {
            data: copied.as_ptr() as *const c_char,
            size: copied.len(),
        };
        let mut v = unsafe { sys::upb_MessageValue_Zero() };
        v.str_val = sv;
        Some(v)
    }
}

impl<'a> RepeatedElement<'a> for crate::Message {
    fn field_type() -> FieldType {
        FieldType::Message
    }

    unsafe fn from_message_value(
        val: sys::upb_MessageValue,
        arena: &Arc<Arena>,
        mini_table: *const sys::upb_MiniTable,
    ) -> Self {
        // SAFETY: caller asserts `val` is a `*const upb_Message` whose
        // storage lives in `arena`. Tag bits on `tagged_msg_val` are
        // not used by upb_Array_Get for non-extension/non-unlinked
        // sub-message arrays; reading `msg_val` is the documented
        // accessor.
        let raw = unsafe { val.msg_val } as *mut sys::upb_Message;
        let raw = NonNull::new(raw).expect("upb_Array_Get returned null sub-message");
        Message::from_parts(Arc::clone(arena), raw, mini_table)
    }

    fn to_message_value(self, arena: &Arena) -> Option<sys::upb_MessageValue> {
        // Fuse the appended message's arena into the array's arena so
        // it stays alive.
        if !arena.fuse(self.arena()) {
            return None;
        }
        let mut v = unsafe { sys::upb_MessageValue_Zero() };
        v.msg_val = self.raw() as *const sys::upb_Message;
        Some(v)
    }
}

/// A view of a `repeated` field. Borrows from the parent [`Message`];
/// the borrow checker therefore stops you from using it after the
/// parent goes out of scope.
///
/// `T` controls how individual elements are surfaced — see the
/// [`RepeatedElement`] trait for the supported element types.
pub struct RepeatedField<'a, T: RepeatedElement<'a>> {
    /// Raw `upb_Array*` — either borrowed (`get_repeated_*`) or
    /// owned-by-the-message (`mut_repeated_*`). Both share the parent's
    /// arena lifetime via the `'a` borrow.
    raw: *mut sys::upb_Array,
    /// Parent message arena, shared via Arc for sub-message elements
    /// that need their own handle.
    arena: Arc<Arena>,
    /// Element mini-table — only meaningful for `T = Message`.
    element_mini_table: *const sys::upb_MiniTable,
    _phantom: PhantomData<&'a mut T>,
}

impl<'a, T: RepeatedElement<'a>> RepeatedField<'a, T> {
    /// Number of elements.
    pub fn len(&self) -> usize {
        if self.raw.is_null() {
            return 0;
        }
        // SAFETY: `raw` non-null implies a live `upb_Array*`.
        unsafe { sys::upb_Array_Size(self.raw) }
    }

    /// Whether the array is empty (or absent).
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Read element `idx`, or `None` if out of range.
    pub fn get(&self, idx: usize) -> Option<T> {
        if idx >= self.len() {
            return None;
        }
        // SAFETY: idx bounds-checked above; `raw` is live.
        let v = unsafe { sys::upb_Array_Get(self.raw, idx) };
        // SAFETY: we constructed this `RepeatedField` against a field
        // whose element type matches `T` (the get_repeated_*/mut_repeated_*
        // accessor type-checked it).
        Some(unsafe { T::from_message_value(v, &self.arena, self.element_mini_table) })
    }

    /// Append a value to the array. Silently drops the value on arena
    /// OOM (the array remains valid; the user can detect by re-reading
    /// `len()`).
    pub fn push(&mut self, value: T) {
        if self.raw.is_null() {
            // `mut_repeated_*` always materialises the array, so this
            // branch is only reachable through `get_repeated_*` which
            // returns `&Self`. Push through `&mut self` requires that
            // case wasn't possible — defensively no-op.
            return;
        }
        let Some(v) = value.to_message_value(&self.arena) else {
            return;
        };
        // SAFETY: `raw` is live; we pass our arena for any allocation
        // the array needs to grow. Returns false on OOM only.
        unsafe {
            sys::upb_Array_Append(self.raw, v, self.arena.as_ptr());
        }
    }

    /// Remove every element.
    pub fn clear(&mut self) {
        if self.raw.is_null() {
            return;
        }
        // SAFETY: `raw` is live; resizing to 0 cannot fail.
        unsafe {
            sys::upb_Array_Resize(self.raw, 0, self.arena.as_ptr());
        }
    }

    /// Iterate over the elements.
    pub fn iter(&self) -> RepeatedFieldIter<'_, 'a, T> {
        RepeatedFieldIter {
            field: self,
            idx: 0,
        }
    }
}

impl<'a, T: RepeatedElement<'a>> std::fmt::Debug for RepeatedField<'a, T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RepeatedField")
            .field("len", &self.len())
            .finish()
    }
}

/// Iterator over a [`RepeatedField`]. Yields owned elements (for
/// scalars/message handles) or borrowed slices tied to the parent
/// message's arena (for string/bytes).
pub struct RepeatedFieldIter<'r, 'a, T: RepeatedElement<'a>> {
    field: &'r RepeatedField<'a, T>,
    idx: usize,
}

impl<'r, 'a, T: RepeatedElement<'a>> Iterator for RepeatedFieldIter<'r, 'a, T> {
    type Item = T;

    fn next(&mut self) -> Option<Self::Item> {
        let v = self.field.get(self.idx)?;
        self.idx += 1;
        Some(v)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let remaining = self.field.len().saturating_sub(self.idx);
        (remaining, Some(remaining))
    }
}

impl Message {
    /// Read-only view of a `repeated T` field. Returns an empty view if
    /// the array hasn't been materialised yet.
    pub fn get_repeated<'a, T: RepeatedElement<'a>>(
        &'a self,
        field: &FieldDef<'_>,
    ) -> crate::Result<RepeatedField<'a, T>> {
        repeated_type_check::<T>(field)?;
        let mt = field_mini_table(field);
        // SAFETY: live message + mini-table-field. Returns null if no
        // array was ever set; that's an `is_empty()` view downstream.
        let raw = unsafe { sys::upb_Message_GetArray(self.raw.as_ptr(), mt) };
        let element_mini_table = element_mini_table_for(field);
        Ok(RepeatedField {
            raw: raw as *mut sys::upb_Array,
            arena: Arc::clone(&self.arena),
            element_mini_table,
            _phantom: PhantomData,
        })
    }

    /// Mutable view of a `repeated T` field. Materialises an empty
    /// array on first call (so subsequent `push` calls succeed).
    pub fn mut_repeated<'a, T: RepeatedElement<'a>>(
        &'a mut self,
        field: &FieldDef<'_>,
    ) -> crate::Result<RepeatedField<'a, T>> {
        repeated_type_check::<T>(field)?;
        let mt = field_mini_table(field);
        // SAFETY: live message + mini-table-field. The arena pointer
        // covers the lazy allocation case.
        let raw = unsafe {
            sys::upb_Message_GetOrCreateMutableArray(self.raw.as_ptr(), mt, self.arena.as_ptr())
        };
        if raw.is_null() {
            return Err(Error::Decode(crate::error::DecodeStatus::OutOfMemory));
        }
        let element_mini_table = element_mini_table_for(field);
        Ok(RepeatedField {
            raw,
            arena: Arc::clone(&self.arena),
            element_mini_table,
            _phantom: PhantomData,
        })
    }
}

// ---------------------------------------------------------------------
// MapField
// ---------------------------------------------------------------------

/// Trait for types usable as map keys.
///
/// upb restricts proto map keys to integral/bool/string types — the
/// trait is implemented only for those.
pub trait MapKey: Sized + sealed::Sealed {
    /// The [`FieldType`] this key kind corresponds to.
    fn field_type() -> FieldType;

    /// Wrap a key as a `upb_MessageValue`. Strings copy into `arena`.
    fn to_message_value(self, arena: &Arena) -> Option<sys::upb_MessageValue>;

    /// Recover a key from a `upb_MessageValue` produced by upb iteration.
    ///
    /// # Safety
    /// `val` must be a key drawn from a map of matching key type.
    unsafe fn from_message_value(val: sys::upb_MessageValue) -> Self;
}

macro_rules! impl_map_key_primitive {
    ($rust:ty, $variant:expr, $field:ident) => {
        impl MapKey for $rust {
            fn field_type() -> FieldType {
                $variant
            }

            fn to_message_value(self, _arena: &Arena) -> Option<sys::upb_MessageValue> {
                let mut v = unsafe { sys::upb_MessageValue_Zero() };
                v.$field = self;
                Some(v)
            }

            unsafe fn from_message_value(val: sys::upb_MessageValue) -> Self {
                // SAFETY: caller-supplied matching key type.
                unsafe { val.$field }
            }
        }
    };
}

impl_map_key_primitive!(bool, FieldType::Bool, bool_val);
impl_map_key_primitive!(i32, FieldType::Int32, int32_val);
impl_map_key_primitive!(i64, FieldType::Int64, int64_val);
impl_map_key_primitive!(u32, FieldType::UInt32, uint32_val);
impl_map_key_primitive!(u64, FieldType::UInt64, uint64_val);

// For string keys we accept `&str`; the borrow lifetime is for the
// duration of the call (upb copies into the arena). Lifetime is elided
// because the trait body doesn't reference it directly — the `Self`
// type carries it implicitly.
impl MapKey for &str {
    fn field_type() -> FieldType {
        FieldType::String
    }

    fn to_message_value(self, arena: &Arena) -> Option<sys::upb_MessageValue> {
        let copied = arena_copy_bytes(arena, self.as_bytes())?;
        let sv = sys::upb_StringView {
            data: copied.as_ptr() as *const c_char,
            size: copied.len(),
        };
        let mut v = unsafe { sys::upb_MessageValue_Zero() };
        v.str_val = sv;
        Some(v)
    }

    unsafe fn from_message_value(val: sys::upb_MessageValue) -> Self {
        // SAFETY: caller asserts matching key type — string.
        let sv = unsafe { val.str_val };
        unsafe {
            std::str::from_utf8(string_view_to_slice(sv))
                .expect("upb map yielded non-UTF-8 string key (corruption)")
        }
    }
}

/// Trait for types usable as map values.
///
/// Mirrors [`RepeatedElement`]: scalars, `&str`, `&[u8]`, and
/// [`Message`]. The two traits are kept separate so we can later add
/// value-only types (e.g. enums as their own newtype) without polluting
/// the repeated-element list.
pub trait MapValue<'a>: Sized + sealed::Sealed {
    /// The [`FieldType`] this value kind corresponds to.
    fn field_type() -> FieldType;

    /// Recover a value from a `upb_MessageValue` produced by upb
    /// iteration or lookup.
    ///
    /// # Safety
    /// `val` must be a value drawn from a map of matching value type.
    unsafe fn from_message_value(
        val: sys::upb_MessageValue,
        arena: &Arc<Arena>,
        mini_table: *const sys::upb_MiniTable,
    ) -> Self;

    /// Wrap a value as a `upb_MessageValue`. Strings copy into `arena`;
    /// messages fuse arenas.
    fn to_message_value(self, arena: &Arena) -> Option<sys::upb_MessageValue>;
}

// Blanket impl: a MapValue for everything we already have a
// RepeatedElement impl for. Saves repeating each macro per type.
impl<'a, T: RepeatedElement<'a>> MapValue<'a> for T {
    fn field_type() -> FieldType {
        <T as RepeatedElement<'a>>::field_type()
    }

    unsafe fn from_message_value(
        val: sys::upb_MessageValue,
        arena: &Arc<Arena>,
        mini_table: *const sys::upb_MiniTable,
    ) -> Self {
        // SAFETY: forwarded — caller's responsibility.
        unsafe { T::from_message_value(val, arena, mini_table) }
    }

    fn to_message_value(self, arena: &Arena) -> Option<sys::upb_MessageValue> {
        <T as RepeatedElement<'a>>::to_message_value(self, arena)
    }
}

/// A view of a `map<K, V>` field. Borrows from the parent [`Message`];
/// the borrow checker stops use after the parent drops.
pub struct MapField<'a, K: MapKey, V: MapValue<'a>> {
    raw: *mut sys::upb_Map,
    arena: Arc<Arena>,
    /// Value mini-table — meaningful only for `V = Message`.
    value_mini_table: *const sys::upb_MiniTable,
    _phantom: PhantomData<&'a mut (K, V)>,
}

impl<'a, K: MapKey, V: MapValue<'a>> MapField<'a, K, V> {
    /// Number of entries.
    pub fn len(&self) -> usize {
        if self.raw.is_null() {
            return 0;
        }
        // SAFETY: `raw` non-null implies a live `upb_Map*`.
        unsafe { sys::upb_Map_Size(self.raw) }
    }

    /// Whether the map is empty (or absent).
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Look up a value by key. Returns `None` if not present.
    ///
    /// **String/bytes value note**: the returned slice borrows from the
    /// map's arena via the `'a` lifetime. The borrow checker ensures
    /// you can't outlive the parent message.
    pub fn get(&self, key: K) -> Option<V> {
        if self.raw.is_null() {
            return None;
        }
        let key_mv = key.to_message_value(&self.arena)?;
        let mut out = unsafe { sys::upb_MessageValue_Zero() };
        // SAFETY: live map; key/out are stack-locals.
        let present = unsafe { sys::upb_Map_Get(self.raw, key_mv, &mut out) };
        if !present {
            return None;
        }
        // SAFETY: V was matched at construction time to the map's value
        // CType; `out` is a value of that CType.
        Some(unsafe { V::from_message_value(out, &self.arena, self.value_mini_table) })
    }

    /// Insert or overwrite. Returns `true` on success, `false` on arena
    /// OOM (rare).
    pub fn insert(&mut self, key: K, value: V) -> bool {
        if self.raw.is_null() {
            return false;
        }
        let Some(key_mv) = key.to_message_value(&self.arena) else {
            return false;
        };
        let Some(val_mv) = value.to_message_value(&self.arena) else {
            return false;
        };
        // SAFETY: live map + valid arena.
        let status = unsafe { sys::upb_Map_Insert(self.raw, key_mv, val_mv, self.arena.as_ptr()) };
        status != sys::upb_MapInsertStatus::kUpb_MapInsertStatus_OutOfMemory
    }

    /// Delete a key. Returns `true` if the key was present.
    pub fn remove(&mut self, key: K) -> bool {
        if self.raw.is_null() {
            return false;
        }
        let Some(key_mv) = key.to_message_value(&self.arena) else {
            return false;
        };
        // SAFETY: live map.
        unsafe { sys::upb_Map_Delete(self.raw, key_mv, std::ptr::null_mut()) }
    }

    /// Iterate over `(key, value)` pairs in upb's internal order
    /// (insertion-time hash-table order; do **not** assume stability
    /// across upb versions).
    pub fn iter(&self) -> MapFieldIter<'_, 'a, K, V> {
        MapFieldIter {
            field: self,
            iter: USIZE_MAP_BEGIN,
            done: self.raw.is_null(),
        }
    }
}

impl<'a, K: MapKey, V: MapValue<'a>> std::fmt::Debug for MapField<'a, K, V> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MapField")
            .field("len", &self.len())
            .finish()
    }
}

// upb defines `kUpb_Map_Begin` as `((size_t) - 1)` in C; mirror it here
// (bindgen exports it as a macro that doesn't make it into the FFI surface).
const USIZE_MAP_BEGIN: usize = usize::MAX;

/// Iterator over a [`MapField`].
pub struct MapFieldIter<'m, 'a, K: MapKey, V: MapValue<'a>> {
    field: &'m MapField<'a, K, V>,
    iter: usize,
    done: bool,
}

impl<'m, 'a, K: MapKey, V: MapValue<'a>> Iterator for MapFieldIter<'m, 'a, K, V> {
    type Item = (K, V);

    fn next(&mut self) -> Option<Self::Item> {
        if self.done {
            return None;
        }
        let mut key = unsafe { sys::upb_MessageValue_Zero() };
        let mut val = unsafe { sys::upb_MessageValue_Zero() };
        // SAFETY: `field.raw` is non-null (we set `done=true` otherwise),
        // and `iter` is either the sentinel or a previous valid iter
        // returned by upb.
        let ok = unsafe { sys::upb_Map_Next(self.field.raw, &mut key, &mut val, &mut self.iter) };
        if !ok {
            self.done = true;
            return None;
        }
        // SAFETY: K/V were matched to the map's key/value CTypes at
        // construction; `key`/`val` carry the matching union fields.
        let k = unsafe { K::from_message_value(key) };
        let v =
            unsafe { V::from_message_value(val, &self.field.arena, self.field.value_mini_table) };
        Some((k, v))
    }
}

impl Message {
    /// Read-only view of a `map<K, V>` field. Returns an empty view if
    /// the map hasn't been materialised yet.
    pub fn get_map<'a, K: MapKey, V: MapValue<'a>>(
        &'a self,
        field: &FieldDef<'_>,
    ) -> crate::Result<MapField<'a, K, V>> {
        map_type_check::<K, V>(field)?;
        let mt = field_mini_table(field);
        // SAFETY: live message + mini-table-field. Returns null if no
        // map was ever materialised — caller sees an empty view.
        let raw = unsafe { sys::upb_Message_GetMap(self.raw.as_ptr(), mt) };
        let value_mini_table = map_value_mini_table(field);
        Ok(MapField {
            raw: raw as *mut sys::upb_Map,
            arena: Arc::clone(&self.arena),
            value_mini_table,
            _phantom: PhantomData,
        })
    }

    /// Mutable view of a `map<K, V>` field. Materialises an empty map
    /// on first call.
    pub fn mut_map<'a, K: MapKey, V: MapValue<'a>>(
        &'a mut self,
        field: &FieldDef<'_>,
    ) -> crate::Result<MapField<'a, K, V>> {
        map_type_check::<K, V>(field)?;
        let mt = field_mini_table(field);
        // The map entry MessageDef carries the mini-table upb wants for
        // `GetOrCreateMutableMap` (it's the synthetic key/value carrier
        // message produced for every `map<K,V>` field).
        let entry_def = field.message_subtype().ok_or(Error::InvalidDescriptor)?;
        let entry_mt = entry_def.mini_table();
        // SAFETY: live message + mini-table + arena.
        let raw = unsafe {
            sys::upb_Message_GetOrCreateMutableMap(
                self.raw.as_ptr(),
                entry_mt,
                mt,
                self.arena.as_ptr(),
            )
        };
        if raw.is_null() {
            return Err(Error::Decode(crate::error::DecodeStatus::OutOfMemory));
        }
        let value_mini_table = map_value_mini_table(field);
        Ok(MapField {
            raw,
            arena: Arc::clone(&self.arena),
            value_mini_table,
            _phantom: PhantomData,
        })
    }
}

// ---------------------------------------------------------------------
// Internal helpers
// ---------------------------------------------------------------------

/// Translate `(field, expected_type)` into a runtime check, returning
/// [`Error::FieldTypeMismatch`] on a mismatch. We special-case `Enum`
/// vs `Int32` — upb stores enums as int32 but the descriptor reports
/// `Enum`, so a caller using `get_i32` on an enum field will (silently,
/// today) round-trip the wire value. That's fine, but to keep the API
/// strict we surface the mismatch when the caller asks for `Int32` on
/// an `Enum` field — they should use `get_enum` instead.
fn type_check(field: &FieldDef<'_>, want: FieldType) -> crate::Result<()> {
    let got = field.field_type();
    if got == want {
        Ok(())
    } else {
        Err(Error::FieldTypeMismatch {
            name: field.name().to_string(),
            want,
            got,
        })
    }
}

/// Reject calling a scalar accessor on a repeated/map field — these
/// require the dedicated `get_repeated_*` / `get_map_*` helpers.
fn scalar_repeated_guard(field: &FieldDef<'_>) -> crate::Result<()> {
    if field.is_repeated() || field.is_map() {
        return Err(Error::FieldTypeMismatch {
            name: field.name().to_string(),
            want: field.field_type(),
            // We don't have a dedicated "Repeated"/"Map" variant; reuse
            // Message as a sentinel for "non-scalar shape". The error
            // message string still names the field, so callers can tell.
            got: FieldType::Message,
        });
    }
    Ok(())
}

/// Type-check a repeated field against the element type `T`.
fn repeated_type_check<'a, T: RepeatedElement<'a>>(field: &FieldDef<'_>) -> crate::Result<()> {
    if !field.is_repeated() || field.is_map() {
        return Err(Error::FieldTypeMismatch {
            name: field.name().to_string(),
            want: T::field_type(),
            got: field.field_type(),
        });
    }
    let want = T::field_type();
    let got = field.field_type();
    if want != got {
        return Err(Error::FieldTypeMismatch {
            name: field.name().to_string(),
            want,
            got,
        });
    }
    Ok(())
}

/// Type-check a map field against the (key, value) types `(K, V)`.
fn map_type_check<'a, K: MapKey, V: MapValue<'a>>(field: &FieldDef<'_>) -> crate::Result<()> {
    if !field.is_map() {
        return Err(Error::FieldTypeMismatch {
            name: field.name().to_string(),
            want: FieldType::Message, // sentinel for "should be map"
            got: field.field_type(),
        });
    }
    // The map field's MessageSubDef is the synthetic entry message
    // with fields `key` (1) and `value` (2).
    let entry = field.message_subtype().ok_or(Error::InvalidDescriptor)?;
    // SAFETY: live MessageDef.
    let key_ptr = unsafe { sys::upb_MessageDef_FindFieldByNumber(entry.raw(), 1) };
    let val_ptr = unsafe { sys::upb_MessageDef_FindFieldByNumber(entry.raw(), 2) };
    if key_ptr.is_null() || val_ptr.is_null() {
        return Err(Error::InvalidDescriptor);
    }
    // SAFETY: both pointers non-null per the check above.
    let key_ct = unsafe { sys::upb_FieldDef_CType(key_ptr) };
    let val_ct = unsafe { sys::upb_FieldDef_CType(val_ptr) };
    let key_ft = FieldType::from_ctype(key_ct);
    let val_ft = FieldType::from_ctype(val_ct);

    if key_ft != K::field_type() {
        return Err(Error::FieldTypeMismatch {
            name: format!("{} (key)", field.name()),
            want: K::field_type(),
            got: key_ft,
        });
    }
    if val_ft != V::field_type() {
        return Err(Error::FieldTypeMismatch {
            name: format!("{} (value)", field.name()),
            want: V::field_type(),
            got: val_ft,
        });
    }
    Ok(())
}

/// Return the mini-table-field pointer for `field`. Thin wrapper to keep
/// the unsafe `upb_FieldDef_MiniTable` call out of every accessor.
fn field_mini_table(field: &FieldDef<'_>) -> *const sys::upb_MiniTableField {
    // SAFETY: live FieldDef. Returns the field's mini-table descriptor
    // (a slice of the parent MessageDef's mini-table).
    unsafe { sys::upb_FieldDef_MiniTable(field.raw()) }
}

/// Mini-table of the element type for a `repeated Message` field, or
/// null for primitive-element arrays (which don't need one).
fn element_mini_table_for(field: &FieldDef<'_>) -> *const sys::upb_MiniTable {
    if let Some(sub) = field.message_subtype() {
        sub.mini_table()
    } else {
        std::ptr::null()
    }
}

/// Mini-table of the value type for a `map<K, V>` whose value is a
/// message. For primitive-valued maps returns null.
fn map_value_mini_table(field: &FieldDef<'_>) -> *const sys::upb_MiniTable {
    let Some(entry) = field.message_subtype() else {
        return std::ptr::null();
    };
    // Look up the value field (number 2) and ask for its message subtype.
    // SAFETY: live MessageDef.
    let val_ptr = unsafe { sys::upb_MessageDef_FindFieldByNumber(entry.raw(), 2) };
    if val_ptr.is_null() {
        return std::ptr::null();
    }
    // SAFETY: non-null per the check above.
    let sub_msg = unsafe { sys::upb_FieldDef_MessageSubDef(val_ptr) };
    if sub_msg.is_null() {
        return std::ptr::null();
    }
    // SAFETY: non-null MessageDef pointer.
    unsafe { sys::upb_MessageDef_MiniTable(sub_msg) }
}

/// Build a Rust slice from a `upb_StringView`. Returns `&[]` for a
/// view with null `data` or zero `size`.
///
/// # Safety
/// - `sv.data` must either be null (size will be treated as 0) or point
///   to `sv.size` valid bytes that remain live for `'a`.
unsafe fn string_view_to_slice<'a>(sv: sys::upb_StringView) -> &'a [u8] {
    if sv.data.is_null() || sv.size == 0 {
        return &[];
    }
    // SAFETY: caller asserts data/size validity.
    // Cast to *const u8 because c_char is i8 on x86 and u8 on aarch64.
    unsafe { std::slice::from_raw_parts(sv.data as *const u8, sv.size) }
}

/// Copy `bytes` into `arena`, returning a slice into the arena's
/// memory. Returns `None` on arena OOM.
///
/// upb's string/bytes setters copy on their own, but the repeated/map
/// element paths use `upb_Array_Append` / `upb_Map_Insert` which take a
/// `upb_StringView` verbatim. To make those calls safe we copy into the
/// arena ourselves first.
fn arena_copy_bytes<'a>(arena: &'a Arena, bytes: &[u8]) -> Option<&'a [u8]> {
    if bytes.is_empty() {
        return Some(&[]);
    }
    // SAFETY: `upb_Arena_Malloc` returns either null (OOM) or a pointer
    // to `bytes.len()` bytes of fresh storage in the arena.
    let ptr = unsafe { sys::upb_Arena_Malloc(arena.as_ptr(), bytes.len()) };
    if ptr.is_null() {
        return None;
    }
    // SAFETY: `ptr` is a fresh, non-aliased allocation of `bytes.len()`
    // bytes; `bytes` is a live slice.
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr as *mut u8, bytes.len());
        Some(std::slice::from_raw_parts(ptr as *const u8, bytes.len()))
    }
}

// ---------------------------------------------------------------------
// Unit tests
// ---------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::def_pool::DefPool;

    // Embed the same FileDescriptorSet bytes the integration tests use.
    // Path is relative to this source file: src/message.rs ->
    // ../tests/fixtures/...
    const SIMPLE_FDS: &[u8] = include_bytes!("../tests/fixtures/simple.fds");
    const REPEATED_AND_MAP_FDS: &[u8] = include_bytes!("../tests/fixtures/repeated_and_map.fds");
    const LEGACY_PROTO2_FDS: &[u8] = include_bytes!("../tests/fixtures/legacy_proto2.fds");

    fn simple_pool() -> DefPool {
        let pool = DefPool::new();
        pool.add_serialized_set(SIMPLE_FDS)
            .expect("load simple.fds");
        pool
    }

    fn repeated_pool() -> DefPool {
        let pool = DefPool::new();
        pool.add_serialized_set(REPEATED_AND_MAP_FDS)
            .expect("load repeated_and_map.fds");
        pool
    }

    fn legacy_pool() -> DefPool {
        let pool = DefPool::new();
        pool.add_serialized_set(LEGACY_PROTO2_FDS)
            .expect("load legacy_proto2.fds");
        pool
    }

    #[test]
    fn construct_empty_message() {
        let pool = simple_pool();
        let md = pool
            .find_message("upb_test.simple.Scalars")
            .expect("Scalars def in pool");
        let arena = Arc::new(Arena::new());
        let msg = Message::new(&arena, &md);
        // Unset proto3 scalars read back as zero defaults.
        let i32_field = md.field_by_name("i32").unwrap();
        assert_eq!(msg.get_i32(&i32_field).unwrap(), 0);
    }

    #[test]
    fn scalar_roundtrip_each_type() {
        let pool = simple_pool();
        let md = pool.find_message("upb_test.simple.Scalars").unwrap();
        let arena = Arc::new(Arena::new());
        let mut msg = Message::new(&arena, &md);

        let f_i32 = md.field_by_name("i32").unwrap();
        let f_i64 = md.field_by_name("i64").unwrap();
        let f_u32 = md.field_by_name("u32").unwrap();
        let f_u64 = md.field_by_name("u64").unwrap();
        let f_f32 = md.field_by_name("f32").unwrap();
        let f_f64 = md.field_by_name("f64").unwrap();
        let f_b = md.field_by_name("b").unwrap();

        msg.set_i32(&f_i32, -123).unwrap();
        msg.set_i64(&f_i64, -1_234_567_890_123).unwrap();
        msg.set_u32(&f_u32, 42).unwrap();
        msg.set_u64(&f_u64, 9_999_999_999).unwrap();
        msg.set_f32(&f_f32, 1.5).unwrap();
        msg.set_f64(&f_f64, std::f64::consts::PI).unwrap();
        msg.set_bool(&f_b, true).unwrap();

        assert_eq!(msg.get_i32(&f_i32).unwrap(), -123);
        assert_eq!(msg.get_i64(&f_i64).unwrap(), -1_234_567_890_123);
        assert_eq!(msg.get_u32(&f_u32).unwrap(), 42);
        assert_eq!(msg.get_u64(&f_u64).unwrap(), 9_999_999_999);
        assert!((msg.get_f32(&f_f32).unwrap() - 1.5).abs() < f32::EPSILON);
        assert!((msg.get_f64(&f_f64).unwrap() - std::f64::consts::PI).abs() < f64::EPSILON);
        assert!(msg.get_bool(&f_b).unwrap());
    }

    #[test]
    fn string_and_bytes_roundtrip() {
        let pool = simple_pool();
        let md = pool.find_message("upb_test.simple.Scalars").unwrap();
        let arena = Arc::new(Arena::new());
        let mut msg = Message::new(&arena, &md);

        let f_s = md.field_by_name("s").unwrap();
        let f_by = md.field_by_name("by").unwrap();

        msg.set_string(&f_s, "hello upb").unwrap();
        msg.set_bytes(&f_by, &[0xDE, 0xAD, 0xBE, 0xEF]).unwrap();

        assert_eq!(msg.get_string(&f_s).unwrap(), "hello upb");
        assert_eq!(msg.get_bytes(&f_by).unwrap(), &[0xDE, 0xAD, 0xBE, 0xEF]);
    }

    #[test]
    fn type_mismatch_returns_err() {
        let pool = simple_pool();
        let md = pool.find_message("upb_test.simple.Scalars").unwrap();
        let arena = Arc::new(Arena::new());
        let msg = Message::new(&arena, &md);
        let f_s = md.field_by_name("s").unwrap();
        let err = msg.get_i32(&f_s).unwrap_err();
        match err {
            Error::FieldTypeMismatch { name, want, got } => {
                assert_eq!(name, "s");
                assert_eq!(want, FieldType::Int32);
                assert_eq!(got, FieldType::String);
            }
            other => panic!("unexpected error: {other:?}"),
        }
    }

    #[test]
    fn has_and_clear_proto2_field() {
        let pool = legacy_pool();
        let md = pool
            .find_message("upb_test.legacy_proto2.LegacyMsg")
            .unwrap();
        let arena = Arc::new(Arena::new());
        let mut msg = Message::new(&arena, &md);
        let req = md.field_by_name("req").unwrap();
        assert!(!msg.has_field(&req), "proto2 required must start unset");
        msg.set_i32(&req, 7).unwrap();
        assert!(msg.has_field(&req));
        msg.clear_field(&req);
        assert!(!msg.has_field(&req));
    }

    #[test]
    fn sub_message_mut_and_get() {
        let pool = simple_pool();
        let outer_def = pool.find_message("upb_test.simple.Nested").unwrap();
        let arena = Arc::new(Arena::new());
        let mut outer = Message::new(&arena, &outer_def);
        let inner_field = outer_def.field_by_name("inner").unwrap();

        assert!(outer.get_message(&inner_field).unwrap().is_none());

        // Populate the sub-message via `mut_message`.
        {
            let mut inner = outer.mut_message(&inner_field).unwrap();
            let inner_def = inner_field.message_subtype().unwrap();
            let f_i32 = inner_def.field_by_name("i32").unwrap();
            inner.set_i32(&f_i32, 99).unwrap();
        }

        // Read back through `get_message`.
        let inner = outer
            .get_message(&inner_field)
            .unwrap()
            .expect("inner should now be present");
        let inner_def = inner_field.message_subtype().unwrap();
        let f_i32 = inner_def.field_by_name("i32").unwrap();
        assert_eq!(inner.get_i32(&f_i32).unwrap(), 99);
    }

    #[test]
    fn sub_message_set_fuses_arenas() {
        let pool = simple_pool();
        let outer_def = pool.find_message("upb_test.simple.Nested").unwrap();
        let inner_def = pool.find_message("upb_test.simple.Scalars").unwrap();
        let inner_field = outer_def.field_by_name("inner").unwrap();

        let outer_arena = Arc::new(Arena::new());
        let mut outer = Message::new(&outer_arena, &outer_def);

        // Build the sub-message in its own arena, then move it in.
        let inner_arena = Arc::new(Arena::new());
        let mut inner = Message::new(&inner_arena, &inner_def);
        let f_i32 = inner_def.field_by_name("i32").unwrap();
        inner.set_i32(&f_i32, 12345).unwrap();
        outer.set_message(&inner_field, inner).unwrap();

        // Drop the inner Arc and the inner_arena Arc to prove the
        // underlying arena memory survives via the fuse.
        drop(inner_arena);
        let view = outer
            .get_message(&inner_field)
            .unwrap()
            .expect("inner present after set");
        assert_eq!(view.get_i32(&f_i32).unwrap(), 12345);
    }

    #[test]
    fn repeated_push_get_iter_clear() {
        let pool = repeated_pool();
        let md = pool
            .find_message("upb_test.repeated_and_map.HasRepeated")
            .unwrap();
        let arena = Arc::new(Arena::new());
        let mut msg = Message::new(&arena, &md);
        let ints_field = md.field_by_name("ints").unwrap();

        {
            let mut ints = msg.mut_repeated::<i32>(&ints_field).unwrap();
            assert!(ints.is_empty());
            ints.push(10);
            ints.push(20);
            ints.push(30);
            assert_eq!(ints.len(), 3);
        }

        let ints = msg.get_repeated::<i32>(&ints_field).unwrap();
        assert_eq!(ints.len(), 3);
        let collected: Vec<i32> = ints.iter().collect();
        assert_eq!(collected, vec![10, 20, 30]);

        {
            let mut ints = msg.mut_repeated::<i32>(&ints_field).unwrap();
            ints.clear();
            assert!(ints.is_empty());
        }
    }

    #[test]
    fn repeated_strings_roundtrip() {
        let pool = repeated_pool();
        let md = pool
            .find_message("upb_test.repeated_and_map.HasRepeated")
            .unwrap();
        let arena = Arc::new(Arena::new());
        let mut msg = Message::new(&arena, &md);
        let strs = md.field_by_name("strings").unwrap();

        {
            let mut s = msg.mut_repeated::<&str>(&strs).unwrap();
            s.push("alpha");
            s.push("beta");
        }
        let s = msg.get_repeated::<&str>(&strs).unwrap();
        let v: Vec<&str> = s.iter().collect();
        assert_eq!(v, vec!["alpha", "beta"]);
    }

    #[test]
    fn map_insert_get_iter_remove() {
        let pool = repeated_pool();
        let md = pool
            .find_message("upb_test.repeated_and_map.HasRepeated")
            .unwrap();
        let arena = Arc::new(Arena::new());
        let mut msg = Message::new(&arena, &md);
        let by_name = md.field_by_name("by_name").unwrap();

        {
            let mut m = msg.mut_map::<&str, i32>(&by_name).unwrap();
            assert!(m.is_empty());
            assert!(m.insert("one", 1));
            assert!(m.insert("two", 2));
            assert!(m.insert("three", 3));
            assert_eq!(m.len(), 3);
        }

        let m = msg.get_map::<&str, i32>(&by_name).unwrap();
        assert_eq!(m.get("one"), Some(1));
        assert_eq!(m.get("two"), Some(2));
        assert_eq!(m.get("three"), Some(3));
        assert_eq!(m.get("nope"), None);

        // Iteration: collect into a sorted Vec since upb map order is
        // implementation-defined.
        let mut pairs: Vec<(&str, i32)> = m.iter().collect();
        pairs.sort_by_key(|&(k, _)| k);
        assert_eq!(pairs, vec![("one", 1), ("three", 3), ("two", 2)]);

        // Remove.
        {
            let mut mm = msg.mut_map::<&str, i32>(&by_name).unwrap();
            assert!(mm.remove("two"));
            assert!(!mm.remove("two"));
            assert_eq!(mm.len(), 2);
        }
    }

    #[test]
    fn reflection_get_set_roundtrip() {
        let pool = simple_pool();
        let md = pool.find_message("upb_test.simple.Scalars").unwrap();
        let arena = Arc::new(Arena::new());
        let mut msg = Message::new(&arena, &md);
        let f_i32 = md.field_by_name("i32").unwrap();
        let f_s = md.field_by_name("s").unwrap();

        msg.set_field(&f_i32, Value::Int32(7)).unwrap();
        msg.set_field(&f_s, Value::String("ref")).unwrap();

        match msg.get_field(&f_i32).unwrap() {
            Value::Int32(v) => assert_eq!(v, 7),
            other => panic!("unexpected variant: {:?}", other.field_type()),
        }
        match msg.get_field(&f_s).unwrap() {
            Value::String(s) => assert_eq!(s, "ref"),
            other => panic!("unexpected variant: {:?}", other.field_type()),
        }
    }

    #[test]
    fn reflection_set_type_mismatch() {
        let pool = simple_pool();
        let md = pool.find_message("upb_test.simple.Scalars").unwrap();
        let arena = Arc::new(Arena::new());
        let mut msg = Message::new(&arena, &md);
        let f_i32 = md.field_by_name("i32").unwrap();
        let err = msg.set_field(&f_i32, Value::String("x")).unwrap_err();
        assert!(matches!(err, Error::FieldTypeMismatch { .. }));
    }

    #[test]
    fn repeated_wrong_element_type_returns_err() {
        let pool = repeated_pool();
        let md = pool
            .find_message("upb_test.repeated_and_map.HasRepeated")
            .unwrap();
        let arena = Arc::new(Arena::new());
        let msg = Message::new(&arena, &md);
        let strings = md.field_by_name("strings").unwrap();
        let err = msg.get_repeated::<i32>(&strings).unwrap_err();
        assert!(matches!(err, Error::FieldTypeMismatch { .. }));
    }

    #[test]
    fn map_wrong_value_type_returns_err() {
        let pool = repeated_pool();
        let md = pool
            .find_message("upb_test.repeated_and_map.HasRepeated")
            .unwrap();
        let arena = Arc::new(Arena::new());
        let msg = Message::new(&arena, &md);
        let by_name = md.field_by_name("by_name").unwrap();
        let err = msg.get_map::<&str, &str>(&by_name).unwrap_err();
        assert!(matches!(err, Error::FieldTypeMismatch { .. }));
    }

    #[test]
    fn sub_message_view_outlives_parent_via_arc() {
        // Verify the Arc-shared arena keeps a sub-message view alive
        // after the parent message is dropped.
        let pool = simple_pool();
        let outer_def = pool.find_message("upb_test.simple.Nested").unwrap();
        let inner_def = outer_def
            .field_by_name("inner")
            .unwrap()
            .message_subtype()
            .unwrap();
        let f_i32 = inner_def.field_by_name("i32").unwrap();

        let arena = Arc::new(Arena::new());
        let mut outer = Message::new(&arena, &outer_def);
        {
            let mut inner = outer
                .mut_message(&outer_def.field_by_name("inner").unwrap())
                .unwrap();
            inner.set_i32(&f_i32, 4242).unwrap();
        }
        let inner_view = outer
            .get_message(&outer_def.field_by_name("inner").unwrap())
            .unwrap()
            .unwrap();
        drop(outer);
        assert_eq!(inner_view.get_i32(&f_i32).unwrap(), 4242);
    }
}
