//! C's own integer types, written only where Lugha meets C: `c_long`,
//! `c_ulong`, `c_size`, `c_ssize`, `c_intptr` and `c_uintptr`. Each has
//! C's width on the target (codegen settles it), and Lugha code sees it as
//! its fixed `i64` or `u64`: an expression's type is never one of these.
//! They live only in what codegen reads at the boundary: the written
//! types' table (`Checked::annotations`) and extern structs' fields.

use super::{Checker, Type, errors};
use crate::ast::TypeKind;
use crate::span::Span;

/// Which of C's integer types.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CIntKind {
    /// `long`: 4 bytes on 32-bit targets and on Windows, else 8.
    Long,
    /// `unsigned long`, as `long`.
    ULong,
    /// `size_t`: a pointer's size.
    Size,
    /// `ssize_t`: a pointer's size.
    SSize,
    /// `intptr_t`: a pointer's size.
    IntPtr,
    /// `uintptr_t`: a pointer's size.
    UIntPtr,
}

/// A C integer type and its width on the target in bytes, 0 until codegen
/// settles it for one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CInt {
    pub kind: CIntKind,
    pub bytes: u8,
}

impl CIntKind {
    /// Every kind, in the order written in docs.
    pub const ALL: [CIntKind; 6] = [
        CIntKind::Long,
        CIntKind::ULong,
        CIntKind::Size,
        CIntKind::SSize,
        CIntKind::IntPtr,
        CIntKind::UIntPtr,
    ];

    /// The kind a Lugha type name names, `None` for any other name.
    pub fn named(name: &str) -> Option<CIntKind> {
        CIntKind::ALL.into_iter().find(|k| k.name() == name)
    }

    /// Its Lugha name, `c_long`.
    pub fn name(self) -> &'static str {
        match self {
            CIntKind::Long => "c_long",
            CIntKind::ULong => "c_ulong",
            CIntKind::Size => "c_size",
            CIntKind::SSize => "c_ssize",
            CIntKind::IntPtr => "c_intptr",
            CIntKind::UIntPtr => "c_uintptr",
        }
    }

    /// C's own name, as a header writes it. `ssize_t` is `ptrdiff_t`:
    /// standard C, the same width, where MSVC has no `ssize_t`.
    pub fn c_name(self) -> &'static str {
        match self {
            CIntKind::Long => "long",
            CIntKind::ULong => "unsigned long",
            CIntKind::Size => "size_t",
            CIntKind::SSize => "ptrdiff_t",
            CIntKind::IntPtr => "intptr_t",
            CIntKind::UIntPtr => "uintptr_t",
        }
    }

    /// C's own name in messages: `long`, `size_t`, `ssize_t`.
    pub fn shown(self) -> &'static str {
        match self {
            CIntKind::SSize => "ssize_t",
            other => other.c_name(),
        }
    }

    /// Whether it is signed: a value from C is sign-extended, else
    /// zero-extended.
    pub fn signed(self) -> bool {
        matches!(self, CIntKind::Long | CIntKind::SSize | CIntKind::IntPtr)
    }

    /// What Lugha code sees: `u64` for the unsigned `long` and pointer,
    /// else `i64`. `size_t` is `i64`, Lugha's type of lengths.
    pub fn lugha(self) -> Type {
        match self {
            CIntKind::ULong | CIntKind::UIntPtr => Type::U64,
            _ => Type::I64,
        }
    }

    /// Its width in bytes on a target whose `long` and pointers are these
    /// sizes.
    pub fn bytes(self, (long, pointer): (u8, u8)) -> u8 {
        match self {
            CIntKind::Long | CIntKind::ULong => long,
            _ => pointer,
        }
    }
}

/// What Lugha code sees of a view's element `ty`: a C integer type as
/// `i64` or `u64`, anything else as itself.
pub(super) fn seen(ty: &Type) -> Type {
    match ty {
        Type::CInt(c) => c.kind.lugha(),
        other => other.clone(),
    }
}

impl Checker {
    /// The C integer type `name` names here: one of the six, unless a module
    /// declares a type of that name.
    pub(super) fn c_int_named(&self, name: &str) -> Option<CIntKind> {
        CIntKind::named(name).filter(|_| self.named_type(&self.key(name)).is_none())
    }

    /// The written C integer type `kind` at `span`: allowed where Lugha
    /// meets C (`c_boundary`), recorded there as itself; elsewhere E0488.
    /// What Lugha code sees either way.
    pub(super) fn c_int_written(&mut self, kind: CIntKind, span: Span) -> Type {
        let recorded = if self.c_boundary {
            Type::CInt(CInt { kind, bytes: 0 })
        } else {
            self.report(errors::c_int_outside(kind, span));
            kind.lugha()
        };
        self.annotations.insert(span, recorded);
        kind.lugha()
    }

    /// The element of a written `View<…>` or `MutView<…>`: C's integer type
    /// as itself, so the view has C's width, recorded at `span`; `None` for
    /// any other written type.
    pub(super) fn c_int_element(&mut self, ty: &crate::ast::Type) -> Option<Type> {
        let TypeKind::Named(name) = &ty.kind else {
            return None;
        };
        let kind = self.c_int_named(name)?;
        let element = Type::CInt(CInt { kind, bytes: 0 });
        self.annotations.insert(ty.span, element.clone());
        Some(element)
    }

    /// C's own integer type written at `span`, as recorded there; `None`
    /// for any other written type.
    pub(super) fn c_written(&self, span: Span) -> Option<Type> {
        match self.annotations.get(&span) {
            Some(Type::CInt(c)) => Some(Type::CInt(*c)),
            _ => None,
        }
    }

    /// Resolves with C's integer types allowed (`on`) or not, as
    /// `with`; the setting before comes back after.
    pub(super) fn at_c_boundary<T>(&mut self, on: bool, with: impl FnOnce(&mut Checker) -> T) -> T {
        let outer = std::mem::replace(&mut self.c_boundary, on);
        let result = with(self);
        self.c_boundary = outer;
        result
    }
}

#[cfg(test)]
mod tests {
    use super::{CIntKind, Type};

    #[test]
    fn each_kind_has_its_names_signedness_and_lugha_type() {
        let table = [
            (CIntKind::Long, "c_long", "long", true, Type::I64),
            (
                CIntKind::ULong,
                "c_ulong",
                "unsigned long",
                false,
                Type::U64,
            ),
            (CIntKind::Size, "c_size", "size_t", false, Type::I64),
            (CIntKind::SSize, "c_ssize", "ptrdiff_t", true, Type::I64),
            (CIntKind::IntPtr, "c_intptr", "intptr_t", true, Type::I64),
            (
                CIntKind::UIntPtr,
                "c_uintptr",
                "uintptr_t",
                false,
                Type::U64,
            ),
        ];
        for (kind, name, c, signed, lugha) in table {
            assert_eq!(CIntKind::named(name), Some(kind));
            assert_eq!((kind.name(), kind.c_name()), (name, c));
            assert_eq!((kind.signed(), kind.lugha()), (signed, lugha));
        }
        assert_eq!(CIntKind::named("c_int"), None);
        assert_eq!(CIntKind::SSize.shown(), "ssize_t");
    }

    #[test]
    fn long_follows_long_and_the_rest_follow_pointers() {
        let windows = (4, 8);
        assert_eq!(CIntKind::Long.bytes(windows), 4);
        assert_eq!(CIntKind::Size.bytes(windows), 8);
        assert_eq!(CIntKind::UIntPtr.bytes((4, 4)), 4);
    }

    use crate::check::test_util::{errors, ok};

    const DECLS: &str = "extern struct Mixed { a: c_long, n: c_size }\n\
                         extern fun strlen(s: string): c_size;\n\
                         extern fun labs(x: c_long): c_long;\n\
                         extern fun measure(out n: c_size, mut io: c_long, ptr p: c_ulong);\n\
                         extern fun each(cb: direct fun(c_size): c_long): c_intptr;\n\
                         extern fun twice(n: c_ssize): c_uintptr = 1;\n";

    #[test]
    fn where_lugha_meets_c_they_are_written_and_lugha_sees_i64_and_u64() {
        let src = format!(
            "{DECLS}fun main() {{\n\
             let n: i64 = strlen(\"a\") + labs(-1);\n\
             let m = Mixed {{ a: 1, n: 2 }};\n\
             let total: i64 = m.a + m.n;\n\
             let big: u64 = twice(3);\n\
             let e: i64 = each(fun(k: i64): i64 = k);\n\
             }}"
        );
        let checked = ok(&src);
        let written = checked
            .annotations
            .values()
            .filter(|t| matches!(t, Type::CInt(_)))
            .count();
        // Each of the thirteen written in the declarations above, and the
        // prelude's `$Bytes` length.
        assert_eq!(written, 14);
        let fields = &checked.structs["Mixed"];
        assert!(matches!(fields[0].1, Type::CInt(_)), "{fields:?}");
    }

    #[test]
    fn anywhere_else_they_are_e0488() {
        for (src, at) in [
            ("fun main() { let a: c_long = 1; }", "c_long"),
            ("struct P { n: c_size }\nfun main() {}", "c_size"),
            ("fun f(x: c_ulong): u64 = x;\nfun main() {}", "c_ulong"),
            ("extern fun f(xs: c_long[]);\nfun main() {}", "c_long"),
            ("extern fun f(): Option<c_size>;\nfun main() {}", "c_size"),
            ("fun main() { let m: Map<c_long, i64> = Map {}; }", "c_long"),
        ] {
            assert!(
                errors(src).contains(&("E0488", at)),
                "{src}: {:?}",
                errors(src)
            );
        }
    }

    #[test]
    fn a_view_holds_them_and_lugha_reads_i64_and_u64() {
        ok("fun main() {\n\
            let n: i64 = CPtr.null.view(0, fun(v: View<c_size>): i64 = v[0]);\n\
            let all: u64[] = CPtr.null.view(0, fun(v: View<c_uintptr>): u64[] = v.to_array());\n\
            let total: i64 = CPtr.null.view(0, fun(v: View<c_long>): i64 { let mut t = 0; for x of v { t = t + x; } t });\n\
            }");
        ok(
            "fun bump(v: MutView<c_ulong>) { v[0] = v[0] + 1; v.copy_from([1, 2]); }\nfun main() {}",
        );
        ok("extern fun each(cb: direct fun(View<c_size>)): i32;\nfun main() {}");
        let checked = ok("fun first(v: View<c_ssize>): i64 = v[0];\nfun main() {}");
        let kept = checked
            .annotations
            .values()
            .any(|t| matches!(t, Type::View(false, e) if matches!(**e, Type::CInt(_))));
        assert!(kept, "the view keeps C's type, for its width");
    }

    #[test]
    fn a_type_of_the_same_name_is_the_programs_own() {
        ok("struct c_long { v: i64 }\nfun main() { let x = c_long { v: 1 }; let y: c_long = x; }");
    }
}
