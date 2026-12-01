//! Passing `extern struct`s to and from C on WebAssembly (32-bit memory),
//! as clang's C rules there say:
//!
//! - a struct holding exactly one scalar, nested structs flattened, is
//!   that scalar, as an argument and as a result;
//! - any other argument is a `byval` copy, aligned as the struct is;
//! - any other result comes back through `sret`, a hidden pointer the
//!   caller passes first.
//!
//! Also here: how a `byval` copy is aligned on each target.

use inkwell::attributes::Attribute;
use inkwell::types::BasicTypeEnum;

use crate::check::{Enums, Structs, Type};

use super::c_abi::{Piece, scalars};
use super::c_calls::{Arg, CKind, CSig, Ret};
use super::lower::Lowerer;
use super::structs::layout;

/// The one scalar the extern struct `ty` holds, as the piece it travels
/// as; `None` for a struct of more than one, which goes through memory.
pub(super) fn single_scalar(ty: &Type, structs: &Structs, enums: &Enums) -> Option<Piece> {
    let mut all = Vec::new();
    scalars(ty, 0, (structs, enums, 4), &mut all);
    let [(_, scalar)] = all.as_slice() else {
        return None;
    };
    // Padding after the scalar makes it a struct of more than its bytes.
    let (size, _) = layout(ty, structs, enums, 4);
    let (own, _) = layout(scalar, structs, enums, 4);
    if size != own {
        return None;
    }
    Some(match scalar {
        Type::F32 => Piece::Float,
        Type::F64 => Piece::Double,
        _ => Piece::Int(u32::try_from(own * 8).expect("a scalar is 8 bytes at most")),
    })
}

impl<'ctx> Lowerer<'ctx> {
    /// The lowered signature of a C function taking `kinds` and returning
    /// `ret`, by clang's C rules for WebAssembly.
    pub(super) fn c_sig_wasm(&self, kinds: &[CKind], ret: &Type) -> CSig<'ctx> {
        let single = |ty: &Type| single_scalar(ty, &self.structs, &self.enums);
        let piece = |p: Piece| -> Vec<BasicTypeEnum<'ctx>> { vec![self.piece_type(p)] };
        let ret = match ret {
            Type::Unit => Ret::Void,
            Type::Struct(..) => match single(ret) {
                Some(p) => Ret::Split(ret.clone(), piece(p)),
                None => Ret::Memory(ret.clone()),
            },
            other => Ret::One(self.c_result_type(other), other.clone()),
        };
        let ptr: BasicTypeEnum = self.context.ptr_type(Default::default()).into();
        let args = kinds
            .iter()
            .map(|kind| match kind {
                CKind::Pointer => Arg::One(ptr, None),
                CKind::Value(ty @ Type::Struct(..)) => match single(ty) {
                    Some(p) => Arg::Split(ty.clone(), piece(p)),
                    None => Arg::ByVal(ty.clone()),
                },
                CKind::Value(ty) => Arg::One(self.c_result_type(ty), Some(ty.clone())),
            })
            .collect();
        self.c_sig_of(args, ret)
    }

    /// A `byval` copy's alignment: 8 bytes (`eight`), but the struct's own
    /// on 32-bit ARM (at least 4, as AAPCS places it) and on WebAssembly.
    pub(super) fn byval_align(&self, ty: &Type, eight: Attribute) -> Attribute {
        let least = match self.target.arch() {
            super::Arch::Arm => 4,
            super::Arch::Wasm32 => 1,
            super::Arch::X86_64 | super::Arch::Aarch64 => return eight,
        };
        let (_, align) = layout(ty, &self.structs, &self.enums, 4);
        let kind = Attribute::get_named_enum_kind_id("align");
        self.context
            .create_enum_attribute(kind, align.clamp(least, 8))
    }
}

#[cfg(test)]
mod tests {
    use super::{Piece, single_scalar};
    use crate::check::{Enums, Structs, Type};

    fn structs(defs: &[(&str, &[Type])]) -> Structs {
        defs.iter()
            .map(|(name, fields)| {
                let named = fields
                    .iter()
                    .enumerate()
                    .map(|(i, t)| (format!("f{i}"), t.clone()))
                    .collect();
                (name.to_string(), named)
            })
            .collect()
    }

    fn single(name: &str, defs: &[(&str, &[Type])]) -> Option<Piece> {
        let ty = Type::Struct(name.into(), Vec::new());
        single_scalar(&ty, &structs(defs), &Enums::new())
    }

    #[test]
    fn a_struct_of_one_scalar_travels_as_it() {
        assert_eq!(single("I", &[("I", &[Type::I32])]), Some(Piece::Int(32)));
        assert_eq!(single("B", &[("B", &[Type::U8])]), Some(Piece::Int(8)));
        assert_eq!(single("L", &[("L", &[Type::I64])]), Some(Piece::Int(64)));
        assert_eq!(single("F", &[("F", &[Type::F32])]), Some(Piece::Float));
        assert_eq!(single("D", &[("D", &[Type::F64])]), Some(Piece::Double));
        let inner = Type::Struct("In".into(), Vec::new());
        assert_eq!(
            single("Out", &[("Out", &[inner]), ("In", &[Type::F64])]),
            Some(Piece::Double)
        );
    }

    #[test]
    fn any_other_struct_goes_through_memory() {
        assert_eq!(single("P", &[("P", &[Type::I32, Type::I32])]), None);
        assert_eq!(single("V", &[("V", &[Type::F32, Type::F32])]), None);
        let inner = Type::Struct("In".into(), Vec::new());
        assert_eq!(
            single("Out", &[("Out", &[inner, Type::U8]), ("In", &[Type::I32])]),
            None
        );
    }
}
