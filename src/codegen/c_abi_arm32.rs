//! Passing `extern struct`s to and from C on 32-bit ARM Linux with hard
//! float, as AAPCS's VFP variant says and clang lowers it:
//!
//! - a homogeneous floating-point aggregate (1 to 4 scalars, all `f32` or
//!   all `f64`, nested structs flattened) is `[N x float]`/`[N x double]`,
//!   in consecutive VFP registers, as an argument and as a result;
//! - any other argument of up to 64 bytes is `[N x i32]` (`[N x i64]` when
//!   the struct is 8-byte aligned), in core registers and then on the
//!   stack; a bigger one is a `byval` copy, aligned as the struct is but to
//!   4 bytes at least;
//! - any other result of up to 4 bytes is the smallest integer holding it,
//!   in `r0`; a bigger one comes back through `sret`.

use inkwell::types::BasicTypeEnum;

use crate::check::{Enums, Structs, Type};

use super::c_abi::{Piece, scalars};
use super::c_calls::{Arg, CKind, CSig, Ret};
use super::lower::Lowerer;
use super::structs::layout;

/// The most bytes a struct argument is passed in registers or on the stack
/// as words, rather than as a `byval` copy.
const WORDS_MOST: u64 = 64;

/// How a struct travels on 32-bit ARM.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Arm32Passing {
    /// `[count x float]` or `[count x double]` in consecutive VFP registers.
    Floats(u32, Piece),
    /// `[count x i32]`, or `[count x i64]` when `wide`: an argument as words.
    Words { count: u32, wide: bool },
    /// The smallest integer of these bits (8, 16 or 32): a result in `r0`.
    Int(u32),
    /// A `byval` copy (argument), or `sret` (result).
    Memory,
}

/// How the extern struct `ty` is passed to C (`result` false) or returned
/// from it (`result` true) on 32-bit ARM, with floats in VFP registers
/// (`vfp`, hard float) or in core registers (Android's `softfp`, where a
/// struct of floats is words like any other).
pub(super) fn classify_arm32(
    ty: &Type,
    structs: &Structs,
    enums: &Enums,
    (result, vfp): (bool, bool),
) -> Arm32Passing {
    let (size, align) = layout(ty, structs, enums, 4);
    assert!(size > 0, "the checker refuses empty extern structs (E0437)");
    let mut all = Vec::new();
    scalars(ty, 0, (structs, enums, 4), &mut all);
    let floats = |t: &Type, width: u64| {
        all.len() <= 4 && all.iter().all(|(_, s)| s == t) && size == width * all.len() as u64
    };
    let count = u32::try_from(all.len()).expect("four at most");
    if vfp && floats(&Type::F32, 4) {
        return Arm32Passing::Floats(count, Piece::Float);
    }
    if vfp && floats(&Type::F64, 8) {
        return Arm32Passing::Floats(count, Piece::Double);
    }
    if result {
        return match size {
            1 => Arm32Passing::Int(8),
            2 => Arm32Passing::Int(16),
            3 | 4 => Arm32Passing::Int(32),
            _ => Arm32Passing::Memory,
        };
    }
    if size > WORDS_MOST {
        return Arm32Passing::Memory;
    }
    let wide = align > 4;
    let unit = if wide { 8 } else { 4 };
    let count = u32::try_from(size.div_ceil(unit)).expect("16 words at most");
    Arm32Passing::Words { count, wide }
}

impl<'ctx> Lowerer<'ctx> {
    /// A 32-bit ARM struct's one LLVM value.
    fn arm32_piece(&self, passing: Arm32Passing) -> Vec<BasicTypeEnum<'ctx>> {
        vec![match passing {
            Arm32Passing::Floats(n, piece) => match self.piece_type(piece) {
                BasicTypeEnum::FloatType(f) => f.array_type(n).into(),
                other => unreachable!("an FP aggregate is of floats, not {other:?}"),
            },
            Arm32Passing::Words { count, wide: false } => {
                self.context.i32_type().array_type(count).into()
            }
            Arm32Passing::Words { count, wide: true } => {
                self.context.i64_type().array_type(count).into()
            }
            Arm32Passing::Int(8) => self.context.i8_type().into(),
            Arm32Passing::Int(16) => self.context.i16_type().into(),
            Arm32Passing::Int(_) => self.context.i32_type().into(),
            Arm32Passing::Memory => unreachable!("a struct in memory has no registers"),
        }]
    }

    /// The lowered signature of a C function taking `kinds` and returning
    /// `ret`, by AAPCS's VFP variant on 32-bit ARM.
    pub(super) fn c_sig_arm32(&self, kinds: &[CKind], ret: &Type) -> CSig<'ctx> {
        // Android's `armeabi-v7a` passes floats in core registers.
        let vfp = !self.target.is_android();
        let classified =
            |ty: &Type, result| classify_arm32(ty, &self.structs, &self.enums, (result, vfp));
        let ret = match ret {
            Type::Unit => Ret::Void,
            Type::Struct(..) => match classified(ret, true) {
                Arm32Passing::Memory => Ret::Memory(ret.clone()),
                regs => Ret::Split(ret.clone(), self.arm32_piece(regs)),
            },
            other => Ret::One(self.c_result_type(other), other.clone()),
        };
        let ptr: BasicTypeEnum = self.context.ptr_type(Default::default()).into();
        let args = kinds
            .iter()
            .map(|kind| match kind {
                CKind::Pointer => Arg::One(ptr, None),
                CKind::Value(ty @ Type::Struct(..)) => match classified(ty, false) {
                    Arm32Passing::Memory => Arg::ByVal(ty.clone()),
                    regs => Arg::Split(ty.clone(), self.arm32_piece(regs)),
                },
                CKind::Value(ty) => Arg::One(self.c_result_type(ty), Some(ty.clone())),
            })
            .collect();
        self.c_sig_of(args, ret)
    }
}

#[cfg(test)]
mod tests {
    use super::{Arm32Passing, Piece, classify_arm32};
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

    fn pass(name: &str, defs: &[(&str, &[Type])], result: bool) -> Arm32Passing {
        let ty = Type::Struct(name.into(), Vec::new());
        classify_arm32(&ty, &structs(defs), &Enums::new(), (result, true))
    }

    use Arm32Passing::{Floats, Int, Memory, Words};
    use Type::{F32, F64, I32, I64, U8};

    #[test]
    fn float_aggregates_go_in_vfp_registers_both_ways() {
        for result in [false, true] {
            assert_eq!(
                pass("V2", &[("V2", &[F32, F32])], result),
                Floats(2, Piece::Float)
            );
            assert_eq!(
                pass("D4", &[("D4", &[F64, F64, F64, F64])], result),
                Floats(4, Piece::Double)
            );
        }
        assert_eq!(
            pass("F5", &[("F5", &[F32, F32, F32, F32, F32])], false),
            Words {
                count: 5,
                wide: false
            }
        );
    }

    #[test]
    fn other_arguments_go_as_words_up_to_64_bytes() {
        assert_eq!(
            pass("C", &[("C", &[U8, U8, U8])], false),
            Words {
                count: 1,
                wide: false
            }
        );
        assert_eq!(
            pass("P", &[("P", &[I32, I32, I32])], false),
            Words {
                count: 3,
                wide: false
            }
        );
        assert_eq!(
            pass("W", &[("W", &[I64, I32])], false),
            Words {
                count: 2,
                wide: true
            }
        );
        let big: Vec<Type> = vec![I64; 9];
        assert_eq!(pass("B", &[("B", &big)], false), Memory);
    }

    #[test]
    fn other_results_come_back_in_r0_up_to_4_bytes() {
        assert_eq!(pass("C", &[("C", &[U8])], true), Int(8));
        assert_eq!(pass("S", &[("S", &[U8, U8])], true), Int(16));
        assert_eq!(pass("R", &[("R", &[U8, U8, U8, U8])], true), Int(32));
        assert_eq!(pass("P", &[("P", &[I32, I32])], true), Memory);
    }

    #[test]
    fn under_softfp_floats_are_words_and_bigger_results_sret() {
        let soft = |name: &str, defs: &[(&str, &[Type])], result: bool| {
            let ty = Type::Struct(name.into(), Vec::new());
            classify_arm32(&ty, &structs(defs), &Enums::new(), (result, false))
        };
        assert_eq!(
            soft("V2", &[("V2", &[F32, F32])], false),
            Words {
                count: 2,
                wide: false
            }
        );
        assert_eq!(
            soft("D1", &[("D1", &[F64])], false),
            Words {
                count: 1,
                wide: true
            }
        );
        assert_eq!(soft("F1", &[("F1", &[F32])], true), Int(32));
        assert_eq!(soft("V2", &[("V2", &[F32, F32])], true), Memory);
    }
}
