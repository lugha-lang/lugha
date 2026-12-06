//! Each definition of a package, as `lughac diff` compares it: its key
//! (`shop.parse.read_header`, `shop.Point.norm`) and two canonical texts,
//! its signature and its body. Both are the definition's tokens with
//! every name the checker resolved written as what it means: a local or
//! parameter as `$n` by first appearance, a reference to another
//! definition as that definition's key, its own name as `$self`.
//! Comments and layout aren't tokens, and literals are their values, so
//! reformatting, comments and renamed locals change neither text.

use std::collections::HashMap;

use crate::ast::{FunDecl, Item};
use crate::check::{Name, Partial, Target};
use crate::lexer::token::TokenKind;
use crate::modules::Module;
use crate::span::Span;

/// One definition of the package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Definition {
    /// Module path and name; a method's with its type, and an interface
    /// block's method with ` (Iface)` after.
    pub key: String,
    /// `fun`, `method`, `struct`, `enum`, `interface`, `const`, `extern
    /// fun` or `extern type`.
    pub kind: &'static str,
    /// Everything but the name and the body: parameters, types, fields.
    pub signature: String,
    /// The body; empty for a definition without one.
    pub body: String,
    /// Its name, in the program's shared offset space.
    pub at: Span,
}

/// A definition before its texts: where its signature and body are.
struct Place<'a> {
    key: String,
    kind: &'static str,
    name: Span,
    signature: Span,
    body: Option<Span>,
    module: &'a Module,
}

/// The definitions of every module of `package` in `modules`, keyed by
/// what `partial` resolved.
pub(super) fn definitions(modules: &[Module], partial: &Partial, package: &str) -> Vec<Definition> {
    let places: Vec<Place> = modules.iter().flat_map(places).collect();
    // Every declaration's name span to its key, std's and other packages' too.
    let keys: HashMap<Span, &str> = places.iter().map(|p| (p.name, p.key.as_str())).collect();
    places
        .iter()
        .filter(|p| p.module.path.first().map(String::as_str) == Some(package))
        .map(|p| {
            let mut locals = HashMap::new();
            let signature = canonical(p, p.signature, partial, &keys, &mut locals);
            let body = p
                .body
                .map(|b| canonical(p, b, partial, &keys, &mut locals))
                .unwrap_or_default();
            Definition {
                key: p.key.clone(),
                kind: p.kind,
                signature,
                body,
                at: p.name,
            }
        })
        .collect()
}

/// The definitions `module` declares.
fn places(module: &Module) -> Vec<Place<'_>> {
    let Some(program) = &module.program else {
        return Vec::new();
    };
    let prefix = module.path.join(".");
    let key = |name: &str| match prefix.is_empty() {
        true => name.to_string(),
        false => format!("{prefix}.{name}"),
    };
    let mut out = Vec::new();
    let mut plain = |kind, name: &crate::ast::Ident, whole: Span, body: Option<Span>| {
        out.push(Place {
            key: key(&name.name),
            kind,
            name: name.span,
            signature: Span::new(name.span.end, body.map_or(whole.end, |b| b.start)),
            body,
            module,
        });
    };
    for item in &program.items {
        match item {
            Item::Fun(f) => plain("fun", &f.name, f.span, Some(f.body.span)),
            Item::Extern(e) => plain("extern fun", &e.name, e.span, None),
            Item::ExternType(t) => plain("extern type", &t.name, t.span, None),
            Item::Struct(s) => plain("struct", &s.name, s.span, None),
            Item::Enum(e) => plain("enum", &e.name, e.span, None),
            Item::Interface(i) => plain("interface", &i.name, i.span, None),
            Item::Const(c) => plain("const", &c.name, c.span, Some(c.value.span)),
            Item::Impl(_) | Item::Derive(_) => {}
        }
    }
    for item in &program.items {
        let Item::Impl(block) = item else { continue };
        let through = block
            .interface
            .as_ref()
            .map(|b| format!(" ({})", b.name.name))
            .unwrap_or_default();
        for f in &block.methods {
            out.push(method(module, &key(&block.ty.name), f, &through));
        }
    }
    out
}

/// A method of type `ty` (its key), in an `impl` block for `through`.
fn method<'a>(module: &'a Module, ty: &str, f: &FunDecl, through: &str) -> Place<'a> {
    Place {
        // The parser names an interface's method `size@Sized`.
        key: format!("{ty}.{}{through}", plain_name(&f.name.name)),
        kind: "method",
        name: f.name.span,
        signature: Span::new(f.name.span.end, f.body.span.start),
        body: Some(f.body.span),
        module,
    }
}

/// `name` without the `@Iface` the parser gives an interface's method.
fn plain_name(name: &str) -> &str {
    name.split('@').next().unwrap_or(name)
}

/// The tokens of `range` in `place`'s module, canonical: one per line.
fn canonical(
    place: &Place,
    range: Span,
    partial: &Partial,
    keys: &HashMap<Span, &str>,
    locals: &mut HashMap<Span, usize>,
) -> String {
    let module = place.module;
    let start = range.start.saturating_sub(module.base);
    let end = range.end.saturating_sub(module.base).min(module.text.len());
    let Some(text) = module.text.get(start..end) else {
        return String::new();
    };
    // A checked module lexes; std's own sources need its bundled rules.
    let lexed = crate::lexer::lex(text).or_else(|_| crate::lexer::lex_bundled(text));
    let Ok((tokens, _)) = lexed else {
        return text.to_string();
    };
    let mut out = String::new();
    for token in tokens {
        let at = Span::new(
            token.span.start + module.base + start,
            token.span.end + module.base + start,
        );
        let word = match &token.kind {
            TokenKind::Eof => continue,
            TokenKind::Ident(name) => resolved(name, at, place, partial, keys, locals),
            other => format!("{other:?}"),
        };
        out.push_str(&word);
        out.push('\n');
    }
    out
}

/// What the name `name` at `at` stands for.
fn resolved(
    name: &str,
    at: Span,
    place: &Place,
    partial: &Partial,
    keys: &HashMap<Span, &str>,
    locals: &mut HashMap<Span, usize>,
) -> String {
    // A local is numbered by its declaration, which its uses point to.
    let decl = match partial.definitions.get(&at) {
        Some(Target::Decl(d)) => *d,
        _ => at,
    };
    if let Some(Name::Local { .. }) = partial.names.get(&decl) {
        let next = locals.len();
        return format!("${}", locals.entry(decl).or_insert(next));
    }
    match partial.definitions.get(&at) {
        Some(Target::Decl(decl)) if *decl == place.name => "$self".to_string(),
        Some(Target::Decl(decl)) => keys
            .get(decl)
            .map_or_else(|| name.to_string(), |k| k.to_string()),
        Some(Target::Module(path)) => path.join("."),
        _ => name.to_string(),
    }
}

#[cfg(test)]
#[path = "diff_identity_tests.rs"]
pub(super) mod tests;
