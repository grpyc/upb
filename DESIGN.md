# upb (Rust) — design

A safe Rust wrapper around **upb**, Google's small/fast table-driven
protobuf C runtime. Independent crate; **primary consumer is
`grpc-python-on-rust-tokio`** but the crate has no knowledge of that
project — it just exposes upb as a Rusty library.

## Repo layout: `-sys` + wrapper split

This repository is a Cargo workspace with two member crates, following
the standard Rust pattern of separating raw FFI from safe wrappers
(openssl-sys + openssl, libz-sys + flate2, libsqlite3-sys + rusqlite):

- **`upb-sys/`** — unsafe FFI surface. Owns `build.rs`, the vendored C
  sources under `vendor/`, the bindgen invocation, and the
  `links = "upb"` link-key. Re-exports the bindgen output verbatim.
  Pure FFI; no `dependencies` other than `cc` + `bindgen` at build time.
- **`upb/`** — safe Rust wrappers (this design doc's subject). Depends
  on `upb-sys` via a path dep; aliases it internally as `sys` so each
  wrapper module's `use crate::sys::*` lines need no edits.

Most users should depend on **`upb`**. The `-sys` split exists so a
downstream consumer wanting a different safe abstraction (or none at
all) can take a direct dependency on `upb-sys` without inheriting our
wrappers.

## Why this crate exists

For dynamic protobuf (no compile-time codegen) upb is ~3-5× faster than
`prost-reflect` because it uses **mini-tables** (a packed per-field
descriptor) for branchless decode dispatch and an **arena allocator**
that bulk-frees messages.

Google ships an experimental "protobuf-rust" crate that wraps upb, but
its dynamic surface is incomplete and marked alpha. We need stable
dynamic loading **today**, so we maintain our own wrappers.

## Cardinal rules

1. **`unsafe` is contained.** `src/sys.rs` (bindgen-generated FFI) is
   the only place raw upb types appear. Every other module wraps that
   into safe types with a Rusty API. The crate's public surface has
   **no `unsafe fn`**.

2. **One-way dependency.** This crate does NOT depend on
   `grpc-python-on-rust-tokio` or anything else in our stack. It's a
   standalone, publishable crate.

3. **Lifetime safety enforced by the borrow checker.** A `MessageDef`
   borrowed from a `DefPool` cannot outlive the pool. A `Message`
   cannot outlive its `Arena`. Compiler enforces both.

## Crate layout

```
upb/                                   ← workspace root (no longer a crate)
├── Cargo.toml                         ← workspace manifest only
├── DESIGN.md                          ← this file
├── README.md                          ← user-facing docs + quick start
├── LICENSE-BSD-3                      ← upstream upb license (we vendor source)
│
├── upb-sys/                           ← raw FFI + vendored C
│   ├── Cargo.toml                     ← links = "upb"
│   ├── build.rs                       ← cc-rs compiles vendored C; bindgen for FFI
│   ├── wrapper.h                      ← bindgen entry point
│   ├── vendor_glue.c                  ← single-TU re-emit of UPB_API_INLINE helpers
│   ├── LICENSE-BSD-3                  ← duplicate (kept next to vendor/ for sdist)
│   ├── vendor/
│   │   ├── VERSION                    ← which upb release we're at
│   │   ├── upb/                       ← upstream upb sources, vendored
│   │   └── utf8_range/                ← upb's only third-party C dep
│   ├── scripts/
│   │   ├── update-vendor.sh           ← bump to a new upstream tag
│   │   ├── check-vendor-fresh.sh      ← CI guard against hand-edited vendor/
│   │   └── regen-source-list.sh       ← rewrite the `.c` file list in build.rs
│   └── src/
│       └── lib.rs                     ← re-exports bindgen-generated $OUT_DIR/sys.rs
│
├── upb/                               ← safe wrappers (this crate)
│   ├── Cargo.toml                     ← depends on upb-sys via path dep
│   ├── src/
│   │   ├── lib.rs                     ← public API + `use upb_sys as sys;`
│   │   ├── arena.rs                   ← safe Arena
│   │   ├── def_pool.rs                ← safe DefPool, MessageDef, FieldDef, EnumDef
│   │   ├── mini_table.rs              ← safe MiniTable view (rarely needed by users)
│   │   ├── message.rs                 ← safe Message + typed accessors
│   │   ├── decode.rs                  ← decode entry point + errors
│   │   ├── encode.rs                  ← encode entry point + errors
│   │   ├── value.rs                   ← FieldType, Value, ValueRef
│   │   ├── error.rs                   ← Error enum
│   │   └── tests/                     ← in-source unit tests
│   └── tests/
│       ├── roundtrip.rs               ← black-box integration tests
│       ├── upstream/                  ← tests ported from upb/test/
│       └── conformance/               ← protobuf conformance runner
│
└── fuzz/                              ← cargo-fuzz targets (excluded from workspace)
    ├── Cargo.toml                     ← upb = { path = "../upb" }
    └── fuzz_targets/
        ├── decode.rs
        ├── roundtrip.rs
        └── mini_descriptor.rs
```

## Public API sketch

```rust
//! `upb` — safe Rust wrapper around Google's upb protobuf runtime.

pub use arena::Arena;
pub use def_pool::{DefPool, FileDef, MessageDef, FieldDef, EnumDef};
pub use error::{Error, Result, DecodeStatus, EncodeStatus};
pub use message::{
    Message, MapField, MapFieldIter, MapKey, MapValue,
    RepeatedElement, RepeatedField, RepeatedFieldIter,
};
pub use value::{FieldType, Value};
// NOTE: `mini_table::{MiniTable, MiniTableField}` re-exports are listed
// in KNOWN_GAPS.md — module not yet implemented in 0.1.0-beta.1.

mod arena;
mod decode;
mod def_pool;
mod encode;
mod error;
mod message;
mod sys;       // private — raw FFI (via upb-sys re-alias)
mod value;

/// Decode wire bytes into a message in `arena`.
pub fn decode<'a>(
    bytes: &[u8],
    msg_def: &MessageDef<'a>,
    arena: &Arena,
) -> Result<Message>;

/// Encode a message to a freshly-allocated `Vec<u8>`. For zero-copy
/// into a caller-supplied buffer use `Message::encode_into`.
pub fn encode(msg: &Message) -> Result<Vec<u8>>;
```

### Note on `add_serialized_file` vs `add_serialized_set`

upb's C API takes a parsed `FileDescriptorProto*` (a single file). `protoc --descriptor_set_out=...`
emits a `FileDescriptorSet` (a wrapper around `repeated FileDescriptorProto file = 1`). So the
crate exposes two methods:

- **`DefPool::add_serialized_file(bytes)`** — bytes is one serialized `FileDescriptorProto`.
- **`DefPool::add_serialized_set(bytes)`** — bytes is a `FileDescriptorSet`; convenience wrapper
  that varint-scans the wire format and calls `add_serialized_file` per entry.

Use `add_serialized_set` for `.fds` files produced by `protoc`; use `add_serialized_file` when you
already have a single `FileDescriptorProto` (e.g. extracted from `descriptor.file.serialized_pb`
in Python).

## Wrapper conventions

### Ownership

| type | owns | drop behaviour |
|---|---|---|
| `Arena` | `upb_Arena*` | `upb_Arena_Free` |
| `DefPool` | `upb_DefPool*` | `upb_DefPool_Free` |
| `Message` | `Arc<Arena>` + raw `upb_Message*` in that arena | no-op (dies with arena) |
| `MessageDef<'a>` | borrowed pointer + `PhantomData<&'a DefPool>` | no-op |
| `FieldDef<'a>` | same | no-op |

### Lifetime examples

```rust
// DefPool has a long life — typically one per schema, lives for the
// process duration.
let pool = upb::DefPool::new();
let serialized_fds: &[u8] = /* from protox */;
pool.add_serialized_file(serialized_fds)?;

// MessageDef is borrowed from the pool. The compiler won't let us
// drop the pool while this is alive.
let msg_def = pool.find_message("foo.Bar").unwrap();

// Arena owns the allocations for one or more messages. Cheap to
// create; bulk-frees on drop.
let arena = upb::Arena::new();
let mut msg = upb::Message::new(&arena, &msg_def);
msg.set_string(field_name, "hello")?;

// Encode produces an owned Bytes-like value. The arena can be dropped
// independently after this; the encoded bytes are owned.
let encoded: Vec<u8> = upb::encode(&msg)?;
```

### Errors

```rust
pub enum Error {
    DecodeMalformed,
    DecodeMaxDepth,
    DecodeOom,
    EncodeOutOfMemory,
    EncodeMaxDepth,
    PoolAdd { detail: String },
    FieldNotFound { name: String },
    FieldTypeMismatch { name: String, want: FieldType, got: FieldType },
}
```

All upb status codes get mapped to a Result variant. No panics on
malformed wire or unknown fields. `Result<T, upb::Error>` everywhere.

### Field access — two APIs

**Reflection-style (untyped Value):**
```rust
msg.set_field(&field_def, Value::String("x"))?;
let v: Value = msg.get_field(&field_def);
match v { Value::String(s) => ..., _ => ... }
```

**Typed (faster — caller knows the type):**
```rust
msg.set_string(&field_def, "x");
let s: &str = msg.get_string(&field_def);
```

Typed forms skip the type-tag dispatch.

## Build system

`cc-rs` in `build.rs`. List of `.c` files lives in a `const` array
in `build.rs`, maintained by `scripts/regen-source-list.sh`. Bindgen
generates `src/sys.rs` from `vendor/upb/upb.h` with an allowlist of
`upb_.*` symbols.

Flags:
- `-O3` (when `--release`) or `-O0 -g` (debug)
- `-fvisibility=hidden` (prevent symbol clashes with the user's
  protobuf install)
- `-DUPB_BUILD_API`
- Per-platform: `-fno-exceptions`, `-fwrapv` where applicable

**No CMake. No Bazel. No system protoc.** The vendored sources + a C
compiler + `cargo build` is everything.

## Testing layers (all run in CI)

1. **Unit tests** (`src/**/tests`) — each safe wrapper has its own
   round-trip tests against simple schemas.
2. **Integration tests** (`tests/roundtrip.rs`) — black-box tests
   against fully-described `.proto` schemas (vendored FileDescriptorSet
   bytes for a few canonical schemas).
3. **Ported upstream tests** (`tests/upstream/`) — relevant upb
   `test_*.c` files translated to Rust `#[test]` calling our safe API.
   Captures upstream's regression coverage.
4. **Conformance** (`tests/conformance/`) — implements protobuf's
   `ConformanceRequest` / `ConformanceResponse` protocol. Spawned as a
   subprocess by protobuf's official conformance runner. Covers proto2,
   proto3, editions, JSON, text-format, well-known types.

## Fuzzing

`fuzz/` directory uses `cargo-fuzz` (libfuzzer-sys). Three targets:

1. **`decode`** — random bytes → `upb::decode(&bytes, ...)`. Must return
   `Err`, never panic, never UB, never OOM beyond a small bound.
2. **`roundtrip`** — decode → re-encode → decode → check equality.
   Catches encoder/decoder asymmetries.
3. **`mini_descriptor`** — random bytes → `upb_MiniTable_Build`. Must
   not crash the mini-table builder.

Seed corpora from `vendor/upb/test/corpus/` (if available) plus
hand-curated proto messages.

CI runs each target for 60s on every PR. Nightly job runs each for 4
hours.

## Phase 3 — prost-compatible codegen (planned, not yet started)

Once the dynamic path (Phases 0-2) is shipping, a follow-up phase adds a
**codegen frontend** that emits Rust structs wrapping `upb::Message` with
a prost-like surface:

```rust
// generated by upb-codegen from helloworld.proto
pub struct HelloRequest { inner: upb::Message }
impl HelloRequest {
    const MINI_DESCRIPTOR: &'static [u8] = include_bytes!("HelloRequest.bin");
    pub fn new() -> Self;
    pub fn name(&self) -> &str;
    pub fn set_name(&mut self, val: impl Into<String>);
    pub fn encode(&self) -> upb::Result<Vec<u8>>;
    pub fn decode(bytes: &[u8]) -> upb::Result<Self>;
}
```

Goals:
- Drop the `prost` dep from `grpc-python-on-rust-tokio` (one codec, not two).
- prost-style ergonomics for compile-time-known schemas (channelz, health, xDS, ORCA, …).
- Mini-descriptors pre-baked at build time; loaded into a process-global pool on first use.
- API-compat shim implementing `prost::Message` so existing call sites migrate by `use` rename.

Out of scope for this crate's Phase 0-2; tracked separately as a future deliverable.

## Versioning

- We pin to a tagged upb release (e.g. `v28.x`); stored in
  `vendor/VERSION`.
- Public Rust API starts at `0.x`; stabilises once `grpc-python-on-rust-tokio`
  has been on it for a release cycle with no API changes needed.
- We bump the upb upstream version deliberately — not automatically — so
  ABI/behaviour changes get explicit review.
