//! Safe wrappers around upb's reflection types:
//!
//! - [`DefPool`] owns the descriptor graph (one `upb_DefPool*`).
//! - [`FileDef`] / [`MessageDef`] / [`FieldDef`] / [`EnumDef`] are
//!   lightweight `Copy` views into pool-owned memory, lifetime-tracked
//!   with `PhantomData<&'pool DefPool>` so the compiler stops you from
//!   using them after the pool drops.
//!
//! ## Thread safety
//!
//! upb's `upb_DefPool` is **not** thread-safe for concurrent mutation:
//! adding files mutates internal hash tables. The reflection accessors
//! are read-only and safe to call concurrently *once* the pool is fully
//! built — but we conservatively withhold `Sync`/`Send` here. Users who
//! need to share a pool across threads should wrap it in `Arc<Mutex<>>`
//! at the application layer. We will revisit once we have a concrete
//! use case and have audited the upstream guarantees.
//!
//! ## `add_serialized_file`
//!
//! upb's public `upb_DefPool_AddFile` takes a parsed
//! `google.protobuf.FileDescriptorProto*`. To accept raw bytes from the
//! caller we have to decode them first using upb's own wire decoder
//! plus the upstream-supplied mini-table for FileDescriptorProto.
//!
//! That mini-table symbol
//! (`google__protobuf__FileDescriptorProto_msg_init`) is emitted by the
//! vendored `descriptor.upb_minitable.c` and **is** in the linked
//! archive, but bindgen's `upb_.*` allowlist filters it out. Rather
//! than fork the build, we declare it ourselves below via a private
//! `unsafe extern "C"` block. The symbol's ABI is stable across upb
//! releases — it's the C linkage name of a `const upb_MiniTable` —
//! so the manual extern is sound for the supported upb version.

use std::ffi::CString;
use std::marker::PhantomData;
use std::os::raw::c_char;
use std::ptr::NonNull;

use crate::error::Error;
use crate::sys;
use crate::value::FieldType;

// Manually declared FileDescriptorProto mini-table. See module docs
// for why this isn't going through bindgen.
//
// SAFETY (declaration): the symbol exists in the linked `libupb`
// archive (emitted by `vendor/upb/reflection/cmake/google/protobuf/
// descriptor.upb_minitable.c`). It's a `const upb_MiniTable`, never
// mutated at runtime, so a shared reference / read-only pointer is
// fine.
unsafe extern "C" {
    static google__protobuf__FileDescriptorProto_msg_init: sys::upb_MiniTable;
}

// ---------------------------------------------------------------------
// DefPool
// ---------------------------------------------------------------------

/// Owns a `upb_DefPool*`. Build it, then call
/// [`add_serialized_file`](Self::add_serialized_file) to register
/// schema(s); afterwards [`find_message`](Self::find_message) /
/// [`find_enum`](Self::find_enum) hand out borrowed descriptors whose
/// lifetimes are tied to this pool.
pub struct DefPool {
    raw: NonNull<sys::upb_DefPool>,
}

impl DefPool {
    /// Allocate an empty pool.
    ///
    /// # Panics
    /// Panics on system OOM.
    pub fn new() -> Self {
        // SAFETY: FFI call with no preconditions; returns null on OOM.
        let raw = unsafe { sys::upb_DefPool_New() };
        let raw = NonNull::new(raw).expect("upb_DefPool_New returned null (OOM)");
        Self { raw }
    }

    /// Decode `bytes` as a serialized `google.protobuf.FileDescriptorProto`
    /// and add it to the pool.
    ///
    /// Returns a borrowed [`FileDef`] for the freshly added file. Errors
    /// surface as either [`Error::Decode`] (the bytes weren't a valid
    /// FileDescriptorProto) or [`Error::PoolAdd`] (upb rejected the
    /// descriptor — e.g. unresolved dependency, duplicate file, type
    /// conflict).
    pub fn add_serialized_file(&self, bytes: &[u8]) -> crate::Result<FileDef<'_>> {
        // upb wants a parsed FileDescriptorProto, not raw bytes. We
        // allocate a scratch arena to hold the decoded message; the
        // descriptor itself (the upb_FileDef) is copied into the pool's
        // own arena by AddFile, so dropping our scratch is safe.
        let scratch = crate::arena::Arena::new();

        // SAFETY: `upb_Message_New` returns a fresh message of the
        // given mini-table type, allocated in `scratch`. Null only on
        // OOM — and we treat it as decode-OOM for the public error.
        let raw_msg = unsafe {
            sys::upb_Message_New(
                &google__protobuf__FileDescriptorProto_msg_init,
                scratch.as_ptr(),
            )
        };
        if raw_msg.is_null() {
            return Err(Error::Decode(crate::error::DecodeStatus::OutOfMemory));
        }

        // SAFETY: `bytes` is a live slice; `raw_msg` is a fresh message
        // allocated in `scratch`; the mini-table is a `'static` global.
        // We never alias `raw_msg` elsewhere during the call.
        let status = unsafe {
            sys::upb_Decode(
                bytes.as_ptr() as *const c_char,
                bytes.len(),
                raw_msg,
                &google__protobuf__FileDescriptorProto_msg_init,
                std::ptr::null(),
                0,
                scratch.as_ptr(),
            )
        };
        if status != sys::upb_DecodeStatus::kUpb_DecodeStatus_Ok {
            return Err(Error::Decode(status.into()));
        }

        // Hand the decoded FileDescriptorProto to upb. The upstream
        // signature wants `*const google_protobuf_FileDescriptorProto`,
        // which is a thin wrapper around `upb_Message`; we cast through
        // the raw pointer.
        let file_proto = raw_msg as *const sys::google_protobuf_FileDescriptorProto;

        let mut upb_status = sys::upb_Status {
            ok: true,
            // upb internally clears this on first write; we still need
            // to zero it for safe reads on the failure path.
            msg: [0; 511],
        };

        // SAFETY: `self.raw` is a live DefPool; `file_proto` points into
        // the live `scratch` arena; `upb_status` is a local buffer that
        // outlives the call. AddFile only borrows file_proto for the
        // duration of the call (copies what it needs into the pool's
        // own arena).
        let file_ptr =
            unsafe { sys::upb_DefPool_AddFile(self.raw.as_ptr(), file_proto, &mut upb_status) };

        if let Some(file_ptr) = NonNull::new(file_ptr as *mut sys::upb_FileDef) {
            Ok(FileDef {
                raw: file_ptr,
                _pool: PhantomData,
            })
        } else {
            // Pull the diagnostic out of `upb_Status` before returning.
            // `msg` is NUL-terminated; find the NUL or fall back to the
            // buffer length.
            let detail = status_message(&upb_status);
            Err(Error::PoolAdd { detail })
        }
    }

    /// Decode `bytes` as a serialized
    /// `google.protobuf.FileDescriptorSet` and add every contained file
    /// to the pool, in order.
    ///
    /// This is the natural pair to `protoc --descriptor_set_out=...`,
    /// which emits a FileDescriptorSet rather than a single
    /// FileDescriptorProto. Errors out at the first file that fails to
    /// add (any earlier files are already in the pool — by upb's design,
    /// `add_serialized_file` is not transactional).
    ///
    /// Returns the [`FileDef`] for the last file added on success.
    ///
    /// ## Implementation note
    ///
    /// We scan the FileDescriptorSet wire-format inline rather than
    /// decoding it into a `upb_Message`, because the FileDescriptorSet
    /// mini-table iteration helpers (`upb_Message_GetArray` plus a
    /// hand-rolled `upb_MiniTableField` literal) would be more fragile
    /// across upb versions than the varint scan. The scan only needs
    /// the well-known field tag for `FileDescriptorSet.file`, which is
    /// `1` by spec and cannot change without breaking the protobuf
    /// universe.
    pub fn add_serialized_set(&self, bytes: &[u8]) -> crate::Result<FileDef<'_>> {
        // FileDescriptorSet's only field: `repeated FileDescriptorProto file = 1`.
        // Wire tag = (field_number << 3) | wire_type.
        //   field 1 + length-delimited (2) = 0x0A
        const FILE_FIELD_TAG: u64 = (1 << 3) | 2;

        let mut last: Option<FileDef<'_>> = None;
        let mut pos = 0usize;

        while pos < bytes.len() {
            let (tag, n) = read_varint(&bytes[pos..])
                .ok_or(Error::Decode(crate::error::DecodeStatus::Malformed))?;
            pos += n;

            let wire_type = tag & 0x7;
            let field_number = tag >> 3;

            if field_number == 1 && wire_type == 2 && tag == FILE_FIELD_TAG {
                // Length-delimited FileDescriptorProto payload.
                let (len, n) = read_varint(&bytes[pos..])
                    .ok_or(Error::Decode(crate::error::DecodeStatus::Malformed))?;
                pos += n;
                let len = len as usize;
                let end = pos
                    .checked_add(len)
                    .ok_or(Error::Decode(crate::error::DecodeStatus::Malformed))?;
                if end > bytes.len() {
                    return Err(Error::Decode(crate::error::DecodeStatus::Malformed));
                }
                last = Some(self.add_serialized_file(&bytes[pos..end])?);
                pos = end;
            } else {
                // Unknown field — skip it. We have to advance past the
                // payload, whose length depends on wire_type.
                pos = skip_field(bytes, pos, wire_type as u8)
                    .ok_or(Error::Decode(crate::error::DecodeStatus::Malformed))?;
            }
        }

        last.ok_or(Error::PoolAdd {
            detail: "FileDescriptorSet contained no files".to_string(),
        })
    }

    /// Look up a message by its fully-qualified protobuf name
    /// (e.g. `"google.protobuf.Timestamp"`). Returns `None` if no such
    /// message has been added to this pool.
    pub fn find_message(&self, full_name: &str) -> Option<MessageDef<'_>> {
        // upb_DefPool_FindMessageByName takes a NUL-terminated C string.
        let cname = CString::new(full_name).ok()?;
        // SAFETY: pool pointer is live; cname stays alive until the end
        // of the call (and we don't keep its pointer). upb does not
        // mutate either argument.
        let ptr = unsafe { sys::upb_DefPool_FindMessageByName(self.raw.as_ptr(), cname.as_ptr()) };
        NonNull::new(ptr as *mut sys::upb_MessageDef).map(|raw| MessageDef {
            raw,
            _pool: PhantomData,
        })
    }

    /// Look up an enum by its fully-qualified protobuf name.
    pub fn find_enum(&self, full_name: &str) -> Option<EnumDef<'_>> {
        let cname = CString::new(full_name).ok()?;
        // SAFETY: as above.
        let ptr = unsafe { sys::upb_DefPool_FindEnumByName(self.raw.as_ptr(), cname.as_ptr()) };
        NonNull::new(ptr as *mut sys::upb_EnumDef).map(|raw| EnumDef {
            raw,
            _pool: PhantomData,
        })
    }

    /// Raw pointer accessor for in-crate consumers (decode/encode and
    /// the future message accessors). `pub(crate)` so external users
    /// can't get the raw pointer.
    #[allow(dead_code)] // wired up by the next-phase accessor agent.
    pub(crate) fn as_ptr(&self) -> *mut sys::upb_DefPool {
        self.raw.as_ptr()
    }

    /// Raw `upb_DefPool*` for external crates that need to call
    /// `upb_DefPool_*` functions directly (e.g. the PyO3 bindings layer).
    ///
    /// # Safety
    /// The caller must not use the pointer after the `DefPool` is dropped.
    /// The pointer must not be used to mutate the pool concurrently.
    pub unsafe fn raw_ptr(&self) -> *mut sys::upb_DefPool {
        self.raw.as_ptr()
    }
}

impl Default for DefPool {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for DefPool {
    fn drop(&mut self) {
        // SAFETY: `self.raw` was obtained from `upb_DefPool_New` and
        // not freed yet. After this call the pointer is dangling, but
        // `self` is dropped immediately.
        unsafe { sys::upb_DefPool_Free(self.raw.as_ptr()) }
    }
}

impl std::fmt::Debug for DefPool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DefPool")
            .field("raw", &self.raw.as_ptr())
            .finish()
    }
}

// ---------------------------------------------------------------------
// FileDef
// ---------------------------------------------------------------------

/// Borrowed view of a single `.proto` file's descriptor.
///
/// Cheap to `Copy`; lifetime-tied to the [`DefPool`] it came from so
/// the compiler refuses to outlive the underlying memory.
#[derive(Clone, Copy)]
pub struct FileDef<'pool> {
    raw: NonNull<sys::upb_FileDef>,
    _pool: PhantomData<&'pool DefPool>,
}

impl<'pool> FileDef<'pool> {
    /// Source `.proto` filename, as supplied in the FileDescriptorProto.
    pub fn name(&self) -> &'pool str {
        // SAFETY: `raw` borrowed from a live pool (lifetime enforced
        // by PhantomData). `upb_FileDef_Name` returns a pointer into
        // pool-owned, NUL-terminated UTF-8.
        unsafe { c_str_to_pool_str(sys::upb_FileDef_Name(self.raw.as_ptr())) }
    }

    /// Package (proto `package` statement), `""` if unset.
    pub fn package(&self) -> &'pool str {
        // SAFETY: same as `name()`.
        unsafe { c_str_to_pool_str(sys::upb_FileDef_Package(self.raw.as_ptr())) }
    }

    /// Internal: hand the underlying pointer to other in-crate code.
    #[allow(dead_code)] // wired up by the next-phase accessor agent.
    pub(crate) fn raw(&self) -> *const sys::upb_FileDef {
        self.raw.as_ptr()
    }

    /// Raw `upb_FileDef*` for external crates (e.g. the PyO3 bindings).
    ///
    /// # Safety
    /// Caller must not use the pointer after the owning `DefPool` drops.
    pub unsafe fn raw_ptr(&self) -> *const sys::upb_FileDef {
        self.raw.as_ptr()
    }
}

impl std::fmt::Debug for FileDef<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FileDef")
            .field("name", &self.name())
            .field("package", &self.package())
            .finish()
    }
}

// ---------------------------------------------------------------------
// MessageDef
// ---------------------------------------------------------------------

/// Borrowed view of a single protobuf message's descriptor.
#[derive(Clone, Copy)]
pub struct MessageDef<'pool> {
    raw: NonNull<sys::upb_MessageDef>,
    _pool: PhantomData<&'pool DefPool>,
}

impl<'pool> MessageDef<'pool> {
    /// Fully-qualified protobuf name (e.g. `"google.protobuf.Timestamp"`).
    pub fn full_name(&self) -> &'pool str {
        // SAFETY: lifetime tied to pool; upb returns pool-owned UTF-8.
        unsafe { c_str_to_pool_str(sys::upb_MessageDef_FullName(self.raw.as_ptr())) }
    }

    /// Short name (the final identifier of the fully-qualified name).
    pub fn name(&self) -> &'pool str {
        // SAFETY: as above.
        unsafe { c_str_to_pool_str(sys::upb_MessageDef_Name(self.raw.as_ptr())) }
    }

    /// Look up a field by its proto name. Returns `None` if absent.
    pub fn field_by_name(&self, name: &str) -> Option<FieldDef<'pool>> {
        // We call the `WithSize` variant to avoid making a C string for
        // a short field name.
        // SAFETY: name slice lives for the call; upb does not retain.
        let ptr = unsafe {
            sys::upb_MessageDef_FindFieldByNameWithSize(
                self.raw.as_ptr(),
                name.as_ptr() as *const c_char,
                name.len(),
            )
        };
        NonNull::new(ptr as *mut sys::upb_FieldDef).map(|raw| FieldDef {
            raw,
            _pool: PhantomData,
        })
    }

    /// Look up a field by tag number.
    pub fn field_by_number(&self, number: u32) -> Option<FieldDef<'pool>> {
        // SAFETY: `self.raw` is live.
        let ptr = unsafe { sys::upb_MessageDef_FindFieldByNumber(self.raw.as_ptr(), number) };
        NonNull::new(ptr as *mut sys::upb_FieldDef).map(|raw| FieldDef {
            raw,
            _pool: PhantomData,
        })
    }

    /// Iterate over every field in the message in declaration order.
    pub fn fields(&self) -> impl Iterator<Item = FieldDef<'pool>> + '_ {
        let count = self.field_count();
        let raw = self.raw;
        (0..count).filter_map(move |i| {
            // SAFETY: `i` is bounded by `field_count()`; upb returns
            // non-null in that range.
            let ptr = unsafe { sys::upb_MessageDef_Field(raw.as_ptr(), i as std::os::raw::c_int) };
            NonNull::new(ptr as *mut sys::upb_FieldDef).map(|raw| FieldDef {
                raw,
                _pool: PhantomData,
            })
        })
    }

    /// Number of fields declared on this message.
    pub fn field_count(&self) -> usize {
        // SAFETY: live MessageDef. The C API returns int; clamp to 0
        // on the (impossible) negative path.
        let n = unsafe { sys::upb_MessageDef_FieldCount(self.raw.as_ptr()) };
        n.max(0) as usize
    }

    /// Raw `upb_MessageDef*` for external crates.
    ///
    /// # Safety
    /// The pointer is valid for the lifetime of the owning [`DefPool`].
    pub unsafe fn raw_ptr(&self) -> *const sys::upb_MessageDef {
        self.raw.as_ptr()
    }

    /// Internal raw accessor (pub for encode/decode and PyO3 bindings).
    pub(crate) fn raw(&self) -> *const sys::upb_MessageDef {
        self.raw.as_ptr()
    }

    /// The message's mini-table. Needed by `upb_Message_New` and
    /// `upb_Decode`. Exposed for external crates that do their own
    /// message allocation (e.g. the PyO3 bindings layer).
    ///
    /// # Safety
    /// The returned pointer is valid for the lifetime of the owning pool.
    pub fn mini_table(&self) -> *const sys::upb_MiniTable {
        // SAFETY: live MessageDef yields a non-null mini-table.
        unsafe { sys::upb_MessageDef_MiniTable(self.raw.as_ptr()) }
    }
}

impl std::fmt::Debug for MessageDef<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MessageDef")
            .field("full_name", &self.full_name())
            .field("field_count", &self.field_count())
            .finish()
    }
}

// ---------------------------------------------------------------------
// FieldDef
// ---------------------------------------------------------------------

/// Borrowed view of a single field's descriptor.
#[derive(Clone, Copy)]
pub struct FieldDef<'pool> {
    raw: NonNull<sys::upb_FieldDef>,
    _pool: PhantomData<&'pool DefPool>,
}

impl<'pool> FieldDef<'pool> {
    /// Field's proto name (e.g. `"foo_bar"`).
    pub fn name(&self) -> &'pool str {
        // SAFETY: live FieldDef; upb returns pool-owned UTF-8.
        unsafe { c_str_to_pool_str(sys::upb_FieldDef_Name(self.raw.as_ptr())) }
    }

    /// Field number (the `=N` tag).
    pub fn number(&self) -> u32 {
        // SAFETY: live FieldDef.
        unsafe { sys::upb_FieldDef_Number(self.raw.as_ptr()) }
    }

    /// Coarse type — collapses descriptor.proto's 18 wire types into 11
    /// canonical [`FieldType`]s.
    pub fn field_type(&self) -> FieldType {
        // SAFETY: live FieldDef.
        let ct = unsafe { sys::upb_FieldDef_CType(self.raw.as_ptr()) };
        FieldType::from_ctype(ct)
    }

    /// Returns true for `repeated` fields (and for proto3's implicit
    /// repeated map fields, which `is_map` further distinguishes).
    pub fn is_repeated(&self) -> bool {
        // SAFETY: live FieldDef.
        unsafe { sys::upb_FieldDef_IsRepeated(self.raw.as_ptr()) }
    }

    /// Returns true if this field is a `map<K,V>`.
    pub fn is_map(&self) -> bool {
        // SAFETY: live FieldDef.
        unsafe { sys::upb_FieldDef_IsMap(self.raw.as_ptr()) }
    }

    /// If this is a message-typed field, return the sub-message's
    /// descriptor. Otherwise `None`.
    pub fn message_subtype(&self) -> Option<MessageDef<'pool>> {
        // SAFETY: live FieldDef. Returns null if the field isn't a
        // message type — that's an `Option::None`, not an error.
        let ptr = unsafe { sys::upb_FieldDef_MessageSubDef(self.raw.as_ptr()) };
        NonNull::new(ptr as *mut sys::upb_MessageDef).map(|raw| MessageDef {
            raw,
            _pool: PhantomData,
        })
    }

    /// If this is an enum-typed field, return the enum's descriptor.
    pub fn enum_subtype(&self) -> Option<EnumDef<'pool>> {
        // SAFETY: live FieldDef.
        let ptr = unsafe { sys::upb_FieldDef_EnumSubDef(self.raw.as_ptr()) };
        NonNull::new(ptr as *mut sys::upb_EnumDef).map(|raw| EnumDef {
            raw,
            _pool: PhantomData,
        })
    }

    /// Raw `upb_FieldDef*` accessor. Exposed for external crates (e.g.
    /// the PyO3 bindings layer) that need to call `upb_FieldDef_*` APIs.
    ///
    /// # Safety
    /// The pointer is valid for the lifetime of the owning [`DefPool`].
    pub fn raw(&self) -> *const sys::upb_FieldDef {
        self.raw.as_ptr()
    }
}

impl std::fmt::Debug for FieldDef<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FieldDef")
            .field("name", &self.name())
            .field("number", &self.number())
            .field("type", &self.field_type())
            .field("repeated", &self.is_repeated())
            .field("map", &self.is_map())
            .finish()
    }
}

// ---------------------------------------------------------------------
// EnumDef
// ---------------------------------------------------------------------

/// Borrowed view of an enum's descriptor.
#[derive(Clone, Copy)]
pub struct EnumDef<'pool> {
    raw: NonNull<sys::upb_EnumDef>,
    _pool: PhantomData<&'pool DefPool>,
}

impl<'pool> EnumDef<'pool> {
    /// Fully-qualified protobuf name.
    pub fn full_name(&self) -> &'pool str {
        // SAFETY: live EnumDef; upb returns pool-owned UTF-8.
        unsafe { c_str_to_pool_str(sys::upb_EnumDef_FullName(self.raw.as_ptr())) }
    }

    /// Look up an enumerator's numeric value by its proto name.
    pub fn value_by_name(&self, name: &str) -> Option<i32> {
        // SAFETY: name slice lives for the call; not retained.
        let ptr = unsafe {
            sys::upb_EnumDef_FindValueByNameWithSize(
                self.raw.as_ptr(),
                name.as_ptr() as *const c_char,
                name.len(),
            )
        };
        if ptr.is_null() {
            None
        } else {
            // SAFETY: non-null `EnumValueDef` ptr from upb is live.
            Some(unsafe { sys::upb_EnumValueDef_Number(ptr) })
        }
    }

    /// Look up an enumerator's proto name by its numeric value. Returns
    /// `None` for unknown values (proto3 open enums hand back the
    /// integer; this is for the reverse direction).
    pub fn name_by_value(&self, value: i32) -> Option<&'pool str> {
        // SAFETY: live EnumDef.
        let ptr = unsafe { sys::upb_EnumDef_FindValueByNumber(self.raw.as_ptr(), value) };
        if ptr.is_null() {
            None
        } else {
            // SAFETY: `ptr` is a live `upb_EnumValueDef*` borrowed
            // from the pool; its name is pool-owned UTF-8.
            Some(unsafe { c_str_to_pool_str(sys::upb_EnumValueDef_Name(ptr)) })
        }
    }

    /// Internal: raw `upb_EnumDef*` for use by accessors.
    #[allow(dead_code)] // wired up by the next-phase accessor agent.
    pub(crate) fn raw(&self) -> *const sys::upb_EnumDef {
        self.raw.as_ptr()
    }
}

impl std::fmt::Debug for EnumDef<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EnumDef")
            .field("full_name", &self.full_name())
            .finish()
    }
}

// ---------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------

/// Wrap a NUL-terminated C string returned by upb as a `&str` whose
/// lifetime is tied to the pool that owns it.
///
/// # Safety
/// - `ptr` must be NUL-terminated and remain live for the lifetime
///   `'pool`. upb's descriptor strings satisfy both: they're stored in
///   the pool's internal arena, freed only when the pool itself drops.
/// - The bytes are required to be valid UTF-8. Descriptor names are
///   restricted by the protobuf spec to a subset of ASCII; we still
///   verify with `from_utf8` rather than `from_utf8_unchecked` because
///   the cost is negligible and it lets a corrupted/forged descriptor
///   surface as a panic at the boundary instead of UB downstream.
unsafe fn c_str_to_pool_str<'pool>(ptr: *const c_char) -> &'pool str {
    if ptr.is_null() {
        return "";
    }
    // SAFETY: caller asserts NUL-termination and lifetime.
    let cstr = unsafe { std::ffi::CStr::from_ptr(ptr) };
    // Descriptor identifiers are spec-restricted to ASCII; non-UTF-8
    // would mean either a bug or pool corruption. Panic loudly.
    cstr.to_str()
        .expect("upb returned non-UTF-8 in a descriptor name (pool corruption)")
}

/// Decode a single base-128 varint from the head of `buf`. Returns
/// `(value, bytes_consumed)` or `None` on truncated/overlong input.
fn read_varint(buf: &[u8]) -> Option<(u64, usize)> {
    let mut value: u64 = 0;
    let mut shift = 0;
    for (i, &b) in buf.iter().take(10).enumerate() {
        // Protobuf varints are at most 10 bytes (uint64).
        value |= ((b & 0x7f) as u64) << shift;
        if b & 0x80 == 0 {
            return Some((value, i + 1));
        }
        shift += 7;
    }
    None
}

/// Advance past one wire-format field whose tag has already been
/// consumed. `pos` is the byte index immediately after the tag varint;
/// `wire_type` is the low 3 bits of that tag. Returns the index
/// after the field's payload, or `None` if the stream is malformed.
fn skip_field(buf: &[u8], mut pos: usize, wire_type: u8) -> Option<usize> {
    match wire_type {
        0 => {
            // VARINT
            let (_, n) = read_varint(buf.get(pos..)?)?;
            pos += n;
        }
        1 => {
            // I64
            pos = pos.checked_add(8)?;
            if pos > buf.len() {
                return None;
            }
        }
        2 => {
            // LEN
            let (len, n) = read_varint(buf.get(pos..)?)?;
            pos += n;
            pos = pos.checked_add(len as usize)?;
            if pos > buf.len() {
                return None;
            }
        }
        5 => {
            // I32
            pos = pos.checked_add(4)?;
            if pos > buf.len() {
                return None;
            }
        }
        // SGROUP/EGROUP (3/4) are deprecated and shouldn't appear in a
        // FileDescriptorSet. Anything else is malformed.
        _ => return None,
    }
    Some(pos)
}

/// Extract a Rust-owned `String` from a populated `upb_Status`.
fn status_message(status: &sys::upb_Status) -> String {
    // `msg` is a 511-byte NUL-terminated buffer. Find the NUL or use
    // the full length as a fallback. Bytes are not guaranteed UTF-8 by
    // upb, so we use `from_utf8_lossy`.
    let bytes: &[u8] = unsafe {
        // SAFETY: `msg` is a valid in-struct array; we treat its
        // contents as a byte slice up to the NUL terminator.
        // Cast through *const u8 because c_char is i8 on x86 and u8 on aarch64.
        std::slice::from_raw_parts(
            status.msg.as_ptr() as *const u8,
            status.msg.len(),
        )
    };
    let len = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..len]).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_pool_returns_non_null() {
        // Smoke: prove DefPool wraps `upb_DefPool_New` without UB.
        // The test-fixtures agent will add a follow-up test that
        // actually loads a serialized FileDescriptorProto via
        // `add_serialized_file`.
        let pool = DefPool::new();
        // `as_ptr` is pub(crate) but visible inside the test mod.
        assert!(!pool.as_ptr().is_null());
    }

    #[test]
    fn default_pool_matches_new() {
        let _pool = DefPool::default();
    }

    #[test]
    fn find_message_on_empty_pool_returns_none() {
        // Without any files added, lookups must produce None, not
        // panic or return a dangling pointer.
        let pool = DefPool::new();
        assert!(pool.find_message("anything.at.all").is_none());
        assert!(pool.find_enum("anything.at.all").is_none());
    }

    #[test]
    fn add_serialized_file_rejects_garbage() {
        // Random bytes must fail decoding cleanly. Either Decode (the
        // bytes weren't a FileDescriptorProto) or PoolAdd (decoded to
        // an empty/invalid descriptor that upb rejected) — both are
        // acceptable safe-error outcomes.
        let pool = DefPool::new();
        let bogus = [0u8, 1, 2, 3, 4, 5, 6, 7, 8, 9];
        let err = pool
            .add_serialized_file(&bogus)
            .expect_err("garbage bytes must not decode as a FileDescriptorProto");
        match err {
            Error::Decode(_) | Error::PoolAdd { .. } => {}
            other => panic!("unexpected error variant: {other:?}"),
        }
    }
}
