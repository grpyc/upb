//! Crate-wide error type and `Result` alias.
//!
//! Every fallible upb operation maps its underlying status code into a
//! variant of [`Error`]. Raw bindgen enums (`sys::upb_DecodeStatus`,
//! `sys::upb_EncodeStatus`) are intentionally **not** part of the
//! public surface — callers see the safe [`DecodeStatus`] /
//! [`EncodeStatus`] mirrors instead so that upstream enum tweaks don't
//! ripple into downstream code.

use crate::sys;
use crate::value::FieldType;

/// Crate-wide `Result` alias. Equivalent to `std::result::Result<T, upb::Error>`.
pub type Result<T> = std::result::Result<T, Error>;

/// Safe mirror of `upb_DecodeStatus`.
///
/// We re-emit the values here so callers can `match` against them
/// without ever touching the bindgen-generated FFI enum (whose name and
/// repr can change between upb releases). Discriminants are kept stable
/// at the wire-format level by upb itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DecodeStatus {
    /// Wire format was structurally corrupt.
    Malformed,
    /// Arena allocation failed during decode.
    OutOfMemory,
    /// A string field carried invalid UTF-8.
    BadUtf8,
    /// Decode exceeded the configured max recursion depth.
    MaxDepthExceeded,
    /// `CheckRequired` was set and a required field was absent.
    MissingRequired,
    /// `ExperimentalAllowUnlinked` was not set but an unlinked
    /// sub-message field was encountered.
    UnlinkedSubMessage,
    /// upb returned a status code that this crate doesn't recognise
    /// (newer upstream). The raw discriminant is preserved so callers
    /// can log it.
    Unknown(u32),
}

/// Safe mirror of `upb_EncodeStatus`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EncodeStatus {
    /// Arena allocation failed during encode.
    OutOfMemory,
    /// Encode exceeded the configured max recursion depth.
    MaxDepthExceeded,
    /// `CheckRequired` was set and a required field was absent.
    MissingRequired,
    /// upb returned a status code that this crate doesn't recognise.
    Unknown(u32),
}

/// Public error type for every fallible upb operation.
///
/// `thiserror::Error` derives `Display`/`std::error::Error` so this
/// integrates with `?` and `Box<dyn std::error::Error>` out of the box.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Wire-format decode failed. Carries the safe status mirror.
    #[error("decode failed: {0:?}")]
    Decode(DecodeStatus),

    /// Wire-format encode failed. Carries the safe status mirror.
    #[error("encode failed: {0:?}")]
    Encode(EncodeStatus),

    /// `DefPool::add_serialized_file` rejected the bytes. The detail
    /// string is upb's own error message (`upb_Status::msg`).
    #[error("pool add failed: {detail}")]
    PoolAdd {
        /// upb's diagnostic from the failing `upb_Status`.
        detail: String,
    },

    /// Reflection lookup for `name` returned no field.
    #[error("field not found: {name}")]
    FieldNotFound {
        /// Field name as it was passed in.
        name: String,
    },

    /// Caller asked for a type that doesn't match the field's declared
    /// type (e.g. `get_string` on an `int32` field).
    #[error("type mismatch on {name}: want {want:?}, got {got:?}")]
    FieldTypeMismatch {
        /// Field name as it appears in the schema.
        name: String,
        /// Type the caller asked for.
        want: FieldType,
        /// Type the field actually has.
        got: FieldType,
    },

    /// upb returned a null/invalid descriptor pointer where we expected
    /// a live one. Indicates pool corruption — not normally reachable
    /// through the safe API.
    #[error("descriptor pool corruption")]
    InvalidDescriptor,
}

impl From<sys::upb_DecodeStatus> for DecodeStatus {
    fn from(value: sys::upb_DecodeStatus) -> Self {
        match value {
            sys::upb_DecodeStatus::kUpb_DecodeStatus_Malformed => Self::Malformed,
            sys::upb_DecodeStatus::kUpb_DecodeStatus_OutOfMemory => Self::OutOfMemory,
            sys::upb_DecodeStatus::kUpb_DecodeStatus_BadUtf8 => Self::BadUtf8,
            sys::upb_DecodeStatus::kUpb_DecodeStatus_MaxDepthExceeded => Self::MaxDepthExceeded,
            sys::upb_DecodeStatus::kUpb_DecodeStatus_MissingRequired => Self::MissingRequired,
            sys::upb_DecodeStatus::kUpb_DecodeStatus_UnlinkedSubMessage => Self::UnlinkedSubMessage,
            // `kUpb_DecodeStatus_Ok` shouldn't ever be wrapped in an
            // `Err`; if it is we treat it as Unknown(0) rather than
            // crashing on a debug assert in production.
            other => Self::Unknown(other as u32),
        }
    }
}

impl From<sys::upb_EncodeStatus> for EncodeStatus {
    fn from(value: sys::upb_EncodeStatus) -> Self {
        match value {
            sys::upb_EncodeStatus::kUpb_EncodeStatus_OutOfMemory => Self::OutOfMemory,
            sys::upb_EncodeStatus::kUpb_EncodeStatus_MaxDepthExceeded => Self::MaxDepthExceeded,
            sys::upb_EncodeStatus::kUpb_EncodeStatus_MissingRequired => Self::MissingRequired,
            other => Self::Unknown(other as u32),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_status_mapping_is_total() {
        // Round-trip every non-OK variant through `From`. New upstream
        // additions show up as `Unknown(n)`; that's the contract.
        assert_eq!(
            DecodeStatus::from(sys::upb_DecodeStatus::kUpb_DecodeStatus_Malformed),
            DecodeStatus::Malformed
        );
        assert_eq!(
            DecodeStatus::from(sys::upb_DecodeStatus::kUpb_DecodeStatus_OutOfMemory),
            DecodeStatus::OutOfMemory
        );
        assert_eq!(
            DecodeStatus::from(sys::upb_DecodeStatus::kUpb_DecodeStatus_BadUtf8),
            DecodeStatus::BadUtf8
        );
        assert_eq!(
            DecodeStatus::from(sys::upb_DecodeStatus::kUpb_DecodeStatus_MaxDepthExceeded),
            DecodeStatus::MaxDepthExceeded
        );
        assert_eq!(
            DecodeStatus::from(sys::upb_DecodeStatus::kUpb_DecodeStatus_MissingRequired),
            DecodeStatus::MissingRequired
        );
        assert_eq!(
            DecodeStatus::from(sys::upb_DecodeStatus::kUpb_DecodeStatus_UnlinkedSubMessage),
            DecodeStatus::UnlinkedSubMessage
        );
    }

    #[test]
    fn encode_status_mapping_is_total() {
        assert_eq!(
            EncodeStatus::from(sys::upb_EncodeStatus::kUpb_EncodeStatus_OutOfMemory),
            EncodeStatus::OutOfMemory
        );
        assert_eq!(
            EncodeStatus::from(sys::upb_EncodeStatus::kUpb_EncodeStatus_MaxDepthExceeded),
            EncodeStatus::MaxDepthExceeded
        );
        assert_eq!(
            EncodeStatus::from(sys::upb_EncodeStatus::kUpb_EncodeStatus_MissingRequired),
            EncodeStatus::MissingRequired
        );
    }

    #[test]
    fn error_display_includes_variant_payload() {
        // Smoke-test thiserror's generated Display. Catches accidental
        // breakage if the format strings get renamed in the macro.
        let e = Error::FieldNotFound {
            name: "foo".to_string(),
        };
        assert_eq!(e.to_string(), "field not found: foo");

        let e = Error::Decode(DecodeStatus::Malformed);
        assert_eq!(e.to_string(), "decode failed: Malformed");
    }
}
