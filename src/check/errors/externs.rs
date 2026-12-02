//! Diagnostics for C interop: callbacks (E0435, E0436), extern symbols and `extern struct` and
//! `extern union` declarations (E0437).

use crate::check::Type;
use crate::diagnostic::Diagnostic;
use crate::span::Span;

/// A malformed callback declaration in an extern.
pub(in crate::check) fn callback_decl(message: impl Into<String>, span: Span) -> Diagnostic {
    Diagnostic::error("E0435", message, span).with_help(
        "write the callback as `cb: fun(T, data)` and its user data as a parameter `user: data`; \
         `release` is the function C calls when it drops the callback",
    )
}

/// `data` or `release` written where no extern signature gives them a meaning.
pub(in crate::check) fn marker_outside(name: &str, span: Span) -> Diagnostic {
    Diagnostic::error(
        "E0435",
        format!("`{name}` only means something in an extern's signature"),
        span,
    )
    .with_help("`data` and `release` mark the parameters C uses for a callback's user data")
}

/// A function value with captures where C keeps no user data.
pub(in crate::check) fn callback_captures(span: Span) -> Diagnostic {
    Diagnostic::error(
        "E0436",
        "C can't keep this function's captures: this callback has no `data`",
        span,
    )
    .with_help(
        "pass a named function, or a closure that captures nothing; a callback declared with `data` takes any function",
    )
}

/// A type that can't go into or out of a callback.
pub(in crate::check) fn callback_type(span: Span) -> Diagnostic {
    Diagnostic::error("E0409", "this type can't cross into a callback", span).with_help(
        "a callback's parameters and result are numbers, `bool`, handles (`extern type`) or `Option` of a handle; \
         its parameters may also be `string` or `Option<string>`, copied from C, but it can't return one: \
         C would keep a pointer into Lugha's memory",
    )
}

/// E0482: a `realtime` callback taking a value C's call copies.
pub(in crate::check) fn realtime_param(ty: &Type, span: Span) -> Diagnostic {
    Diagnostic::error(
        "E0482",
        format!("a `realtime` callback can't take `{ty}`: C's call copies it into a new Lugha value, an allocation"),
        span,
    )
    .with_help("take numbers, `bool`, handles, extern structs or views, or make the callback `direct`")
}

/// E0479: a `blocking` extern's callback (or its `data` or `release`).
pub(in crate::check) fn blocking_callback(span: Span) -> Diagnostic {
    Diagnostic::error(
        "E0479",
        "a `blocking` extern can't take a callback: it runs on a helper thread",
        span,
    )
    .with_help("Lugha code can't run on a helper thread; drop `blocking`, or call the callback's work after the call returns")
}

/// E0480: a `blocking` extern taking or giving a pinned handle.
pub(in crate::check) fn blocking_pinned(ty: &Type, span: Span) -> Diagnostic {
    Diagnostic::error(
        "E0480",
        format!("a `blocking` extern can't take or give `{ty}`, a pinned handle: it runs on a helper thread"),
        span,
    )
    .with_help("a pinned handle stays on the thread that made it; drop `blocking`, so the call runs on the task's own thread")
}

/// E0306: one C function declared `blocking` in one place and not another.
pub(in crate::check) fn blocking_mismatch(symbol: &str, span: Span, first: Span) -> Diagnostic {
    Diagnostic::error(
        "E0306",
        format!("C function `{symbol}` is declared `blocking` in one place and not in another"),
        span,
    )
    .with_label(first, "first declared here")
    .with_help("every declaration of a C function must agree on `blocking`")
}

/// `extern "symbol"` with a symbol that isn't a usable C name.
pub(in crate::check) fn bad_symbol(symbol: &str, span: Span) -> Diagnostic {
    Diagnostic::error(
        "E0306",
        format!("`{symbol}` is not a C function name lughac can call"),
        span,
    )
    .with_help("use letters, digits and `_`, not starting with a digit; names starting with `lugha_` are reserved")
}

/// A field of an `extern struct` that C can't hold.
pub(in crate::check) fn c_struct_field(span: Span) -> Diagnostic {
    Diagnostic::error("E0437", "an `extern struct` can't hold this", span).with_help(
        "an `extern struct` holds numbers, `bool`, `char`, handles (`extern type`) and other extern structs, laid out as C lays them out",
    )
}

/// An `extern struct` with type parameters.
pub(in crate::check) fn c_struct_generic(span: Span) -> Diagnostic {
    Diagnostic::error("E0437", "an `extern struct` can't be generic", span)
        .with_help("C has no generics: declare one `extern struct` per layout")
}

/// An `extern struct` with no fields: C has no empty structs.
pub(in crate::check) fn c_struct_empty(span: Span) -> Diagnostic {
    Diagnostic::error("E0437", "an `extern struct` needs at least one field", span)
        .with_help("C has no empty structs; pass nothing instead")
}

/// A pointer (a handle, `Option` of one, `CPtr`) in an `extern union`, at
/// any depth: another field's bytes would make one up.
pub(in crate::check) fn c_union_pointer(span: Span) -> Diagnostic {
    Diagnostic::error("E0437", "a union can't hold a pointer", span).with_help(
        "reading it from another field's bytes would make one up; a union holds numbers, `bool`, `char` and extern structs and unions of those",
    )
}

/// E0485: an exported function's parameter or result is `what`, which C
/// can't pass; `help` says what can.
pub(in crate::check) fn export_type(what: &str, help: &str, span: Span) -> Diagnostic {
    Diagnostic::error(
        "E0485",
        format!("a function C calls can't take or give {what}"),
        span,
    )
    .with_help(help.to_string())
}

/// E0486: a second exported function under the C name `symbol`.
pub(in crate::check) fn export_twice(symbol: &str, span: Span, first: Span) -> Diagnostic {
    Diagnostic::error(
        "E0486",
        format!("C already calls another function `{symbol}`"),
        span,
    )
    .with_label(first, "exported here first")
    .with_help("give one a C name of its own: `extern \"other_name\" fun …`")
}

/// E0338: a shared library's program has `main`, at `span`.
pub(in crate::check) fn shared_main(span: Span) -> Diagnostic {
    Diagnostic::error("E0338", "a shared library has no `main`", span)
        .with_help("its entry points are the functions C calls, `extern fun name(…) { … }`; build a program without `--shared`")
}

/// E0338: a shared library's program exports nothing.
pub(in crate::check) fn shared_empty() -> Diagnostic {
    Diagnostic::error(
        "E0338",
        "a shared library needs a function C calls",
        Span::new(0, 0),
    )
    .with_help(
        "write one with a body after `extern`: `extern fun add(a: i64, b: i64): i64 = a + b;`",
    )
}

/// E0515: an export of a WebAssembly module reaches, at `span`, what a
/// module with no host can't do; `path` says how ("`f` calls `g`, which
/// starts a task").
pub(in crate::check) fn hostless(path: &str, span: Span) -> Diagnostic {
    Diagnostic::error(
        "E0515",
        "this can't run in a module for wasm32-unknown-unknown",
        span,
    )
    .with_help(format!(
        "{path}; a module there runs one call at a time and gets nothing from its host: no tasks, channels, actors, waiting, printing, operating system, or C that blocks or calls back later"
    ))
}

/// E0488: C's own integer type `kind` written at `span`, outside what
/// crosses to or from C.
pub(in crate::check) fn c_int_outside(kind: crate::check::CIntKind, span: Span) -> Diagnostic {
    let name = kind.name();
    let lugha = kind.lugha();
    Diagnostic::error(
        "E0488",
        format!("`{name}` is C's own type: it's written only where Lugha meets C"),
        span,
    )
    .with_help(format!(
        "write it in an extern's parameters and result, an `extern struct`'s fields, a callback's types or a function C calls; write `{lugha}` here: a `{name}` C gives is an `{lugha}`"
    ))
}
