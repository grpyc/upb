# Changelog

All notable changes to `upb` and `upb-sys` are documented here.

The format is loosely based on [Keep a Changelog][kac] and the project
follows [Semantic Versioning][semver] (with the pre-release annotations
on the `0.1.0-beta.N` cycle).

[kac]: https://keepachangelog.com/en/1.1.0/
[semver]: https://semver.org/spec/v2.0.0.html

## [Unreleased]

## [0.1.0-beta.1] — 2026-05-21

First public beta. Both crates published together. Licensed under
**Apache-2.0** (Copyright 2026 Signeen Inc.); see `LICENSE` and
`NOTICE`. Vendored third-party components (upb, utf8_range) keep
their own licenses; see `ACKNOWLEDGMENTS.md`.

### `upb-sys` (raw FFI + vendored C)

- Vendors upb `v3.28.3` from `protocolbuffers/protobuf`
  (SHA `5fda5abda3dee5f7a102c85860594bff8d8610bd`); see
  `upb-sys/vendor/VERSION` for the immutable pin
- `build.rs` compiles the vendored C via `cc-rs` (54 upb files + utf8_range +
  a 30-line `vendor_glue.c` that re-emits `UPB_API_INLINE` helpers as
  exported symbols)
- Bindings generated at build time via `bindgen` (allowlists `upb_*`,
  `kUpb_*`, `UPB_*` only — no transitive libc dump)
- `links = "upb"` registered so Cargo enforces single-instance linking
- Opt-in `lto-c` feature passes `-flto=thin` to the C compiler for
  cross-language LTO with `[profile.release] lto = "thin"`
- `scripts/update-vendor.sh`, `regen-source-list.sh`,
  `check-vendor-fresh.sh` for tracked vendor bumps

### `upb` (safe Rust wrapper)

- `Arena` — owns `upb_Arena*`, RAII via `Drop`
- `DefPool` + `MessageDef<'pool>` + `FieldDef<'pool>` + `EnumDef<'pool>`
  + `FileDef<'pool>` with compile-time lifetime checking via
  `PhantomData<&'pool DefPool>`
- `Message` — wraps an `upb_Message*` allocated in an `Arc<Arena>`,
  typed getters/setters for every scalar protobuf type, sub-messages,
  repeated fields (`RepeatedField<T>`), maps (`MapField<K, V>`),
  reflection-style `get_field`/`set_field` via `Value`
- Free-function entry points: `upb::decode(bytes, &msg_def, &arena)` and
  `upb::encode(&msg)` / `upb::encode_into(&msg, &mut Vec<u8>)`
- `Error` enum mapping every upb status code; no panics on malformed
  wire data or unknown fields
- `conformance-runner` binary: implements protobuf's cross-language
  conformance protocol (4-byte LE length-prefixed
  `ConformanceRequest`/`Response`); supports BINARY proto2+proto3
  input/output, skips JSON/text-format
- 119 tests passing: 38 unit + 23 roundtrip + 5 smoke + 53 ports of upb's
  own C test suite (full list of skipped upstream tests in
  `upb/tests/upstream/README.md`)
- cargo-fuzz harnesses for decode/roundtrip/mini_descriptor (run
  60s/target on PR, 4h/target nightly via CI workflow)
- GitHub Actions: build matrix (3 OSes × {stable, beta} + MSRV pin),
  fmt/clippy/check lints, fuzz smoke + nightly, conformance scaffold

### Known beta-quality gaps

See `KNOWN_GAPS.md` for the full list. Notably:
- CI workflows present but have not yet been observed green (the repo
  is fresh; no PR has triggered them)
- Only verified on Linux x86_64 — macOS/Windows/aarch64 builds work in
  principle but are not yet CI-tested
- JSON / text-format ser/de unwrapped
- Extension registry, message comparison, deterministic encoding option
  flags not yet exposed

[Unreleased]: https://github.com/grpyc/upb/compare/v0.1.0-beta.1...HEAD
[0.1.0-beta.1]: https://github.com/grpyc/upb/releases/tag/v0.1.0-beta.1
