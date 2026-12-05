//! The layout assertions a shared library's header states.

use super::{END, int_asserts, macros, struct_asserts};
use crate::check::CIntKind;
use crate::codegen::{CLayout, Target};

fn span(size: u64, align: u64, end: u64) -> CLayout {
    CLayout {
        size,
        align,
        fields: vec![("start".into(), 0), ("end".into(), end)],
    }
}

#[test]
fn the_macros_name_the_header_and_its_target() {
    let text = macros("lib", Target::X86_64Linux);
    assert!(text.contains(
        "#define LUGHA_LAYOUT(ok, what) _Static_assert(ok, \"lib.h was written for x86_64-unknown-linux-gnu: \" what \" is laid out differently here\")"
    ), "{text}");
    assert!(
        text.contains("static_assert(ok, \"lib.h was written for"),
        "{text}"
    );
    assert!(
        text.contains("#define LUGHA_ALIGNOF(t) _Alignof(t)"),
        "{text}"
    );
    assert!(
        text.contains("#define LUGHA_ALIGNOF(t) alignof(t)"),
        "{text}"
    );
    assert!(
        text.contains("#else\n#define LUGHA_LAYOUT(ok, what)\n#endif"),
        "{text}"
    );
    assert_eq!(END, "#undef LUGHA_LAYOUT\n#undef LUGHA_ALIGNOF\n");
}

#[test]
fn a_struct_states_its_size_alignment_and_each_offset() {
    assert_eq!(
        struct_asserts("Span", &span(16, 8, 8)),
        "LUGHA_LAYOUT(sizeof(Span) == 16 && LUGHA_ALIGNOF(Span) == 8, \"Span\");\n\
         LUGHA_LAYOUT(offsetof(Span, start) == 0, \"Span.start\");\n\
         LUGHA_LAYOUT(offsetof(Span, end) == 8, \"Span.end\");\n"
    );
    assert!(struct_asserts("Span", &span(8, 4, 4)).contains("offsetof(Span, end) == 4"));
}

#[test]
fn c_integer_widths_follow_the_target() {
    let kinds = [CIntKind::Long, CIntKind::Size];
    assert_eq!(
        int_asserts(&kinds, Target::X86_64Linux),
        "LUGHA_LAYOUT(sizeof(long) == 8, \"long\");\nLUGHA_LAYOUT(sizeof(size_t) == 8, \"size_t\");\n"
    );
    assert_eq!(
        int_asserts(&kinds, Target::X86_64Windows),
        "LUGHA_LAYOUT(sizeof(long) == 4, \"long\");\nLUGHA_LAYOUT(sizeof(size_t) == 8, \"size_t\");\n"
    );
    assert!(int_asserts(&kinds, Target::Armv7Linux).contains("sizeof(size_t) == 4"));
    assert_eq!(int_asserts(&[], Target::X86_64Linux), "");
}
