//! `FieldType` and the reflection-style [`Value`] enum.
//!
//! These types power the **untyped** field access path. The typed path
//! (e.g. `Message::get_string`) skips through them entirely and operates
//! on raw scalars for speed; the reflection path materialises a `Value`
//! so a generic caller can dispatch on the runtime type.

use crate::sys;

/// What kind of value a field holds. Mirrors `upb_CType` but lives in
/// the safe surface so callers don't depend on the bindgen-generated
/// enum name or repr.
///
/// `FieldType` is intentionally **not** isomorphic to descriptor.proto's
/// `FieldDescriptorProto::Type` — e.g. `sint32`, `sfixed32` and `int32`
/// all collapse to [`FieldType::Int32`] here. Use the underlying
/// [`crate::FieldDef`] if you need the on-wire encoding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FieldType {
    Bool,
    Int32,
    Int64,
    UInt32,
    UInt64,
    Float,
    Double,
    String,
    Bytes,
    Message,
    Enum,
}

impl FieldType {
    /// Translate from `sys::upb_CType` (bindgen) into the safe mirror.
    /// `pub(crate)` because raw upb types aren't part of our surface.
    pub(crate) fn from_ctype(ctype: sys::upb_CType) -> Self {
        match ctype {
            sys::upb_CType::kUpb_CType_Bool => Self::Bool,
            sys::upb_CType::kUpb_CType_Int32 => Self::Int32,
            sys::upb_CType::kUpb_CType_Int64 => Self::Int64,
            sys::upb_CType::kUpb_CType_UInt32 => Self::UInt32,
            sys::upb_CType::kUpb_CType_UInt64 => Self::UInt64,
            sys::upb_CType::kUpb_CType_Float => Self::Float,
            sys::upb_CType::kUpb_CType_Double => Self::Double,
            sys::upb_CType::kUpb_CType_String => Self::String,
            sys::upb_CType::kUpb_CType_Bytes => Self::Bytes,
            sys::upb_CType::kUpb_CType_Message => Self::Message,
            sys::upb_CType::kUpb_CType_Enum => Self::Enum,
        }
    }
}

/// An owned (typed) field value returned by the reflection-style
/// accessors.
///
/// String/Bytes variants **borrow** from the source message's arena;
/// dropping the arena while a `Value::String` is held is prevented by
/// the `'a` lifetime. The `Message` variant *owns* its own arc-bumped
/// arena handle (sub-messages live in the same arena as their parent;
/// the `Arc` keeps that arena alive independently).
///
/// Note: the `Value::Message`, `Value::String`, `Value::Bytes` paths
/// will become fully constructible in the next phase once the message
/// accessors are wired up. The enum is defined now so the [`crate::Error`]
/// `FieldTypeMismatch` payload can name the variants today.
pub enum Value<'a> {
    Bool(bool),
    Int32(i32),
    Int64(i64),
    UInt32(u32),
    UInt64(u64),
    Float(f32),
    Double(f64),
    /// Borrowed from a message's arena.
    String(&'a str),
    /// Borrowed from a message's arena.
    Bytes(&'a [u8]),
    /// Sub-message — owns its own handle so the caller can keep it
    /// after the parent goes out of scope (the underlying arena is
    /// reference-counted via `Arc<Arena>`).
    Message(crate::Message),
    /// Enum value — upb stores enums as i32 on the wire.
    Enum(i32),
}

impl<'a> Value<'a> {
    /// What [`FieldType`] this value represents. Used by the safe
    /// reflection accessors to surface a `FieldTypeMismatch` error when
    /// the caller hands in the wrong variant.
    pub fn field_type(&self) -> FieldType {
        match self {
            Value::Bool(_) => FieldType::Bool,
            Value::Int32(_) => FieldType::Int32,
            Value::Int64(_) => FieldType::Int64,
            Value::UInt32(_) => FieldType::UInt32,
            Value::UInt64(_) => FieldType::UInt64,
            Value::Float(_) => FieldType::Float,
            Value::Double(_) => FieldType::Double,
            Value::String(_) => FieldType::String,
            Value::Bytes(_) => FieldType::Bytes,
            Value::Message(_) => FieldType::Message,
            Value::Enum(_) => FieldType::Enum,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn value_field_type_matches_variant() {
        assert_eq!(Value::Bool(true).field_type(), FieldType::Bool);
        assert_eq!(Value::Int32(1).field_type(), FieldType::Int32);
        assert_eq!(Value::Int64(1).field_type(), FieldType::Int64);
        assert_eq!(Value::UInt32(1).field_type(), FieldType::UInt32);
        assert_eq!(Value::UInt64(1).field_type(), FieldType::UInt64);
        assert_eq!(Value::Float(1.0).field_type(), FieldType::Float);
        assert_eq!(Value::Double(1.0).field_type(), FieldType::Double);
        assert_eq!(Value::String("x").field_type(), FieldType::String);
        assert_eq!(Value::Bytes(b"x").field_type(), FieldType::Bytes);
        assert_eq!(Value::Enum(7).field_type(), FieldType::Enum);
    }

    #[test]
    fn ctype_round_trip() {
        // Every upb_CType discriminant maps to a unique FieldType
        // variant. Catches accidental copy-paste in `from_ctype`.
        let cases = [
            (sys::upb_CType::kUpb_CType_Bool, FieldType::Bool),
            (sys::upb_CType::kUpb_CType_Int32, FieldType::Int32),
            (sys::upb_CType::kUpb_CType_Int64, FieldType::Int64),
            (sys::upb_CType::kUpb_CType_UInt32, FieldType::UInt32),
            (sys::upb_CType::kUpb_CType_UInt64, FieldType::UInt64),
            (sys::upb_CType::kUpb_CType_Float, FieldType::Float),
            (sys::upb_CType::kUpb_CType_Double, FieldType::Double),
            (sys::upb_CType::kUpb_CType_String, FieldType::String),
            (sys::upb_CType::kUpb_CType_Bytes, FieldType::Bytes),
            (sys::upb_CType::kUpb_CType_Message, FieldType::Message),
            (sys::upb_CType::kUpb_CType_Enum, FieldType::Enum),
        ];
        for (ct, expect) in cases {
            assert_eq!(FieldType::from_ctype(ct), expect);
        }
    }
}
