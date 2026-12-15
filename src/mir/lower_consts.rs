//! Lowering constants: each is a body of its own, `$const.NAME`, taking
//! nothing and giving the value, which the interpreter runs before `main`
//! in the checker's order; a read of the constant is a `global` rvalue
//! giving the reader its own holder of that value.

use super::lower::{Lowerer, unsupported};
use super::lower_expr::Value;
use super::{Body, Local, Rvalue, Terminator, Unsupported};
use crate::ast::{Expr, Item};
use crate::check::{Unit, qualify};

/// The prefix of a constant's body name.
pub const CONST_PREFIX: &str = "$const.";

impl Lowerer<'_> {
    /// `NAME` or `m.NAME`, reading a constant.
    pub(super) fn global(&mut self, expr: &Expr) -> Value {
        let key = self.checked.const_uses[&expr.id].clone();
        let ty = self.value_ty(expr)?;
        Ok(Some(self.temp(ty, Rvalue::Global(key))))
    }

    /// The body computing constant `key` from `value`.
    fn const_body(&mut self, key: &str, value: &Expr) -> Result<Body, Unsupported> {
        let ty = self.value_ty(value)?;
        self.local(ty, None);
        let entry = self.block();
        self.enter(entry);
        let name = format!("{CONST_PREFIX}{key}");
        self.name = name.clone();
        if let Some(value) = self.expr(value)? {
            self.assign_local(Local(0), Rvalue::Use(value));
            self.terminate(Terminator::Return);
        }
        Ok(self.seal(&name, 0, Vec::new()))
    }
}

/// The instances a body calls: a function's key and its type arguments.
type Called = Vec<(String, Vec<crate::check::Type>)>;

/// Every constant's body, in the order they are computed, and the
/// instances and tables they use.
pub(super) fn const_bodies(
    units: &[Unit],
    checked: &crate::check::Checked,
    funs: &std::collections::HashMap<String, super::lower_calls::Callable>,
    sources: &[crate::modules::Module],
) -> Result<(Vec<Body>, Called, Vec<super::Table>), Unsupported> {
    let mut decls = std::collections::HashMap::new();
    for unit in units {
        for item in &unit.program.items {
            if let Item::Const(c) = item {
                decls.insert(qualify(unit.path, &c.name.name), c);
            }
        }
    }
    let (mut bodies, mut called, mut tables) = (Vec::new(), Vec::new(), Vec::new());
    for (key, _) in &checked.consts {
        let Some(decl) = decls.get(key) else {
            return Err(unsupported(
                "a constant of a module not lowered",
                crate::span::Span { start: 0, end: 0 },
            ));
        };
        let mut lowerer = Lowerer::new(checked, funs, sources);
        bodies.push(lowerer.const_body(key, &decl.value)?);
        bodies.append(&mut lowerer.closures);
        called.append(&mut lowerer.called);
        for table in lowerer.tables {
            if !tables.iter().any(|t: &super::Table| t.name == table.name) {
                tables.push(table);
            }
        }
    }
    Ok((bodies, called, tables))
}
