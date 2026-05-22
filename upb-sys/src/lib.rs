//! Raw FFI bindings for **upb**, Google's small/fast table-driven
//! protobuf C runtime.
//!
//! This crate is the unsafe FFI surface plus the vendored C sources
//! that get compiled into a static `libupb.a` by `build.rs`. The safe
//! Rust wrappers live in the sibling `upb` crate — most users should
//! depend on that, not directly on `upb-sys`.
//!
//! Direct dependents of this crate exist for two reasons:
//!
//! 1. Building a different safe abstraction than the one shipped in
//!    `upb`.
//! 2. Calling a tiny subset of upb FFI directly without paying for the
//!    wrapper layer.
//!
//! All items below are bindgen-generated. The file is included verbatim
//! from `$OUT_DIR/sys.rs` produced by `build.rs`.

// Bindgen output is generated, so several lints don't apply:
//
// - `dead_code` / `non_camel_case_types` / `non_snake_case` /
//   `non_upper_case_globals` — bindgen mirrors C names verbatim and
//   re-exports symbols whether they're called from Rust or not.
// - `unsafe_op_in_unsafe_fn` — bindgen's `__IncompleteArrayField`
//   helpers call raw-pointer fns inside an `unsafe fn` without inner
//   `unsafe` blocks; Rust 2024 lints that.
// - `clippy::enum_variant_names` — upb's bindgen-generated enums (e.g.
//   `upb_Label::kUpb_Label_*`) all share a prefix matching their type
//   name. We can't restyle upstream's enum naming; silence here.
// - `clippy::missing_safety_doc` — bindgen's `__IncompleteArrayField`
//   helpers (`as_slice`, `as_mut_slice`) are `pub unsafe fn` without a
//   `# Safety` doc comment. When the FFI lived in a private `mod sys`
//   inside `upb` the lint stayed quiet (it only flags `pub` items at
//   crate scope); once promoted to its own crate the same items are
//   public and clippy complains. The contract is "these helpers are
//   unsafe for the same reasons every raw FFI item in this crate is
//   unsafe — see the crate-level docs."
#![allow(
    dead_code,
    non_camel_case_types,
    non_snake_case,
    non_upper_case_globals,
    unsafe_op_in_unsafe_fn,
    clippy::enum_variant_names,
    clippy::missing_safety_doc
)]
#![doc(html_root_url = "https://docs.rs/upb-sys/0.0.1")]

include!(concat!(env!("OUT_DIR"), "/sys.rs"));
