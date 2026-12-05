//! The C header `lughac build --shared` writes beside a library: each
//! function C calls, declared as C calls it, after the extern structs and
//! handles their parameters and results name, so C never declares one by
//! hand, wrongly.

use std::collections::{HashMap, HashSet};

use super::c_header_asserts as asserts;
use crate::ast::{FunDecl, Item, StructDecl, Type, TypeKind};
use crate::check::{CIntKind, Enums, Structs};
use crate::codegen::{Target, c_layout};
use crate::modules::Module;

/// What a library's header declares, from some of its program's modules:
/// its exports, and the extern structs, unions and handles they reach.
pub(super) struct Declared<'a> {
    /// Each function C calls by name, with the names its module gives its
    /// own types (which shadow the prelude's `Held` and `Scope`).
    pub exports: Vec<(&'a FunDecl, HashSet<String>)>,
    /// The structs and unions the exports reach, each after those its
    /// fields hold by value, with its module's path.
    pub structs: Vec<(&'a [String], &'a StructDecl)>,
    /// The handles the exports and those structs name, sorted.
    pub handles: Vec<String>,
    /// Every handle the modules declare, reached or not.
    pub every_handle: HashSet<String>,
}

/// What the header declares for `modules`.
pub(super) fn declared<'a>(modules: impl IntoIterator<Item = &'a Module>) -> Declared<'a> {
    let (mut structs, mut handles, mut exports) = (HashMap::new(), HashSet::new(), Vec::new());
    let mut paths: HashMap<&str, &[String]> = HashMap::new();
    for module in modules {
        let Some(program) = module.program.as_ref() else {
            continue;
        };
        let shadowed = super::given::shadowing(program);
        for item in &program.items {
            match item {
                Item::Struct(s) if s.c_layout.is_some() => {
                    structs.insert(s.name.name.as_str(), s);
                    paths.insert(s.name.name.as_str(), module.path.as_slice());
                }
                Item::ExternType(t) => {
                    handles.insert(t.name.name.clone());
                }
                Item::Fun(f) if f.export.is_some() => exports.push((f, shadowed.clone())),
                _ => {}
            }
        }
    }
    // Only what the exports name, and what those structs hold.
    let mut used: Vec<&StructDecl> = Vec::new();
    let mut named: HashSet<String> = HashSet::new();
    let mut pending: Vec<&Type> = exports
        .iter()
        .flat_map(|(f, _)| f.params.iter().map(|p| &p.ty).chain(f.ret.as_ref()))
        .collect();
    while let Some(ty) = pending.pop() {
        let inner = match &ty.kind {
            TypeKind::Option(inner) => inner,
            _ => ty,
        };
        let Some(name) = name_of(inner) else { continue };
        if !named.insert(name.to_string()) {
            continue;
        }
        if let Some(s) = structs.get(name) {
            used.push(s);
            pending.extend(s.fields.iter().map(|f| &f.ty));
        }
    }
    let mut opaque: Vec<String> = named.into_iter().filter(|n| handles.contains(n)).collect();
    opaque.sort();
    let ordered = in_dependency_order(&used)
        .into_iter()
        .map(|s| (paths.get(s.name.name.as_str()).copied().unwrap_or(&[]), s))
        .collect();
    Declared {
        exports,
        structs: ordered,
        handles: opaque,
        every_handle: handles,
    }
}

/// The checker's struct tables and the target a library was built for:
/// what its header's layout assertions state.
pub(super) type Layouts<'a> = (Target, &'a Structs, &'a Enums);

/// The header for a library named after `stem`, from its program's
/// modules (the bundled ones have no exports or C types), asserting its
/// layouts on the target `layouts` names.
pub(super) fn header(stem: &str, modules: &[Module], layouts: Option<Layouts>) -> String {
    let Declared {
        exports,
        structs,
        handles: opaque,
        every_handle: handles,
    } = declared(modules);
    let guard: String = stem
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_uppercase()
            } else {
                '_'
            }
        })
        .collect();
    let mut out = format!(
        "/* {stem}.h: the functions C calls in this Lugha library, written by lughac. */\n\
         #ifndef LUGHA_{guard}_H\n#define LUGHA_{guard}_H\n\n\
         #include <stdbool.h>\n#include <stddef.h>\n#include <stdint.h>\n\n"
    );
    // The assertions, when there is anything to assert on a known target.
    let kinds = c_ints_named(&exports, &structs);
    let asserting = layouts.filter(|_| !structs.is_empty() || !kinds.is_empty());
    if let Some((target, ..)) = asserting {
        out.push_str(&asserts::macros(stem, target));
        out.push_str(&asserts::int_asserts(&kinds, target));
        out.push('\n');
    }
    out.push_str("#ifdef __cplusplus\nextern \"C\" {\n#endif\n\n");
    for name in &opaque {
        out.push_str(&format!("typedef struct {name} {name};\n"));
    }
    if !opaque.is_empty() {
        out.push('\n');
    }
    // A value C holds between calls, and how C lets go of it.
    out.push_str("/* A Lugha value C holds between calls: release it once, with lugha_held_release. */\ntypedef uint64_t LughaHeld;\n\n");
    out.push_str("/* A scope C opened with lugha_scope_open: the tasks the library starts in it run\n   until lugha_scope_close, which answers NULL, or the first failure (free it with free()). */\ntypedef uint64_t LughaScope;\n\n");
    out.push_str("/* Bytes an export returns: data is malloc'ed (free it with free()),\n   and NULL only for None. */\ntypedef struct LughaBytes { uint8_t *data; size_t len; } LughaBytes;\n\n");
    for (path, s) in &structs {
        out.push_str(&c_struct(s, &handles));
        let key = crate::check::qualify(path, &s.name.name);
        let found = asserting.and_then(|(t, st, en)| c_layout(&key, st, en, t));
        if let Some(layout) = found {
            // Before the blank line that ends the definition.
            out.pop();
            out.push_str(&asserts::struct_asserts(&s.name.name, &layout));
            out.push('\n');
        }
    }
    for (f, shadowed) in &exports {
        out.push_str(&prototype(f, &handles, shadowed, true));
    }
    out.push_str("void lugha_held_release(LughaHeld held);\n");
    out.push_str("LughaScope lugha_scope_open(void);\n");
    out.push_str("char *lugha_scope_close(LughaScope scope);\n");
    out.push_str("\n#ifdef __cplusplus\n}\n#endif\n\n");
    if asserting.is_some() {
        out.push_str(asserts::END);
        out.push('\n');
    }
    out.push_str("#endif\n");
    out
}

/// The C integer types the exports' C parameters and results and the
/// structs' fields name, in `CIntKind::ALL`'s order.
fn c_ints_named(
    exports: &[(&FunDecl, HashSet<String>)],
    structs: &[(&[String], &StructDecl)],
) -> Vec<CIntKind> {
    let written = exports
        .iter()
        .flat_map(|(f, shadowed)| {
            let params = f
                .params
                .iter()
                .filter(|p| !super::given::given(&p.ty, shadowed));
            params.map(|p| &p.ty).chain(f.ret.as_ref())
        })
        .chain(
            structs
                .iter()
                .flat_map(|(_, s)| s.fields.iter().map(|f| &f.ty)),
        );
    let named: HashSet<CIntKind> = written
        .filter_map(|t| match &t.kind {
            TypeKind::Named(n) => CIntKind::named(n),
            _ => None,
        })
        .collect();
    CIntKind::ALL
        .into_iter()
        .filter(|k| named.contains(k))
        .collect()
}

/// True for the prelude's `Held<T>` written in a signature, or an
/// `Option` of one, unless the module has a type of its own named `Held`.
pub(super) fn held_written(ty: &Type, shadowed: &HashSet<String>) -> bool {
    let inner = match &ty.kind {
        TypeKind::Option(inner) => inner,
        _ => ty,
    };
    matches!(&inner.kind, TypeKind::Applied(a) if a.name.name == "Held")
        && !shadowed.contains("Held")
}

/// True for `u8[]` or `Option<u8[]>` written in a signature: bytes, C's
/// pointer and count in and `LughaBytes` out.
pub(super) fn bytes_written(ty: &Type) -> bool {
    let inner = match &ty.kind {
        TypeKind::Option(inner) => inner,
        _ => ty,
    };
    matches!(&inner.kind, TypeKind::Array(e) if e.kind == TypeKind::U8)
}

/// True for the prelude's `Scope` written in a signature (`Scope` or
/// `Scope<Error>`), unless the module has a type of its own named `Scope`.
pub(super) fn scope_written(ty: &Type, shadowed: &HashSet<String>) -> bool {
    let named = match &ty.kind {
        TypeKind::Named(name) => name == "Scope",
        TypeKind::Applied(a) => a.name.name == "Scope",
        _ => false,
    };
    named && !shadowed.contains("Scope")
}

/// The name a written type refers to: `T` of `m.T` too.
fn name_of(ty: &Type) -> Option<&str> {
    match &ty.kind {
        TypeKind::Named(name) => Some(name),
        TypeKind::Applied(applied) => Some(&applied.name.name),
        _ => None,
    }
}

/// The C type of `ty`; a string is `const char *` coming in, `char *`
/// going back (C's own copy).
fn c_type(ty: &Type, handles: &HashSet<String>, result: bool) -> String {
    let named = |name: &str| {
        if handles.contains(name) {
            format!("{name} *")
        } else {
            name.to_string()
        }
    };
    match &ty.kind {
        TypeKind::I8 => "int8_t".into(),
        TypeKind::I16 => "int16_t".into(),
        TypeKind::I32 => "int32_t".into(),
        TypeKind::I64 => "int64_t".into(),
        TypeKind::U8 => "uint8_t".into(),
        TypeKind::U16 => "uint16_t".into(),
        TypeKind::U32 | TypeKind::Char => "uint32_t".into(),
        TypeKind::U64 => "uint64_t".into(),
        TypeKind::F32 => "float".into(),
        TypeKind::F64 => "double".into(),
        TypeKind::Bool => "bool".into(),
        TypeKind::String if result => "char *".into(),
        TypeKind::String => "const char *".into(),
        TypeKind::Option(inner) if inner.kind == TypeKind::String => "const char *".into(),
        TypeKind::Option(inner) => name_of(inner).map_or("void *".into(), named),
        // C's own integer types, by C's names.
        TypeKind::Named(n) if let Some(c) = crate::check::CIntKind::named(n) => c.c_name().into(),
        _ => name_of(ty).map_or("void *".into(), named),
    }
}

/// `R name(params);`, a string result noted as the caller's to free. The
/// capabilities the runtime gives aren't C's to pass, so aren't listed.
/// Without `names`, only the parameters' types and no note.
pub(super) fn prototype(
    f: &FunDecl,
    handles: &HashSet<String>,
    shadowed: &HashSet<String>,
    names: bool,
) -> String {
    let export = f.export.as_ref().expect("only exports are declared");
    let symbol = export.symbol.as_ref().unwrap_or(&f.name).name.as_str();
    // A held value is its handle's word, `LughaHeld`; a scope C opened,
    // `LughaScope`.
    let c = |t: &Type, result: bool| {
        if held_written(t, shadowed) {
            "LughaHeld".to_string()
        } else if bytes_written(t) {
            "LughaBytes".to_string()
        } else if scope_written(t, shadowed) {
            "LughaScope".to_string()
        } else {
            c_type(t, handles, result)
        }
    };
    let ret = f.ret.as_ref().map_or("void".into(), |t| c(t, true));
    let params: Vec<String> = f
        .params
        .iter()
        .filter(|p| !super::given::given(&p.ty, shadowed))
        .map(|p| {
            if bytes_written(&p.ty) && !names {
                "const uint8_t *, size_t".to_string()
            } else if bytes_written(&p.ty) {
                // Bytes in are C's pointer and count, as a callback takes an array.
                let name = &p.name.name;
                format!("const uint8_t *{name}, size_t {name}_len")
            } else if names {
                join(&c(&p.ty, false), &p.name.name)
            } else {
                c(&p.ty, false)
            }
        })
        .collect();
    let params = if params.is_empty() {
        "void".to_string()
    } else {
        params.join(", ")
    };
    let note = match f.ret.as_ref().map(|t| &t.kind) {
        Some(TypeKind::String) => "/* The result is the caller's: free it with free(). */\n",
        Some(_) if f.ret.as_ref().is_some_and(bytes_written) => {
            "/* The result's data is the caller's: free it with free(). */\n"
        }
        _ => "",
    };
    if !names {
        return format!("{}({params})", join(&ret, symbol));
    }
    format!("{note}{}({params});\n", join(&ret, symbol))
}

/// `type name`, with no space after a pointer's `*`.
fn join(ty: &str, name: &str) -> String {
    if ty.ends_with('*') {
        format!("{ty}{name}")
    } else {
        format!("{ty} {name}")
    }
}

/// An extern struct or union, as C declares it.
fn c_struct(s: &StructDecl, handles: &HashSet<String>) -> String {
    let kind = if s.union.is_some() { "union" } else { "struct" };
    let name = &s.name.name;
    let mut out = format!("typedef {kind} {name} {{\n");
    for field in &s.fields {
        let ty = c_type(&field.ty, handles, false);
        out.push_str(&format!("    {};\n", join(&ty, &field.name.name)));
    }
    out.push_str(&format!("}} {name};\n\n"));
    out
}

/// An extern struct or union on one line: `struct Span { size_t start; size_t end; }`.
pub(super) fn struct_line(s: &StructDecl, handles: &HashSet<String>) -> String {
    let kind = if s.union.is_some() { "union" } else { "struct" };
    let fields: Vec<String> = s
        .fields
        .iter()
        .map(|f| format!("{};", join(&c_type(&f.ty, handles, false), &f.name.name)))
        .collect();
    format!("{kind} {} {{ {} }}", s.name.name, fields.join(" "))
}

/// The structs, each after the structs its fields hold by value.
fn in_dependency_order<'a>(structs: &[&'a StructDecl]) -> Vec<&'a StructDecl> {
    let by_name: HashMap<&str, &StructDecl> =
        structs.iter().map(|s| (s.name.name.as_str(), *s)).collect();
    let mut placed: HashSet<&str> = HashSet::new();
    let mut order = Vec::new();
    fn visit<'a>(
        s: &'a StructDecl,
        by_name: &HashMap<&str, &'a StructDecl>,
        placed: &mut HashSet<&'a str>,
        order: &mut Vec<&'a StructDecl>,
    ) {
        if !placed.insert(s.name.name.as_str()) {
            return;
        }
        for field in &s.fields {
            if let Some(inner) = name_of(&field.ty).and_then(|n| by_name.get(n)) {
                visit(inner, by_name, placed, order);
            }
        }
        order.push(s);
    }
    for s in structs {
        visit(s, &by_name, &mut placed, &mut order);
    }
    order
}
