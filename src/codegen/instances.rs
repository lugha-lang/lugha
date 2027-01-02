//! Generic instances (monomorphization): each
//! generic function and method in `Checked::monos` is declared and lowered
//! once per set of type arguments, from its one AST body, with every type
//! the checker recorded made concrete by substitution, never inferred.

use std::collections::HashMap;

use super::lower::Lowerer;
use crate::ast::{DeriveDecl, FunDecl, ImplDecl, InterfaceDecl, Item};
use crate::check::{Derives, Instance, Type, Unit, qualify, symbol};

/// Where an instance's code comes from.
struct Source<'a> {
    f: &'a FunDecl,
    /// The `impl` of a method, `None` for a function.
    owner: Option<(&'a ImplDecl, String)>,
    /// The interface of a default method, by key: its type arguments
    /// are the receiver's type, then the interface's own.
    interface: Option<(String, &'a InterfaceDecl)>,
    /// The derive block of a derived item, with its
    /// hidden owner: its type arguments are the block's parameters.
    derive: Option<(&'a DeriveDecl, String)>,
    /// A block for a built-in type (`impl Show for f64`), with its hidden
    /// owner: like a derive block's, its arguments are the block's parameters.
    written: Option<(&'a ImplDecl, String)>,
}

impl Source<'_> {
    /// The hidden owner of a derive block's or a built-in type's block's item.
    fn block_owner(&self) -> Option<&String> {
        self.derive
            .as_ref()
            .map(|(_, o)| o)
            .or(self.written.as_ref().map(|(_, o)| o))
    }
}

/// `key<args>`: how an instance is named in `Lowerer::monos`.
pub(super) fn instance_name(key: &str, args: &[Type]) -> String {
    // A prelude function without type parameters is listed with no arguments.
    if args.is_empty() {
        return key.to_string();
    }
    format!("{key}<{}>", spelled(args))
}

/// Type arguments as they print, comma-separated.
fn spelled(args: &[Type]) -> String {
    args.iter()
        .map(Type::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}

impl<'ctx> Lowerer<'ctx> {
    /// `ty` with the current instance's type parameters replaced.
    pub(super) fn concrete(&self, ty: &Type) -> Type {
        if self.subst.is_empty() {
            ty.clone()
        } else {
            ty.substitute(&self.subst)
        }
    }
}

/// The declaration of function or method `key`; `owners` are the types of
/// `impl` blocks for another module's type (`Checked::impl_owners`).
fn find<'a>(
    units: &[Unit<'a>],
    key: &str,
    (derives, owners): (&Derives, &HashMap<crate::span::Span, Type>),
) -> Source<'a> {
    for unit in units {
        for item in &unit.program.items {
            match item {
                Item::Derive(d) => {
                    let Some(owner) = derives.owner_at(d.span) else {
                        continue;
                    };
                    let found = d
                        .methods
                        .iter()
                        .find(|f| format!("{owner}.{}", f.name.name) == key);
                    if let Some(f) = found {
                        return Source {
                            f,
                            owner: None,
                            interface: None,
                            derive: Some((d, owner.to_string())),
                            written: None,
                        };
                    }
                }
                Item::Fun(f) if qualify(unit.path, &f.name.name) == key => {
                    return Source {
                        f,
                        owner: None,
                        interface: None,
                        derive: None,
                        written: None,
                    };
                }
                Item::Interface(i) => {
                    let owner = qualify(unit.path, &i.name.name);
                    let defaults = i.items.iter().filter_map(|it| it.default.as_ref());
                    if let Some(f) = defaults
                        .into_iter()
                        .find(|f| format!("{owner}.{}", f.name.name) == key)
                    {
                        return Source {
                            f,
                            owner: None,
                            interface: Some((owner, i)),
                            derive: None,
                            written: None,
                        };
                    }
                }
                // A block for a built-in type: like a derive block's items.
                Item::Impl(i) if let Some(owner) = derives.owner_at(i.span) => {
                    let found = i.methods.iter().find(|f| {
                        format!("{owner}.{}", crate::modules::impls::item_name(&f.name.name)) == key
                    });
                    if let Some(f) = found {
                        return Source {
                            f,
                            owner: None,
                            interface: None,
                            derive: None,
                            written: Some((i, owner.to_string())),
                        };
                    }
                }
                Item::Impl(i) => {
                    let owner = match owners.get(&i.span) {
                        Some(Type::Struct(k, _) | Type::Enum(k, _)) => k.clone(),
                        _ => qualify(unit.path, &i.ty.name),
                    };
                    let found = i
                        .methods
                        .iter()
                        .find(|f| format!("{owner}.{}", f.name.name) == key);
                    if let Some(f) = found {
                        return Source {
                            f,
                            owner: Some((i, owner)),
                            interface: None,
                            derive: None,
                            written: None,
                        };
                    }
                }
                _ => {}
            }
        }
    }
    unreachable!("checked: instance `{key}` has a declaration")
}

/// The symbol of function or method `instance`, its declaration found in
/// `units` with the checker's `tables` (`Checked::derives`,
/// `Checked::impl_owners`): how the MIR's route names the bodies it builds.
pub(super) fn instance_symbol(
    units: &[Unit],
    instance: &Instance,
    tables: (&Derives, &HashMap<crate::span::Span, Type>),
) -> String {
    symbol_of(&find(units, &instance.key, tables), instance)
}

/// The symbol of `mono`: the type arguments go on the function, or for a
/// method on its type and then its own (`lugha_fn_Stack<string>.tag<f64>`).
fn symbol_of(source: &Source, mono: &Instance) -> String {
    // `lugha_fn_std/$json_value/Json@array.$to_json<i64>`.
    if let Some(owner) = source.block_owner() {
        let args = if mono.args.is_empty() {
            String::new()
        } else {
            format!("<{}>", symbol(&spelled(&mono.args)))
        };
        let item = crate::modules::impls::item_name(&source.f.name.name);
        return format!("lugha_fn_{}.{item}{args}", symbol(owner));
    }
    match &source.owner {
        // `lugha_fn_Error.report<ParseError>`.
        // `lugha_fn_Source<i64>.skip<Count>` for a generic interface.
        None if let Some((interface, _)) = &source.interface => {
            let (receiver, own) = mono.args.split_at(1);
            format!(
                "lugha_fn_{}.{}<{}>",
                symbol(&instance_name(interface, own)),
                source.f.name.name,
                symbol(&spelled(receiver))
            )
        }
        None => format!("lugha_fn_{}", symbol(&instance_name(&mono.key, &mono.args))),
        Some((i, owner)) => {
            let (outer, own) = mono.args.split_at(i.params.len());
            let owner = if outer.is_empty() {
                owner.clone()
            } else {
                instance_name(owner, outer)
            };
            let own = if own.is_empty() {
                String::new()
            } else {
                format!("<{}>", symbol(&spelled(own)))
            };
            format!("lugha_fn_{}.{}{own}", symbol(&owner), source.f.name.name)
        }
    }
}
