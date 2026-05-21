# Known gaps — `upb` 0.1.0-beta

A frank list of what isn't done yet at the beta cut. We will close these
incrementally before the stable `0.1.0` cut.

## Verified-only-on-one-platform

CI workflows exist (`.github/workflows/*.yml`) but **have not yet been
observed green on a real GitHub Actions runner**. The first PR will tell
us. Builds and tests pass on Linux x86_64 with stable Rust 1.85 and
clang ≥14. Untested on:

- macOS (Apple clang, Apple Silicon arm64)
- Windows (MSVC and MinGW)
- musl (Alpine wheel context)
- aarch64 Linux
- 32-bit targets

`cc-rs` handles cross-target C compilation in principle and our
`flag_if_supported` guards in `build.rs` are designed for portability,
but the first non-Linux build will probably surface 2-3 issues.

## Untested in production-shape conditions

- **Conformance runner** has been built and unit-checked but never
  actually run against the upstream `conformance_test_runner` binary
  end-to-end. First real run could surface framing or skipped-category
  bugs.
- **Fuzz harnesses** compile and run; 5-second runs found nothing.
  The nightly 4-hour CI run is the meaningful coverage target; results
  pending first run.
- **No real consumer** depends on the crate yet. API ergonomics will
  shift as the first integration surfaces gaps.

## Functional gaps in the safe API

These are deliberate scope cuts for the beta. Each is tracked in CHANGELOG
or `upb/tests/upstream/README.md` for full provenance.

| feature | status | notes |
|---|---|---|
| JSON ser/de | not exposed | upb has `upb_JsonEncode`/`upb_JsonDecode`; safe wrapper TBD |
| Text format | not exposed | similarly available in upb |
| Extension registry | not exposed | proto2 extensions cannot be parsed |
| `Message::is_equal` | not exposed | upb has `upb_Message_IsEqual` |
| Deterministic encode option | not exposed | `upb_EncodeOption_Deterministic` flag |
| `check_required` decode option | not exposed | proto2 only |
| Max-depth decode override | not exposed | uses upb default (100) |
| `Array::resize` | not exposed | append/iter only |
| `Map::remove` return value | not exposed | upb returns whether key existed |
| `DeepClone` / `MergeFrom` / `Promote` | not exposed | |
| `Arena::with_initial_block(size)` | accepts size, **ignored** | upb's public API doesn't expose sizing without a custom allocator |
| Editions (proto 2023 editions semantics) | works at parse level | runtime features-table semantics not validated |
| `mini_table::{MiniTable, MiniTableField}` re-exports | not implemented | module doesn't exist; remove from doc sketch or implement |

## Test gaps

- One doc-test `#[ignore]`'d in `upb/src/decode.rs` (needs a real
  `DefPool` to round-trip; will be enabled once we have an inline
  schema fixture)
- 53 upstream upb C tests intentionally skipped during the port
  (mostly `UPB_PRIVATE(...)` internals, threading, codecs we don't
  wrap); listed in `upb/tests/upstream/README.md`
- No criterion benchmarks — perf claims in the README are from upb's
  upstream benchmarks plus profile measurements in a related project;
  not reproducible from this crate yet

## Operational gaps

- No `cargo publish` smoke test on a real crates.io upload
- `Cargo.toml` `repository` / `homepage` point at the placeholder URL
  `https://github.com/grpyc/upb` — replace with the actual public
  URL before the first publish
- No `SECURITY.md` policy yet
- `update-vendor.sh` is bash + GNU coreutils; Windows-without-WSL users
  can't bump vendor (cosmetic — vendor bumps are infrequent)
- Symbol-visibility (`-fvisibility=hidden`) coexistence with a host's
  separately-loaded `protobuf>=4` upb is untested

## Planned but not started

- `prost::Message`-compatible codegen layer (generated structs wrapping
  `upb::Message`) — sketched in `DESIGN.md` as a follow-up
- Per-type explicit accessor helpers (current API exposes generic
  `Message::get_repeated<T>` etc.; per-type `get_repeated_i32` could be
  added as thin wrappers if ergonomics demand)

## What "stable 0.1.0" requires

Before we drop the `-beta.N`:

1. CI observed green on Linux + macOS + Windows
2. Conformance suite green for proto2 + proto3 BINARY (JSON/text Skipped
   is OK to start)
3. 24h cumulative fuzz time across all targets with no findings
4. At least one downstream consumer (this is going to be
   `grpc-python-on-rust-tokio`) shipping against the beta
5. Repository URL fields populated
6. `SECURITY.md` published
