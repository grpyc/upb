# upb (workspace)

This repository hosts two Rust crates wrapping [upb][upb-upstream],
Google's small/fast table-driven protobuf C runtime:

- [**`upb-sys`**](./upb-sys/) — raw FFI + vendored C sources.
  Compiles upb via `cc-rs` at build time. Most users do not depend on
  this directly.
- [**`upb`**](./upb/) — safe Rust wrappers (Arena / DefPool / Message
  / decode / encode). What most callers want.

**Status:** stable (0.1.0). API may change between betas. See
[`CHANGELOG.md`](./CHANGELOG.md) for what landed and
[`KNOWN_GAPS.md`](./KNOWN_GAPS.md) for what's NOT done at this beta cut.

[upb-upstream]: https://github.com/protocolbuffers/protobuf/tree/main/upb

## Why upb

For dynamic protobuf workloads (no compile-time codegen), upb is
significantly faster than `prost-reflect`:

- Packed mini-table layout for branchless field dispatch
- Arena allocator that bulk-frees messages
- ~500ns per typical RPC message (decode), vs ~2-3µs for `prost-reflect`

## Quick start

```rust
use upb::{Arena, DefPool, Message};

// Parse a `.proto` (use `protox` or pre-compiled FileDescriptorSet bytes)
let fds_bytes: &[u8] = std::fs::read("helloworld.fds")?;

let pool = DefPool::new();
pool.add_serialized_file(fds_bytes)?;
let msg_def = pool.find_message("helloworld.HelloRequest").unwrap();

// Construct and populate a message in an arena
let arena = Arena::new();
let mut msg = Message::new(&arena, &msg_def);
msg.set_string(msg_def.field_by_name("name").unwrap(), "world")?;

// Encode to wire format
let bytes = upb::encode(&msg)?;
assert!(!bytes.is_empty());

// Decode back into a fresh arena
let arena2 = Arena::new();
let decoded = upb::decode(&bytes, &msg_def, &arena2)?;
let name = decoded.get_string(msg_def.field_by_name("name").unwrap())?;
assert_eq!(name, "world");
```

## Goals

- Safe Rusty API — no `unsafe` in user code
- Pure Rust dependency story for downstream crates (no CMake / Bazel /
  protoc required at build time; `cargo build` is enough)
- Track upstream upb releases on a deliberate (not automatic) cadence
- First-class support for dynamic (runtime descriptor) workloads

## Optimized release builds

For peak performance, enable cross-language LTO so upb's `UPB_API_INLINE`
helpers can inline through the FFI boundary into Rust call sites:

```toml
# In your consuming crate's Cargo.toml:
[dependencies]
upb-sys = { version = "0.0.1", features = ["lto-c"] }

[profile.release]
lto = "thin"          # or "fat" for the absolute max
codegen-units = 1     # required for full LTO benefit
```

Without this, the FFI boundary blocks inlining of upb's tiny inline
helpers (re-exported through `vendor_glue.c` as ordinary exported
symbols). With it, the linker sees both the C body and the Rust call
site as LLVM bitcode and inlines through.

Cost: release link time grows ~3-5×. Debug builds are unaffected.
Smoke-tested on Linux clang/gcc; the flag is `flag_if_supported`'d so
toolchains without ThinLTO (older gcc, default MSVC) silently fall
back to the non-inlined path.

## Non-goals

- Compile-time codegen — out of scope for this crate. Use `protox` or
  upstream `prost-build` if you want generated Rust types. This crate
  is for **dynamic** ser/de.
- Wrapping every upb feature — we expose what dynamic protobuf
  workloads need. PRs for additional surface welcome.

## License


     Copyright 2026 Signeen Inc.
  
     Licensed under the Apache License, Version 2.0 (the "License");
     you may not use this file except in compliance with the License.
     You may obtain a copy of the License at
  
         http://www.apache.org/licenses/LICENSE-2.0
  
     Unless required by applicable law or agreed to in writing, software
     distributed under the License is distributed on an "AS IS" BASIS,
     WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
     See the License for the specific language governing permissions and
     limitations under the License.


See `LICENSE`.

Vendored upb sources are also BSD-3-Clause (see `vendor/upb/LICENSE`).
