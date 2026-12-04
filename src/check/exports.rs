//! Lugha functions C calls by name, `extern fun
//! name(…) { … }`: what may cross (E0485), one function per C name (E0486,
//! E0306), and a shared library's shape (E0338). From Lugha such a function
//! is called as any other.

use super::{Checker, Type, errors};
use crate::ast::{FunDecl, Param, Program, TypeKind};

/// What C can pass an exported function, and take back from one.
const CAN_CROSS: &str = "numbers, `bool`, `char`, `string`, `Option<string>` (a parameter only), `u8[]`, `Option<u8[]>`, handles, `Option` of a handle, extern structs, held values and, as a parameter, a `Scope` C opened";

/// The prelude function making capability `ty` for an exported function:
/// those `main` may take, but the root scope, which is `main`'s own.
pub fn export_capability(ty: &Type) -> Option<&'static str> {
    match ty {
        Type::Interface(key, args) if args.is_empty() && key != SCOPE => {
            super::maker(key, super::Entry::Main)
        }
        _ => None,
    }
}

/// True for a capability's name, as written, that an exported function
/// may take.
pub fn export_capability_named(name: &str) -> bool {
    let key = format!("$prelude.{name}");
    export_capability(&Type::Interface(key, Vec::new())).is_some()
}

/// True for `u8[]` and `Option<u8[]>`: bytes, copied across an export
/// each way, as C's pointer and count in and `LughaBytes` out.
pub fn export_bytes(ty: &Type) -> bool {
    let array = |t: &Type| matches!(t, Type::Array(e) if **e == Type::U8);
    array(ty) || matches!(ty, Type::Option(inner) if array(inner))
}

/// The scope handle's key: an exported function takes one C opened, never
/// the root scope `main` takes.
const SCOPE: &str = "$prelude.Scope";

/// True for `Scope` (`Scope<Error>`): an exported function's parameter
/// that C passes, the handle of a scope C opened.
pub fn c_scope(ty: &Type) -> bool {
    matches!(ty, Type::Struct(key, args) if key == SCOPE && args[..] == [super::scopes::error_type()])
}

impl Checker {
    /// The parameters of exported `f` and their types; one C can't pass is
    /// E0485, and typed as an error so nothing else reports it.
    /// A capability the runtime supplies, as it does `main`'s, is accepted
    /// once each.
    pub(super) fn export_params(&mut self, f: &FunDecl) -> (Vec<Param>, Vec<Type>) {
        let mut types = Vec::with_capacity(f.params.len());
        let mut makers: Vec<&'static str> = Vec::new();
        for p in &f.params {
            let span = crate::span::Span::new(p.name.span.start, p.ty.span.end);
            let refused = match &p.ty.kind {
                TypeKind::Named(name) if name == "data" || name == "release" => {
                    Some(format!("`{name}`"))
                }
                TypeKind::Fun(..) => Some("a callback".to_string()),
                _ if p.mode.is_some() => Some("a `mut` or `out` parameter".to_string()),
                _ => None,
            };
            if let Some(what) = refused {
                self.report(errors::export_type(&what, CAN_CROSS, span));
                types.push(Type::Error);
                continue;
            }
            let ty = self.resolve(&p.ty);
            match export_capability(&ty) {
                Some(make) if makers.contains(&make) => self.refuse_export(&ty, p.ty.span),
                Some(make) => makers.push(make),
                None if !self.crosses_from_c(&ty) => self.refuse_export(&ty, p.ty.span),
                None => {}
            }
            types.push(ty);
        }
        let owner = self.key(&f.name.name);
        self.use_makers(&owner, &makers, f.name.span);
        (f.params.clone(), types)
    }

    /// Exported `f`'s result `ret` (E0485), and its C name (E0306, E0486).
    pub(super) fn export_result(&mut self, f: &FunDecl, ret: &Type) {
        if let Some(written) = &f.ret
            && !(self.crosses_into_c(ret) || *ret == Type::Unit)
        {
            self.refuse_export(ret, written.span);
        }
        let Some(export) = &f.export else {
            return;
        };
        let (symbol, span) = match &export.symbol {
            Some(s) => (s.name.as_str(), s.span),
            None => (f.name.name.as_str(), f.name.span),
        };
        if !super::env::c_name(symbol) {
            self.report(errors::bad_symbol(symbol, span));
            return;
        }
        match self.exports.get(symbol) {
            Some(first) => self.report(errors::export_twice(symbol, span, *first)),
            None => {
                self.exports.insert(symbol.to_string(), span);
            }
        }
    }

    /// E0485 for `ty`, with a capability's own help.
    fn refuse_export(&mut self, ty: &Type, at: crate::span::Span) {
        if matches!(ty, Type::Error) {
            return;
        }
        let capability = matches!(ty, Type::Interface(key, _) if super::impls::is_capability(key));
        let help = if capability {
            "an exported function may take `Console`, `Fs`, `Clock`, `Env`, `Proc`, `Entropy` and `Net`, each once, which the runtime gives it when C calls; open a `Dir` from `Fs`"
        } else {
            CAN_CROSS
        };
        self.report(errors::export_type(&format!("`{ty}`"), help, at));
    }

    /// True for what C may pass in: a result's types, and C's text, copied.
    fn crosses_from_c(&self, ty: &Type) -> bool {
        self.crosses_into_c(ty)
            || matches!(ty, Type::Option(inner) if **inner == Type::String)
            || c_scope(ty)
    }

    /// True for what an exported function may give C: numbers, `bool`,
    /// `char`, handles, `Option` of a handle, extern structs, and a
    /// `string` and bytes, which C gets as its own copy.
    fn crosses_into_c(&self, ty: &Type) -> bool {
        export_bytes(ty)
            || ty.is_numeric()
            || matches!(ty, Type::Bool | Type::Char | Type::String | Type::Handle(_))
            || matches!(ty, Type::Option(inner) if matches!(**inner, Type::Handle(_)))
            || matches!(ty, Type::Struct(key, _) if self.c_structs.contains(key))
            || super::held::crosses_as_held(ty)
            || matches!(ty, Type::Error)
    }

    /// The main file's entry: `main` for a program; for a shared library,
    /// no `main` and at least one export (E0338).
    pub(super) fn check_entry(&mut self, program: &Program) {
        if !self.library_mode {
            self.check_main(program);
            return;
        }
        for item in &program.items {
            if let crate::ast::Item::Fun(f) = item
                && f.name.name == "main"
                && f.export.is_none()
            {
                self.report(errors::shared_main(f.name.span));
            }
        }
        if self.exports.is_empty() {
            self.report(errors::shared_empty());
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::check::test_util::{errors, ok};

    #[test]
    fn an_exported_function_is_called_from_lugha_as_any_other() {
        ok("extern fun add(a: i64, b: i64): i64 = a + b;\nfun main() { debug(add(1, 2)); }");
        ok(
            "extern \"words_count\" fun count(s: string): i64 { s.len }\nfun main() { debug(count(\"ab\")); }",
        );
        ok(
            "extern struct P { x: f64, y: f64 }\nextern fun len2(p: P): f64 = p.x * p.x + p.y * p.y;\nfun main() {}",
        );
        ok("extern type Db;\nextern fun same(d: Db): Option<Db> = Some(d);\nfun main() {}");
        ok("extern fun shout(s: Option<string>): string = s.unwrap_or(\"\");\nfun main() {}");
    }

    #[test]
    fn bytes_cross_both_ways() {
        ok("extern fun echo(b: u8[]): u8[] = b;\nfun main() {}");
        ok("extern fun maybe(b: Option<u8[]>): Option<u8[]> = b;\nfun main() {}");
        // From Lugha, bytes are passed as any array.
        ok("extern fun len(b: u8[]): i64 = b.len;\nfun main() { debug(len([1, 2])); }");
    }

    #[test]
    fn what_c_cant_pass_is_e0485() {
        for (src, at) in [
            ("extern fun f(xs: i64[]) {}", "i64[]"),
            ("extern fun f(): i32[] = [];", "i32[]"),
            ("extern fun f(xs: Option<i8[]>) {}", "Option<i8[]>"),
            ("extern fun f(): Option<string> = None;", "Option<string>"),
            ("extern fun f(out x: i64) {}", "x: i64"),
            (
                "extern fun f(cb: direct fun(i64)) {}",
                "cb: direct fun(i64)",
            ),
            ("extern fun f(d: data) {}", "d: data"),
            ("struct S { a: i64 }\nextern fun f(s: S) {}", "S"),
        ] {
            assert_eq!(
                errors(&format!("{src}\nfun main() {{}}")),
                [("E0485", at)],
                "{src}"
            );
        }
    }

    #[test]
    fn an_export_takes_the_capabilities_main_may() {
        ok("extern fun f(fs: Fs, clock: Clock, n: i64): i64 = n;\nfun main() {}");
        ok("extern fun f(c: Console, e: Env, p: Proc, r: Entropy, net: Net) {}\nfun main() {}");
        // From Lugha, every argument is passed, capabilities too.
        ok(
            "extern fun f(clock: Clock, n: i64): i64 = n;\nfun main(clock: Clock) { debug(f(clock, 1)); }",
        );
    }

    #[test]
    fn a_capability_main_cant_take_or_one_taken_twice_is_e0485() {
        for (src, at) in [
            ("extern fun f(d: Dir) {}", "Dir"),
            ("extern fun f(s: Scope<Stopped>) {}", "Scope<Stopped>"),
            ("extern fun f(fs: Fs, again: Fs) {}", "Fs"),
        ] {
            assert_eq!(
                errors(&format!("{src}\nfun main() {{}}")),
                [("E0485", at)],
                "{src}"
            );
        }
    }

    #[test]
    fn an_export_takes_scopes_c_opened() {
        ok("fun work() {}\nextern fun start(s: Scope, n: i64) { s.spawn(work()); }\nfun main() {}");
        ok("extern fun two(a: Scope<Error>, b: Scope) {}\nfun main() {}");
        // From Lugha, a scope is passed as any argument.
        ok("extern fun f(s: Scope) {}\nfun main(root: Scope) { f(root); }");
    }

    #[test]
    fn one_function_per_c_name() {
        assert_eq!(
            errors("extern fun f(): i64 = 1;\nextern \"f\" fun g(): i64 = 2;\nfun main() {}"),
            [("E0486", "\"f\"")]
        );
        assert_eq!(
            errors("extern \"lugha_x\" fun f() {}\nfun main() {}"),
            [("E0306", "\"lugha_x\"")]
        );
    }
}
