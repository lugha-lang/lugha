//! The system's calls: the capabilities `main` takes (`Fs`, `Net`,
//! `Clock`, …) are the prelude's real implementations, boxed, and their
//! methods reach the runtime through `$os` calls. The MIR lowers them all,
//! but the interpreter runs none: it has no lockdown to keep a program to
//! what it took, and faking the system would print something other than
//! the compiled program does. A program that would reach the system is
//! refused before any of it runs.

use super::lower::{CONSOLE, Lowerer, unsupported};
use super::{Callee, Op, Program, Terminator, Ty, Unsupported};
use crate::ast::FunDecl;
use crate::check::Type;

impl Lowerer<'_> {
    /// The tables of the real capabilities `main` takes, `$Fs as Fs` and
    /// kin, and the prelude's makers that box them (`$fs()`), which the
    /// compiled program's start calls, so their bodies are lowered with the
    /// program.
    pub(super) fn real_capabilities(
        &mut self,
        decl: &FunDecl,
        body: &super::Body,
    ) -> Result<(), Unsupported> {
        for (i, param) in decl.params.iter().enumerate() {
            let Ty::Interface(key) = &body.locals[i + 1].ty else {
                continue;
            };
            let real = key.replacen("$prelude.", "$prelude.$", 1);
            if !self.checked.structs.contains_key(&real) {
                return Err(unsupported(
                    &format!("`{}` taking a `{key}`", decl.name.name),
                    param.name.span,
                ));
            }
            let to = Type::Interface(key.clone(), Vec::new());
            self.table(&Type::Struct(real, Vec::new()), &to, param.name.span)?;
            // Its maker, which the compiled program's start calls.
            if let Some(make) = crate::check::maker(key, crate::check::Entry::Main)
                && self.funs.contains_key(make)
            {
                self.called.push((make.to_string(), Vec::new()));
            }
        }
        Ok(())
    }
}

/// What in `program` would reach the system, if anything: a capability
/// `main` takes other than its `Console`, else the first body making an
/// `$os` call.
pub fn needs_system(program: &Program) -> Option<String> {
    if let Some(main) = program.iter().find(|b| b.name == "main") {
        let params = &main.locals[1..=main.params as usize];
        if let Some(Ty::Interface(key)) = params
            .iter()
            .map(|l| &l.ty)
            .find(|t| matches!(t, Ty::Interface(key) if key != CONSOLE))
        {
            let bare = key.strip_prefix("$prelude.").unwrap_or(key);
            return Some(format!("`main` taking a `{bare}`"));
        }
    }
    let call = program.iter().find_map(|body| {
        body.blocks
            .iter()
            .find_map(|block| match &block.terminator {
                Terminator::Call {
                    callee: Callee::Runtime(Op::Os(name), _),
                    ..
                } => Some(format!("`$os.{name}` in `{}`", body.name)),
                Terminator::Call {
                    callee: Callee::Runtime(Op::HeldPut | Op::HeldGet, _),
                    ..
                } => Some(format!("a value held for C in `{}`", body.name)),
                Terminator::Call {
                    callee: Callee::Runtime(Op::TestSkip, _),
                    ..
                } => Some(format!("`skip` in `{}`", body.name)),
                Terminator::Call {
                    callee: Callee::Extern { key, .. },
                    ..
                } => Some(format!("a call of C's `{key}` in `{}`", body.name)),
                _ => None,
            })
    });
    if call.is_some() {
        return call;
    }
    // C's memory, a union's shared bytes and C's NULL are C's to give:
    // the interpreter holds none of them.
    let of_c = |ty: &Ty| matches!(ty, Ty::Handle(_) | Ty::View(..));
    if let Some(body) = program
        .iter()
        .find(|b| b.locals.iter().any(|l| of_c(&l.ty)))
    {
        return Some(format!("C's memory or pointers in `{}`", body.name));
    }
    if let Some(body) = program.iter().find(|b| {
        (b.blocks.iter()).any(|block| {
            (block.statements.iter()).any(|s| {
                matches!(
                    s,
                    super::Statement::Assign(
                        _,
                        super::Rvalue::Aggregate(super::Aggregate::Union { .. }, _)
                    )
                )
            })
        })
    }) {
        return Some(format!("an `extern union` in `{}`", body.name));
    }
    None
}

#[cfg(test)]
#[path = "os_tests.rs"]
mod tests;
