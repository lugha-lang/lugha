//! A package's public API, one line per item: what its dependents compile
//! against. Parameter names, constant values and anything not `public`
//! are left out, and every type is printed with its module's path, so the
//! lines change only when a dependent's code could stop compiling or
//! gains something new.

use std::collections::HashMap;

use super::generics::Generic;
use super::levels::Level;
use super::methods::Method;
use super::modules::qualify;
use super::{Checker, Type, Unit};
use crate::ast::{FunDecl, Import, Item, Visibility, VisibilityKind};
use crate::span::Span;

/// The public API of one package's modules, in module path order.
#[derive(Debug, Clone, Default)]
pub struct Api {
    pub modules: Vec<ApiModule>,
    /// Every concrete struct's fields as codegen lays them out (C integers
    /// unsettled, unions marked), for the C ABI's layouts.
    pub structs: super::Structs,
    pub enums: super::Enums,
}

/// One module's public items, sorted by kind then name.
#[derive(Debug, Clone)]
pub struct ApiModule {
    /// As written in an import: `geo`, `geo.shapes`.
    pub path: String,
    pub items: Vec<ApiItem>,
}

/// One public item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiItem {
    /// `fun`, `struct`, `method`, `impl`, `re-export`, ….
    pub kind: &'static str,
    /// Its name inside the module: `area`, `Point.len`; for an `impl` or a
    /// re-export, the whole line.
    pub name: String,
    /// The line as `lugha.api` records it, without its indent.
    pub line: String,
}

/// True if `visibility` is `public`.
fn public(visibility: Option<&Visibility>) -> bool {
    visibility.is_some_and(|v| v.kind == VisibilityKind::Public)
}

/// A type as `lugha.api` prints it: the checker's spelling, with the
/// prelude's own items bare.
fn ty(t: &Type) -> String {
    t.to_string().replace("$prelude.", "")
}

/// `<T: Eq + Ord + Show, U>`, or nothing without generics.
fn generics(list: &[Generic]) -> String {
    if list.is_empty() {
        return String::new();
    }
    let each: Vec<String> = list
        .iter()
        .map(|g| {
            // `Ord` implies `Eq`, and both are among the interfaces too:
            // each is written once, the stronger alone.
            let mut bounds = Vec::new();
            if g.bounds.ord {
                bounds.push("Ord".to_string());
            } else if g.bounds.eq {
                bounds.push("Eq".to_string());
            }
            for i in &g.bounds.interfaces {
                let name = ty(&i.ty());
                if !bounds.contains(&name) && name != "Eq" && name != "Ord" {
                    bounds.push(name);
                }
            }
            if bounds.is_empty() {
                g.name.clone()
            } else {
                format!("{}: {}", g.name, bounds.join(" + "))
            }
        })
        .collect();
    format!("<{}>", each.join(", "))
}

/// `(self, mut i64, f64): ret`: a receiver, then each parameter's type,
/// `mut` where the parameter is, then the result unless there is none.
fn signature(receiver: Option<bool>, params: &[Type], muts: &[bool], ret: &Type) -> String {
    let mut parts = Vec::new();
    match receiver {
        Some(true) => parts.push("mut self".to_string()),
        Some(false) => parts.push("self".to_string()),
        None => {}
    }
    for (i, p) in params.iter().enumerate() {
        let written = ty(p);
        if muts.get(i).copied().unwrap_or(false) {
            parts.push(format!("mut {written}"));
        } else {
            parts.push(written);
        }
    }
    let result = if *ret == Type::Unit {
        String::new()
    } else {
        format!(": {}", ty(ret))
    };
    format!("({}){result}", parts.join(", "))
}

/// The public API of the modules of package `package` among `units`, from
/// a program checked without errors.
pub(super) fn collect(units: &[Unit], checker: &Checker, package: &str) -> Api {
    let methods: HashMap<Span, &Method> = checker
        .methods
        .values()
        .flat_map(|ms| ms.values())
        .map(|m| (m.span, m))
        .collect();
    let mut modules: Vec<ApiModule> = units
        .iter()
        .filter(|u| u.path.first().is_some_and(|p| p == package))
        .map(|unit| {
            let mut items = Vec::new();
            for item in &unit.program.items {
                checker.api_item(unit.path, item, &methods, &mut items);
            }
            items.extend(re_exports(unit));
            items.sort_by(|a, b| (a.kind, &a.name, &a.line).cmp(&(b.kind, &b.name, &b.line)));
            items.dedup();
            ApiModule {
                path: unit.path.join("."),
                items,
            }
        })
        .collect();
    modules.sort_by(|a, b| a.path.cmp(&b.path));
    Api {
        modules,
        ..Api::default()
    }
}

/// The `public import`s of `unit`: `re-export X from a.b`,
/// `re-export * from a.b`, `re-export module a.b as v`.
fn re_exports(unit: &Unit) -> Vec<ApiItem> {
    let mut items = Vec::new();
    for (i, import) in unit.program.imports.iter().enumerate() {
        if import.public.is_none() {
            continue;
        }
        let from = resolved(unit, i, import);
        let mut push = |line: String| {
            items.push(ApiItem {
                kind: "re-export",
                name: line.clone(),
                line,
            });
        };
        if import.glob.is_some() {
            push(format!("re-export * from {from}"));
        } else if import.items.is_empty() {
            let last = import.path.last().map_or("", |p| p.name.as_str());
            let alias = import.alias.as_ref().map_or(last, |a| a.name.as_str());
            push(format!("re-export module {from} as {alias}"));
        } else {
            for item in &import.items {
                match &item.alias {
                    Some(alias) => push(format!(
                        "re-export {} as {} from {from}",
                        item.name.name, alias.name
                    )),
                    None => push(format!("re-export {} from {from}", item.name.name)),
                }
            }
        }
    }
    items
}

/// The module import `i` of `unit` names, as the loader resolved it.
fn resolved(unit: &Unit, i: usize, import: &Import) -> String {
    match unit.imports.get(i) {
        Some(path) if !path.is_empty() => path.join("."),
        _ => {
            let written: Vec<&str> = import.path.iter().map(|p| p.name.as_str()).collect();
            written.join(".")
        }
    }
}

impl Checker {
    /// True if the item `key` names is visible to every package.
    fn is_public(&self, key: &str) -> bool {
        key.starts_with("$prelude.")
            || self
                .privacy
                .items
                .get(key)
                .is_some_and(|o| o.level == Level::Public)
    }

    /// Adds what `item` of module `path` contributes to the API to `out`.
    fn api_item(
        &self,
        path: &[String],
        item: &Item,
        methods: &HashMap<Span, &Method>,
        out: &mut Vec<ApiItem>,
    ) {
        let mut push = |kind: &'static str, name: &str, line: String| {
            out.push(ApiItem {
                kind,
                name: name.to_string(),
                line,
            });
        };
        match item {
            Item::Fun(f) if public(f.visibility.as_ref()) && f.test.is_none() => {
                let key = qualify(path, &f.name.name);
                if let Some(s) = self.functions.get(&key) {
                    let line = format!(
                        "fun {}{}{}",
                        f.name.name,
                        generics(&s.generics),
                        signature(None, &s.params, &s.muts, &s.ret)
                    );
                    push("fun", &f.name.name, line);
                }
            }
            Item::Extern(e) if public(e.visibility.as_ref()) => {
                let key = qualify(path, &e.name.name);
                if let Some((params, ret, _)) = self.externs.get(&key) {
                    let line = format!(
                        "extern fun {}{}",
                        e.name.name,
                        signature(None, params, &[], ret)
                    );
                    push("extern fun", &e.name.name, line);
                }
            }
            Item::ExternType(t) if public(t.visibility.as_ref()) => {
                push(
                    "extern type",
                    &t.name.name,
                    format!("extern type {}", t.name.name),
                );
            }
            Item::Struct(s) if public(s.visibility.as_ref()) => {
                let key = qualify(path, &s.name.name);
                let Some(info) = self.structs.get(&key) else {
                    return;
                };
                let mut fields: Vec<String> = s
                    .fields
                    .iter()
                    .filter(|f| public(f.visibility.as_ref()))
                    .filter_map(|f| {
                        let (_, t) = info.fields.iter().find(|(n, _)| *n == f.name.name)?;
                        Some(format!("{}: {}", f.name.name, ty(t)))
                    })
                    .collect();
                if fields.len() < s.fields.len() {
                    fields.push("..".to_string());
                }
                let body = if fields.is_empty() {
                    "{}".to_string()
                } else {
                    format!("{{ {} }}", fields.join(", "))
                };
                let line = format!("struct {}{} {body}", s.name.name, generics(&info.generics));
                push("struct", &s.name.name, line);
                self.derived(&key, out);
            }
            Item::Enum(e) if public(e.visibility.as_ref()) => {
                let key = qualify(path, &e.name.name);
                let Some(info) = self.enums.get(&key) else {
                    return;
                };
                let variants: Vec<String> = info
                    .variants
                    .iter()
                    .map(|(name, payloads)| {
                        if payloads.is_empty() {
                            name.clone()
                        } else {
                            let each: Vec<String> = payloads.iter().map(ty).collect();
                            format!("{name}({})", each.join(", "))
                        }
                    })
                    .collect();
                let line = format!(
                    "enum {}{} {{ {} }}",
                    e.name.name,
                    generics(&info.generics),
                    variants.join(", ")
                );
                push("enum", &e.name.name, line);
                self.derived(&key, out);
            }
            Item::Interface(i) if public(i.visibility.as_ref()) => {
                let key = qualify(path, &i.name.name);
                if let Some(line) = self.interface_line(&key, &i.name.name) {
                    push("interface", &i.name.name, line);
                }
            }
            Item::Const(c) if public(c.visibility.as_ref()) => {
                let key = qualify(path, &c.name.name);
                if let Some(info) = self.consts.get(&key) {
                    let line = format!("const {}: {}", c.name.name, ty(&info.ty));
                    push("const", &c.name.name, line);
                }
            }
            Item::Impl(i) => {
                // A block on a type of its own module names it bare; the
                // checker records the type only for the others.
                let owner = match self.impl_owners.get(&i.span) {
                    Some(t) => owner_key(t),
                    None if i.module.is_none() => qualify(path, &i.ty.name),
                    None => return,
                };
                if !self.is_public(&owner) {
                    return;
                }
                if let Some(bound) = &i.interface {
                    self.impl_line(&owner, bound.span, out);
                    return;
                }
                for f in i.methods.iter().filter(|f| public(f.visibility.as_ref())) {
                    if let Some(m) = methods.get(&f.name.span) {
                        out.push(method_item(&owner, f, m));
                    }
                }
            }
            _ => {}
        }
    }

    /// `interface Name<T>: Ancestors { fun item(self, t): r; … }`, its
    /// items by name, each with a default marked `default`.
    fn interface_line(&self, key: &str, name: &str) -> Option<String> {
        let info = self.interfaces.get(key)?;
        let mut items: Vec<(&str, String)> = info
            .items
            .iter()
            .map(|r| {
                let mark = if r.default.is_some() { "default " } else { "" };
                let sig = signature(r.receiver, &r.params, &r.muts, &r.ret);
                (r.name.as_str(), format!("{mark}fun {}{sig}", r.name))
            })
            .collect();
        items.sort();
        let items: Vec<String> = items.into_iter().map(|(_, line)| line).collect();
        let extends: Vec<String> = info.extends.iter().map(|a| ty(&a.ty())).collect();
        let extends = if extends.is_empty() {
            String::new()
        } else {
            format!(": {}", extends.join(" + "))
        };
        let body = if items.is_empty() {
            "{}".to_string()
        } else {
            format!("{{ {} }}", items.join("; "))
        };
        Some(format!(
            "interface {name}{}{extends} {body}",
            generics(&info.generics)
        ))
    }

    /// `impl I for T` for the block on `owner` whose interface is written at
    /// `span`, when `I` is public.
    fn impl_line(&self, owner: &str, span: Span, out: &mut Vec<ApiItem>) {
        let entries = self.impls.values().flatten().filter(|e| e.span == span);
        for entry in entries {
            if !self.is_public(&entry.key) {
                continue;
            }
            let interface = ty(&Type::Interface(entry.key.clone(), entry.args.clone()));
            let line = format!("impl {interface} for {owner}");
            out.push(ApiItem {
                kind: "impl",
                name: line.clone(),
                line,
            });
        }
    }

    /// `impl Eq for T` for each interface the struct or enum `key` derives.
    fn derived(&self, key: &str, out: &mut Vec<ApiItem>) {
        for (owner, interface) in self.asking.asked.keys() {
            if owner != key || !self.is_public(interface) {
                continue;
            }
            let line = format!(
                "impl {} for {}",
                ty(&Type::Interface(interface.clone(), Vec::new())),
                key
            );
            out.push(ApiItem {
                kind: "impl",
                name: line.clone(),
                line,
            });
        }
    }
}

/// The key of the type an `impl` block is on: `geo.Point`.
fn owner_key(owner: &Type) -> String {
    let written = owner.to_string();
    written.split('<').next().unwrap_or(&written).to_string()
}

/// `method T.name(self, …): r`, or `fun T.name(…): r` for an associated
/// function, named by the type's own name: `Point.len`.
fn method_item(owner: &str, f: &FunDecl, m: &Method) -> ApiItem {
    let short = owner.rsplit('.').next().unwrap_or(owner);
    let name = format!("{short}.{}", f.name.name);
    let own = m.generics.get(m.outer..).unwrap_or(&[]);
    let sig = signature(m.receiver, &m.params, &m.muts, &m.ret);
    let kind = if m.receiver.is_some() {
        "method"
    } else {
        "fun"
    };
    let line = format!("{kind} {name}{}{sig}", generics(own));
    ApiItem { kind, name, line }
}

#[cfg(test)]
mod tests;
