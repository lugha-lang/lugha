//! Where lowering starts: `main`, and every function C calls by name
//! (`extern fun … { … }`), which a library has instead of `main`; or, in a
//! test executable, its tests.

use std::collections::HashMap;

use super::Ty;
use super::lower::Lowerer;
use super::lower_calls::Callable;
use crate::ast::{FunDecl, Item};
use crate::check::{Checked, Entry, Unit};
use crate::mir::Unsupported;
use crate::span::Span;

/// The keys lowering starts from: in a test executable, its tests in
/// order; else `main` first, if there is one, then the exported functions
/// in the order the modules list them.
///
/// # Errors
///
/// A program with neither `main` nor an export, or tests without one.
pub(super) fn roots(
    units: &[Unit],
    funs: &HashMap<String, Callable>,
    checked: &Checked,
) -> Result<Vec<String>, Unsupported> {
    if let Some(tests) = &checked.tests {
        if tests.is_empty() {
            return Err(Unsupported {
                what: "a test executable without tests".to_string(),
                span: Span { start: 0, end: 0 },
            });
        }
        return Ok(tests.clone());
    }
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
    /// capabilities it takes, `entry`'s (a test's stand-ins, or the real
    /// ones; an export's are made as `main`'s are), and for an export
    /// taking a scope C opened, the prelude's keeper of that scope's
    /// failures, which compiled code calls when one of its tasks fails.
    pub(super) fn root_needs(
        &mut self,
        decl: &FunDecl,
        body: &super::Body,
        entry: Option<Entry>,
    ) -> Result<(), Unsupported> {
        let main = entry == Some(Entry::Main);
        if let Some(test @ Entry::Test { .. }) = entry {
            self.test_capabilities(body, test);
            return Ok(());
        }
        self.real_capabilities(decl, body)?;
        let keep = format!("{}.$keep_c_failure", crate::modules::PRELUDE_PATH);
        let takes_scope = (1..=body.params as usize).any(|i| body.locals[i].ty == Ty::Scope);
        if !main && takes_scope && self.funs.contains_key(&keep) {
            self.called.push((keep, Vec::new()));
        }
        Ok(())
    }

    /// A test's capabilities, each made by the prelude function `test`
    /// names for it (a plain test's stand-ins, or an integration test's
    /// real ones), the root scope's among them: the test executable's
    /// start calls them, as codegen's does.
    fn test_capabilities(&mut self, body: &super::Body, test: Entry) {
        for decl in &body.locals[1..=body.params as usize] {
            let key = match &decl.ty {
                Ty::Interface(key) => key.as_str(),
                Ty::Scope => "$prelude.Scope",
                _ => continue,
            };
            if let Some(make) = crate::check::maker(key, test)
                && self.funs.contains_key(make)
            {
                self.called.push((make.to_string(), Vec::new()));
            }
        }
    }
}

#[cfg(test)]
#[path = "roots_tests.rs"]
mod tests;
