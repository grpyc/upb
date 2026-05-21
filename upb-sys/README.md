# upb-sys

Raw FFI bindings and vendored C sources for [upb][upb-upstream], Google's
small, fast, table-driven protobuf C runtime.

**This crate exposes the unsafe FFI surface only.** Most consumers should
depend on [`upb`][upb-crate] instead, which provides a safe Rust API on
top of these bindings.

[![Crates.io](https://img.shields.io/crates/v/upb-sys.svg)](https://crates.io/crates/upb-sys)

**Status:** beta (0.1.0-beta.N). API and ABI surfaces may change between
beta releases.

## What it does

- Vendors the upb C runtime (currently from `protobuf v3.28.3`,
  immutable SHA in `vendor/VERSION`)
- Compiles it via `cc-rs` at build time — no system protoc, no CMake,
  no Bazel required
- Generates raw FFI bindings via `bindgen` (~500 functions, plus all
  upb types/enums)
- Registers `links = "upb"` so Cargo enforces single-instance linking
  across the dependency graph

## Build requirements

- A C compiler (`clang` or `gcc` on Unix; MSVC or MinGW on Windows)
- That's it. `cc-rs` finds the right toolchain for the target triple.

## Features

| feature | default | what it does |
|---|---|---|
| `lto-c` | off | Compiles the vendored C with `-flto=thin` so cross-language LTO can inline upb's `UPB_API_INLINE` helpers into Rust callers. Pair with `[profile.release] lto = "thin"`. |

## Stability promise

This is the FFI surface of upb. The Rust `extern "C"` signatures track
whatever upb's headers expose at the vendored SHA. We bump the vendored
upb version deliberately (not automatically) and call out ABI shifts in
the `CHANGELOG.md` at the repo root.

For a stable Rust API, use the [`upb`][upb-crate] wrapper crate.

## Vendoring the upstream sources

The `scripts/` directory ships with `update-vendor.sh`,
`regen-source-list.sh`, and `check-vendor-fresh.sh` for bumping to a
new upb release. See `scripts/README.md` for the workflow.

## License

The Rust wrapper code in this crate is **Apache-2.0** (Copyright 2026
Signeen Inc.). See [`LICENSE`](./LICENSE) for the full text and
[`NOTICE`](./NOTICE) for Apache-required attribution.

The bundled C sources under `vendor/upb/` and `vendor/utf8_range/` keep
their own (compatible) licenses — upstream attribution + license text
is reproduced verbatim in [`ACKNOWLEDGMENTS.md`](./ACKNOWLEDGMENTS.md)
and the originals live alongside the source at `vendor/upb/LICENSE`
(BSD-3, Google) and `vendor/utf8_range/LICENSE` (MIT). Both are
Apache-2.0-compatible.

[upb-upstream]: https://github.com/protocolbuffers/protobuf/tree/main/upb
[upb-crate]: https://crates.io/crates/upb
