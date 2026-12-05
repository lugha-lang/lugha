//! Static assertions in the header `build --shared` writes: each extern
//! struct's size, alignment and field offsets, and each C integer type's
//! width, on the target the library was built for. C compiled with the
//! header for another target, or by a compiler laying a struct out
//! otherwise, stops at compile time instead of reading the wrong bytes.

use crate::check::CIntKind;
use crate::codegen::{CLayout, Target};

/// What the header ends with when it asserts anything.
pub(super) const END: &str = "#undef LUGHA_LAYOUT\n#undef LUGHA_ALIGNOF\n";

/// `LUGHA_LAYOUT` and `LUGHA_ALIGNOF` for C11 and C++11, naming `stem.h`
/// and `target`; nothing for an older compiler, which has neither form.
/// MSVC's C++ says which standard it follows in `_MSVC_LANG`: its
/// `__cplusplus` stays at C++98's unless asked otherwise.
pub(super) fn macros(stem: &str, target: Target) -> String {
    let message = format!(
        "\"{stem}.h was written for {}: \" what \" is laid out differently here\"",
        target.triple()
    );
    format!(
        "/* Each layout below is the library's: a C compiler laying one out otherwise stops here. */\n\
         #if defined(__cplusplus) && (__cplusplus >= 201103L || (defined(_MSVC_LANG) && _MSVC_LANG >= 201103L))\n\
         #define LUGHA_LAYOUT(ok, what) static_assert(ok, {message})\n\
         #define LUGHA_ALIGNOF(t) alignof(t)\n\
         #elif defined(__STDC_VERSION__) && __STDC_VERSION__ >= 201112L\n\
         #define LUGHA_LAYOUT(ok, what) _Static_assert(ok, {message})\n\
         #define LUGHA_ALIGNOF(t) _Alignof(t)\n\
         #else\n\
         #define LUGHA_LAYOUT(ok, what)\n\
         #endif\n"
    )
}

/// Struct `name`'s size and alignment, then each field's offset.
pub(super) fn struct_asserts(name: &str, layout: &CLayout) -> String {
    let mut out = format!(
        "LUGHA_LAYOUT(sizeof({name}) == {} && LUGHA_ALIGNOF({name}) == {}, \"{name}\");\n",
        layout.size, layout.align
    );
    for (field, at) in &layout.fields {
        out.push_str(&format!(
            "LUGHA_LAYOUT(offsetof({name}, {field}) == {at}, \"{name}.{field}\");\n"
        ));
    }
    out
}

/// Each of `kinds`' width on `target`, by C's name.
pub(super) fn int_asserts(kinds: &[CIntKind], target: Target) -> String {
    let widths = (
        target.c_long_bytes(),
        u8::try_from(target.pointer_bytes()).expect("4 or 8"),
    );
    kinds
        .iter()
        .map(|k| {
            let name = k.c_name();
            format!(
                "LUGHA_LAYOUT(sizeof({name}) == {}, \"{name}\");\n",
                k.bytes(widths)
            )
        })
        .collect()
}

#[cfg(test)]
#[path = "c_header_asserts_tests.rs"]
mod tests;
