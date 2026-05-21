# upb

Safe Rust wrapper around [upb][upb-upstream], Google's small, fast,
table-driven protobuf C runtime.

[![Crates.io](https://img.shields.io/crates/v/upb.svg)](https://crates.io/crates/upb)
[![docs.rs](https://docs.rs/upb/badge.svg)](https://docs.rs/upb)

**Status:** beta (0.1.0-beta.N). The public API may change between
beta releases. We will move to a stable 0.1.0 once the conformance
suite is green for proto2+proto3 binary, CI is green on Linux+macOS+
Windows, and at least one downstream consumer has shipped against it.
See `CHANGELOG.md` and `KNOWN_GAPS.md` at the repo root.

## Why

For **dynamic** protobuf workloads — i.e. you're parsing `.proto` /
`FileDescriptorSet` at runtime, not codegen-ing Rust at build time —
upb is meaningfully faster than `prost-reflect`:

| codec | typical decode time per RPC message |
|---|---|
| upb (this crate) | ~500 ns |
| `prost-reflect` | ~2-3 µs |
| google pure-Python protobuf | ~30-50 µs |

upb achieves this with **mini-tables** (a packed per-field descriptor
laid out for branchless dispatch) and an **arena allocator** that
bulk-frees sub-messages.

## Quick start

```rust
use std::sync::Arc;
use upb::{Arena, DefPool, Message};

// Load a FileDescriptorSet (from protox, or `protoc --descriptor_set_out=…`):
let fds_bytes: &[u8] = include_bytes!("helloworld.fds");

let pool = DefPool::new();
pool.add_serialized_set(fds_bytes)?;
let msg_def = pool.find_message("helloworld.HelloRequest").unwrap();

// Construct and populate a message in an arena:
let arena = Arc::new(Arena::new());
let mut msg = Message::new(&arena, &msg_def);
msg.set_string(&msg_def.field_by_name("name").unwrap(), "world")?;

// Encode to wire format:
let bytes = upb::encode(&msg)?;

// Decode back into a fresh arena:
let arena2 = Arc::new(Arena::new());
let decoded = upb::decode(&bytes, &msg_def, &arena2)?;
let name = decoded.get_string(&msg_def.field_by_name("name").unwrap())?;
assert_eq!(name, "world");
# Ok::<(), upb::Error>(())
```

## Lifetimes (enforced by the borrow checker)

- A `MessageDef<'a>` borrows from its `DefPool` — the compiler rejects
  using a def after the pool is dropped.
- A `Message` holds an `Arc<Arena>` — the message keeps its arena
  alive automatically; dropping the arena before the message is a
  compile error.
- String / bytes accessors return `&str` / `&[u8]` views into the
  message's arena. Borrowed for the lifetime of `&self`.

## Cardinal rules of this crate

1. **No `unsafe fn` in the public API.** All `unsafe` is contained in
   private function bodies with `// SAFETY:` justifications.
2. **One-way dep on `upb-sys`.** This crate adds no other build deps;
   `cargo build` succeeds with just a C compiler.
3. **Drop semantics are airtight.** No leaks, no double-frees, no UAF
   — verified by 119 tests including 53 ports of upb's own C test suite.

## Known gaps (beta-quality caveats)

See `KNOWN_GAPS.md` at the repo root for the full list. Highlights:

- **No JSON or text-format ser/de** (upb supports both; safe wrapper TBD)
- **No extension registry** for proto2 extensions
- **No `Message::is_equal`** wrapper (upb has `upb_Message_IsEqual`)
- **53 upstream upb tests skipped** during the port (documented in
  `upb/tests/upstream/README.md`)
- **Single-platform CI verified** (Linux x86_64); macOS/Windows/aarch64
  builds work in principle via `cc-rs` but are not yet exercised in CI

## Performance tuning

For peak performance, enable cross-language LTO so upb's
`UPB_API_INLINE` helpers can inline through the FFI boundary into
Rust call sites:

```toml
[dependencies]
upb-sys = { version = "0.1.0-beta.1", features = ["lto-c"] }

[profile.release]
lto = "thin"
codegen-units = 1
```

Cost: ~3-5× longer link time on release builds. Debug builds untouched.

## License

The Rust code in this crate is **Apache-2.0** (Copyright 2026 Signeen
Inc.). See [`LICENSE`](./LICENSE) and [`NOTICE`](./NOTICE).

The transitive `upb-sys` dependency vendors upb (BSD-3, Google) and
utf8_range (MIT); both are Apache-2.0-compatible. See
[`ACKNOWLEDGMENTS.md`](./ACKNOWLEDGMENTS.md) for upstream attribution
and verbatim license text.

[upb-upstream]: https://github.com/protocolbuffers/protobuf/tree/main/upb
