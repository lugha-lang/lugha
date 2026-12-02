//! A module with no host: what a WebAssembly module's exports may reach.
//! Its host calls one export at a time and gives it nothing, so nothing an
//! export runs may start a task, make a channel, wait, print, or use the
//! operating system (`$os`), nor call C that blocks or calls back later.
//! Each export is followed through the calls it reaches, as a constant's
//! value is (`purity.rs`), and the first such thing is E0515, at the
//! export's own call leading there.

use std::collections::{HashMap, HashSet};

use super::instances::{Instance, MAX_DEPTH};
use super::modules::qualify;
use super::purity::{Effect, names, path_text, step_from_root};
use super::{CParam, Checker, Unit};
use crate::ast::Item;
use crate::diagnostic::Diagnostic;
use crate::span::Span;

/// E0515 for each export of `units` that reaches what a module with no
/// host can't do.
pub(super) fn check(units: &[Unit], checker: &Checker) -> Vec<Diagnostic> {
    let mut exports = Vec::new();
    let mut blocking = HashSet::new();
    let mut found = Vec::new();
    for unit in units {
        for item in &unit.program.items {
            match item {
                Item::Fun(f) if f.export.is_some() => {
                    let key = qualify(unit.path, &f.name.name);
                    // No host gives it the capabilities it takes; what it
                    // then reaches through them would only say so again.
                    let sig = checker.functions.get(&key);
                    let types = sig.map(|s| &s.params);
                    let before = found.len();
                    let mut refuse = |reason: String, span| {
                        let path = path_text(std::slice::from_ref(&f.name.name), &reason);
                        found.push(super::errors::hostless(&path, span));
                    };
                    for (p, ty) in f.params.iter().zip(types.into_iter().flatten()) {
                        if super::export_capability(ty).is_some() {
                            refuse(
                                format!("takes `{}`, a capability", p.ty.written()),
                                p.ty.span,
                            );
                        } else if super::held::crosses_as_held(ty) {
                            // A held value lives in the runtime's table, which
                            // only a host that keeps the module between calls has.
                            refuse(
                                format!("takes `{}`, a held value", p.ty.written()),
                                p.ty.span,
                            );
                        } else if super::c_scope(ty) {
                            // A scope's tasks need a host that runs them.
                            refuse(
                                format!("takes `{}`, a scope C opened", p.ty.written()),
                                p.ty.span,
                            );
                        }
                    }
                    if let (Some(sig), Some(ret)) = (sig, &f.ret)
                        && super::held::crosses_as_held(&sig.ret)
                    {
                        refuse(
                            format!("returns `{}`, a held value", ret.written()),
                            ret.span,
                        );
                    }
                    if found.len() == before {
                        exports.push(key);
                    }
                }
                Item::Extern(e) if e.blocking.is_some() => {
                    blocking.insert(qualify(unit.path, &e.name.name));
                }
                _ => {}
            }
        }
    }
    let index = checker.calls_by_owner();
    found.extend(
        exports
            .iter()
            .filter_map(|key| checker.reach_host(key, &index, &blocking)),
    );
    found
}

impl Checker {
    /// The first thing export `key` reaches that needs a host, as E0515;
    /// `blocking` holds the `extern blocking fun`s.
    fn reach_host(
        &self,
        key: &str,
        index: &HashMap<&str, Vec<&super::instances::Use>>,
        blocking: &HashSet<String>,
    ) -> Option<Diagnostic> {
        let root = Instance {
            key: key.to_string(),
            args: Vec::new(),
        };
        let mut nodes: Vec<(Instance, Option<usize>, Span, usize)> =
            vec![(root.clone(), None, Span::new(0, 0), 0)];
        let mut seen: HashSet<Instance> = HashSet::from([root]);
        let mut next = 0;
        while next < nodes.len() {
            let (instance, _, at, depth) = nodes[next].clone();
            let here = next;
            next += 1;
            if self
                .functions
                .get(&instance.key)
                .is_some_and(|f| f.is_extern)
            {
                if let Some(reason) = self.c_needs_host(&instance.key, blocking) {
                    let effect = Effect {
                        name: String::new(),
                        reason,
                        span: at,
                    };
                    return Some(self.hosted(&nodes, here, &effect));
                }
                continue;
            }
            if let Some(effect) = self.effects.get(&instance.key).and_then(|e| e.first()) {
                return Some(self.hosted(&nodes, here, effect));
            }
            // E0420 is monomorphization's to report; this stops looking.
            if depth >= MAX_DEPTH {
                continue;
            }
            let generics = self.params_of(&instance.key);
            for u in index.get(instance.key.as_str()).into_iter().flatten() {
                for target in self.targets(u, &generics, &instance.args, true) {
                    if seen.insert(target.clone()) {
                        nodes.push((target, Some(here), u.span, depth + 1));
                    }
                }
            }
        }
        None
    }

    /// Why the extern `key` needs a host, or `None` when C runs it in
    /// place: a `blocking` one runs on a thread of its own, and a
    /// `spawned` or `realtime` callback is called when C chooses.
    fn c_needs_host(&self, key: &str, blocking: &HashSet<String>) -> Option<&'static str> {
        if blocking.contains(key) {
            return Some("calls C that blocks");
        }
        let later = self.c_params.get(key).is_some_and(|plan| {
            plan.iter().any(|c| {
                matches!(
                    c,
                    CParam::Callback { spawned: true, .. }
                        | CParam::Callback { realtime: true, .. }
                )
            })
        });
        later.then_some("hands C a callback it calls later")
    }

    /// E0515 for `effect`, found at node `at` of the walk from an export.
    fn hosted(
        &self,
        nodes: &[(Instance, Option<usize>, Span, usize)],
        at: usize,
        effect: &Effect,
    ) -> Diagnostic {
        let mut path = names(nodes, at);
        if !effect.name.is_empty() {
            path.push(effect.name.clone());
        }
        let span = step_from_root(nodes, at).unwrap_or(effect.span);
        super::errors::hostless(&path_text(&path, effect.reason), span)
    }
}
