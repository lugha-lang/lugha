//! What each function of a checked program takes, does and reaches: the
//! capabilities among its parameters, what its own body does outside the
//! program, and what the functions it calls do, each with the shortest
//! path there. The walk is the one the purity of constants and a module
//! with no host follow, made to collect everything instead of stopping at
//! the first thing found.

use std::collections::{HashMap, HashSet};

use super::instances::{Instance, MAX_DEPTH, Use, lazy_key};
use super::modules::qualify;
use super::{Checker, Type, Unit};
use crate::ast::{FunDecl, Item};
use crate::span::Span;

/// The capability interfaces: a value of one reaches outside the program.
/// Each is named as written.
const CAPABILITIES: [&str; 10] = [
    "Console", "Fs", "Dir", "ReadDir", "File", "Clock", "Env", "Proc", "Entropy", "Net",
];

/// A call of a capability's method, inside the body that makes it.
#[derive(Debug, Clone)]
pub(super) struct CapabilityCall {
    /// The capability, as written: `Dir`.
    pub capability: &'static str,
    /// The method called: `read_file`.
    pub method: String,
    /// The method's name at the call.
    pub span: Span,
}

/// What every function and method of a program's own modules and its
/// packages takes, does and reaches, in module order then source order.
#[derive(Debug, Clone, Default)]
pub struct Facts {
    pub functions: Vec<FunctionFacts>,
}

/// What kind of function a record is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FunctionKind {
    Fun,
    Method,
    Main,
    Test,
    Export,
}

impl FunctionKind {
    /// The kind's name in `lughac facts`' output: `fun`, `method`, ….
    pub fn name(self) -> &'static str {
        match self {
            FunctionKind::Fun => "fun",
            FunctionKind::Method => "method",
            FunctionKind::Main => "main",
            FunctionKind::Test => "test",
            FunctionKind::Export => "export",
        }
    }
}

/// One function's facts.
#[derive(Debug, Clone)]
pub struct FunctionFacts {
    /// As written, qualified outside the main file: `load`, `geo.area`,
    /// `Stack.push`.
    pub name: String,
    pub kind: FunctionKind,
    /// The name in its declaration.
    pub at: Span,
    /// The declaration up to its body: the signature as written.
    pub signature: Span,
    /// The capabilities among its parameters, as written: `Console`, `Fs`.
    pub takes: Vec<String>,
    /// What its own body does outside the program, each once.
    pub does: Vec<Fact>,
    /// What the functions it calls do that its own body doesn't, each
    /// once, with the shortest path.
    pub reaches: Vec<Reach>,
}

/// Something a body does outside the program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fact {
    /// What it does, finishing "it …": `uses Dir`, `prints`, `calls C`.
    pub what: String,
    /// What does it: the method, intrinsic or C function (`read_file`,
    /// `println`, `deflate`); empty when only the body is worth naming.
    pub by: String,
    /// Where, the first time.
    pub span: Span,
}

/// Something a function reaches through its calls.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reach {
    /// What it does, as [`Fact::what`].
    pub what: String,
    /// The functions from this one to the one that does it, both included,
    /// as written: `["main", "load"]`.
    pub path: Vec<String>,
}

/// The facts of every function and method in `units` but the prelude's
/// and std's, from a program checked without errors.
pub(super) fn collect(units: &[Unit], checker: &Checker) -> Facts {
    let index = checker.calls_by_owner();
    let method_keys: HashMap<Span, &str> = checker
        .methods
        .values()
        .flat_map(|ms| ms.values())
        .map(|m| (m.span, m.key.as_str()))
        .collect();
    let mut functions = Vec::new();
    for unit in units {
        for item in &unit.program.items {
            match item {
                Item::Fun(f) => {
                    let key = qualify(unit.path, &f.name.name);
                    let kind = if f.test.is_some() {
                        FunctionKind::Test
                    } else if f.export.is_some() {
                        FunctionKind::Export
                    } else if unit.path.is_empty() && f.name.name == "main" {
                        FunctionKind::Main
                    } else {
                        FunctionKind::Fun
                    };
                    let params = checker.functions.get(&key).map(|s| s.params.as_slice());
                    functions.push(checker.facts_of(&key, kind, f, params, &index));
                }
                Item::Impl(i) => {
                    for f in &i.methods {
                        let Some(key) = method_keys.get(&f.name.span) else {
                            continue;
                        };
                        let params = checker
                            .methods
                            .values()
                            .find_map(|ms| ms.values().find(|m| m.key == *key))
                            .map(|m| m.params.as_slice());
                        let facts = checker.facts_of(key, FunctionKind::Method, f, params, &index);
                        functions.push(facts);
                    }
                }
                _ => {}
            }
        }
    }
    functions.retain(|f| !lazy_key(&f.name));
    // The checked file's own items are named as that file writes them.
    let own = units
        .first()
        .filter(|u| !u.path.is_empty())
        .map(|u| format!("{}.", u.path.join(".")));
    let bare = |name: &str| match &own {
        Some(prefix) => name
            .strip_prefix(prefix.as_str())
            .unwrap_or(name)
            .to_string(),
        None => name.to_string(),
    };
    for f in &mut functions {
        f.name = bare(&shown(&f.name));
        for fact in &mut f.does {
            fact.by = bare(&fact.by);
        }
        for reach in &mut f.reaches {
            reach.path = reach.path.iter().map(|n| bare(n)).collect();
        }
    }
    Facts { functions }
}

/// The capability interface `key` names, as written, if it is one.
fn capability(key: &str) -> Option<&'static str> {
    let name = key.strip_prefix("$prelude.")?;
    CAPABILITIES.iter().copied().find(|c| *c == name)
}

/// The capability a parameter of type `ty` is, as written, if it is one.
fn capability_of(ty: &Type) -> Option<&'static str> {
    match ty {
        Type::Interface(key, args) if args.is_empty() => capability(key),
        _ => None,
    }
}

/// A key as people write it: `Stack.push`, `geo.area`, without the
/// interface a block's item is for (`Loud.speak@Speaker`).
fn shown(key: &str) -> String {
    key.split('@').next().unwrap_or(key).to_string()
}

/// A node of the walk: the instance, the node that called it, and how
/// deep it is.
type Node = (Instance, Option<usize>, usize);

impl Checker {
    /// Records that the body being checked calls method `name` of
    /// interface `key`, when `key` is a capability.
    pub(super) fn capability_call(&mut self, key: &str, name: &crate::ast::Ident) {
        if let Some(capability) = capability(key) {
            let call = CapabilityCall {
                capability,
                method: name.name.clone(),
                span: name.span,
            };
            let calls = self.capability_calls.entry(self.owner.clone()).or_default();
            calls.push(call);
        }
    }

    /// The facts of function `key`, declared as `f` with parameter types
    /// `params`.
    fn facts_of(
        &self,
        key: &str,
        kind: FunctionKind,
        f: &FunDecl,
        params: Option<&[Type]>,
        index: &HashMap<&str, Vec<&Use>>,
    ) -> FunctionFacts {
        let mut takes: Vec<String> = Vec::new();
        for c in params.into_iter().flatten().filter_map(capability_of) {
            if !takes.iter().any(|t| t == c) {
                takes.push(c.to_string());
            }
        }
        let (does, reaches) = self.walk(key, index);
        FunctionFacts {
            name: key.to_string(),
            kind,
            at: f.name.span,
            signature: Span::new(f.span.start, f.body.span.start.max(f.span.start)),
            takes,
            does,
            reaches,
        }
    }

    /// What body `key` does itself, and what it reaches through the calls
    /// it makes, breadth first so each path found first is the shortest.
    fn walk(&self, key: &str, index: &HashMap<&str, Vec<&Use>>) -> (Vec<Fact>, Vec<Reach>) {
        let root = Instance {
            key: key.to_string(),
            args: Vec::new(),
        };
        let mut nodes: Vec<Node> = vec![(root.clone(), None, 0)];
        let mut seen: HashSet<Instance> = HashSet::from([root]);
        let mut does: Vec<Fact> = Vec::new();
        let mut reaches: Vec<Reach> = Vec::new();
        let mut next = 0;
        while next < nodes.len() {
            let (instance, parent, depth) = nodes[next].clone();
            let here = next;
            next += 1;
            let own = depth == 0;
            if self
                .functions
                .get(&instance.key)
                .is_some_and(|f| f.is_extern)
            {
                // Calling C is what the caller does.
                let fact = Fact {
                    what: "calls C".to_string(),
                    by: shown_key(&instance.key),
                    span: self.call_span(parent, &instance, &nodes, index),
                };
                if depth == 1 {
                    push_fact(&mut does, fact);
                } else if let Some(p) = parent {
                    push_reach(&mut reaches, &does, "calls C", path(&nodes, p));
                }
                continue;
            }
            // What makes a capability belongs to the runtime, not the program.
            if self.is_capability_maker(&instance.key) {
                continue;
            }
            let effects = self.effects.get(&instance.key).into_iter().flatten();
            let facts = effects.map(|e| Fact {
                what: e.reason.to_string(),
                by: e.name.clone(),
                span: e.span,
            });
            let calls = self
                .capability_calls
                .get(&instance.key)
                .into_iter()
                .flatten();
            let facts = facts.chain(calls.map(|c| Fact {
                what: format!("uses {}", c.capability),
                by: c.method.clone(),
                span: c.span,
            }));
            for fact in facts {
                if own {
                    push_fact(&mut does, fact);
                } else {
                    push_reach(&mut reaches, &does, &fact.what, path(&nodes, here));
                }
            }
            // Instances nesting deeper are monomorphization's to report.
            if depth >= MAX_DEPTH {
                continue;
            }
            let generics = self.params_of(&instance.key);
            for u in index.get(instance.key.as_str()).into_iter().flatten() {
                for target in self.targets(u, &generics, &instance.args, true) {
                    if seen.insert(target.clone()) {
                        nodes.push((target, Some(here), depth + 1));
                    }
                }
            }
        }
        (does, reaches)
    }

    /// True when `key` makes a capability for an entry: the prelude
    /// function behind `main`'s or a test's `Fs`, `Net`, ….
    fn is_capability_maker(&self, key: &str) -> bool {
        super::ENTRY_CAPABILITIES
            .iter()
            .any(|(_, make)| *make == key)
            || super::TEST_CAPABILITIES
                .iter()
                .any(|(_, plain, real)| *plain == Some(key) || *real == key)
    }

    /// Where node `parent`'s body calls `instance`: the first such call.
    fn call_span(
        &self,
        parent: Option<usize>,
        instance: &Instance,
        nodes: &[Node],
        index: &HashMap<&str, Vec<&Use>>,
    ) -> Span {
        let Some(p) = parent else {
            return Span::new(0, 0);
        };
        index
            .get(nodes[p].0.key.as_str())
            .into_iter()
            .flatten()
            .find(|u| u.callee.key == instance.key)
            .map_or(Span::new(0, 0), |u| u.span)
    }
}

/// `fact` added to `does` unless the same thing by the same means is there.
fn push_fact(does: &mut Vec<Fact>, fact: Fact) {
    if !does.iter().any(|d| d.what == fact.what && d.by == fact.by) {
        does.push(fact);
    }
}

/// `what` reached along `path`, unless the body does it itself or reaches
/// it by a path already found, which is no longer.
fn push_reach(reaches: &mut Vec<Reach>, does: &[Fact], what: &str, path: Vec<String>) {
    let known = does.iter().any(|d| d.what == what) || reaches.iter().any(|r| r.what == what);
    if !known {
        reaches.push(Reach {
            what: what.to_string(),
            path,
        });
    }
}

/// The functions from the root to node `at`, both included, as written.
fn path(nodes: &[Node], mut at: usize) -> Vec<String> {
    let mut names = vec![shown_key(&nodes[at].0.key)];
    while let Some(parent) = nodes[at].1 {
        at = parent;
        names.push(shown_key(&nodes[at].0.key));
    }
    names.reverse();
    names
}

/// A key as people write it, outside the program's own modules too:
/// `Map.insert`, `json.parse`, `Loud.speak`.
fn shown_key(key: &str) -> String {
    let key = key.strip_prefix("$prelude.").unwrap_or(key);
    let key = key.strip_prefix("std.").unwrap_or(key);
    shown(key)
}

#[cfg(test)]
mod tests;
