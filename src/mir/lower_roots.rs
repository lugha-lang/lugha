//! Where lowering starts: `main`, and every function C calls by name
//! (`extern fun … { … }`), which a library has instead of `main`.

use std::collections::HashMap;

use super::Ty;
use super::lower::Lowerer;
use super::lower_calls::Callable;
use crate::ast::{FunDecl, Item};
use crate::check::Unit;
use crate::mir::Unsupported;
use crate::span::Span;

/// The keys lowering starts from: `main` first, if there is one, then
/// the exported functions in the order the modules list them.
///
/// # Errors
///
/// A program with neither `main` nor an export.
pub(super) fn roots(
    units: &[Unit],
    funs: &HashMap<String, Callable>,
) -> Result<Vec<String>, Unsupported> {
    let main = funs.contains_key("main").then(|| "main".to_string());
    let exported = (units.iter())
        // The prelude and std export nothing C calls.
        .filter(|u| {
            !(u.path.first()).is_some_and(|p| p == "std" || p == crate::modules::PRELUDE_PATH)
        })
        .flat_map(|u| u.program.items.iter().map(move |item| (u, item)))
        .filter_map(|(u, item)| match item {
            Item::Fun(f) if f.export.is_some() => Some(crate::check::qualify(u.path, &f.name.name)),
            _ => None,
        });
    let roots: Vec<String> = main.into_iter().chain(exported).collect();
    if roots.is_empty() {
        return Err(Unsupported {
            what: "a program without `main`".to_string(),
            span: Span { start: 0, end: 0 },
        });
    }
    Ok(roots)
}

impl Lowerer<'_> {
    /// What a root's start needs lowered with it: the makers of the
    /// capabilities it takes, and for an export taking a scope C opened,
    /// the prelude's keeper of that scope's failures, which compiled code
    /// calls when one of its tasks fails.
    pub(super) fn root_needs(
        &mut self,
        decl: &FunDecl,
        body: &super::Body,
        main: bool,
    ) -> Result<(), Unsupported> {
        self.real_capabilities(decl, body)?;
        let keep = format!("{}.$keep_c_failure", crate::modules::PRELUDE_PATH);
        let takes_scope = (1..=body.params as usize).any(|i| body.locals[i].ty == Ty::Scope);
        if !main && takes_scope && self.funs.contains_key(&keep) {
            self.called.push((keep, Vec::new()));
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "roots_tests.rs"]
mod tests;
