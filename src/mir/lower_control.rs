//! Lowering control flow: blocks, statements, `if`, `while`, `loop`,
//! `break`, `continue`, `return`, and `&&`/`||` as branches.

use super::lower::{Loop, Lowerer, unit, unsupported};
use super::lower_expr::Value;
use super::{BinOp, Const, Local, Operand, Rvalue, Terminator, Ty, Unsupported};
use crate::ast::{AssignOp, Block, Expr, Ident, Stmt, StmtKind};

impl Lowerer<'_> {
    /// A block's statements and tail, in a scope of its own.
    pub fn scoped(&mut self, block: &Block) -> Value {
        self.scopes.push(Vec::new());
        let value = self.block_value(block);
        self.scopes.pop();
        value
    }

    /// A block's statements and tail, in the current scope.
    pub fn block_value(&mut self, block: &Block) -> Value {
        for stmt in &block.stmts {
            self.stmt(stmt)?;
            if self.current.is_none() {
                return Ok(None);
            }
        }
        match &block.tail {
            Some(tail) => self.expr(tail),
            None => Ok(Some(unit())),
        }
    }

    /// One statement.
    fn stmt(&mut self, stmt: &Stmt) -> Result<(), Unsupported> {
        match &stmt.kind {
            StmtKind::Let { name, init, .. } => {
                if let Some(value) = self.expr(init)? {
                    let ty = self.value_ty(init)?;
                    let local = self.local(ty, Some(name.name.clone()));
                    self.assign(local, Rvalue::Use(value));
                    self.bind(&name.name, local);
                }
            }
            StmtKind::Assign {
                op, place, value, ..
            } => self.assign_stmt(*op, place, value)?,
            StmtKind::Expr { expr, .. } => {
                self.expr(expr)?;
            }
            StmtKind::While { label, cond, body } => self.while_(label.as_ref(), cond, body)?,
            StmtKind::Return(value) => {
                let value = match value {
                    Some(value) => self.expr(value)?,
                    None => Some(unit()),
                };
                if let Some(value) = value {
                    self.assign(Local(0), Rvalue::Use(value));
                    self.terminate(Terminator::Return);
                }
            }
            StmtKind::Break { label, value } => {
                let target = self.target(label.as_ref(), stmt)?;
                if let Some(value) = value {
                    let Some(value) = self.expr(value)? else {
                        return Ok(());
                    };
                    if let Some(result) = self.loops[target].result {
                        self.assign(result, Rvalue::Use(value));
                    }
                }
                self.terminate(Terminator::Goto(self.loops[target].exit));
            }
            StmtKind::Continue { label } => {
                let target = self.target(label.as_ref(), stmt)?;
                self.terminate(Terminator::Goto(self.loops[target].head));
            }
            StmtKind::WhileLet { .. } => return Err(unsupported("`while let`", stmt.span)),
            StmtKind::LetElse { .. } => return Err(unsupported("`let … else`", stmt.span)),
            StmtKind::For { .. } => return Err(unsupported("`for`", stmt.span)),
            StmtKind::Defer(_) => return Err(unsupported("`defer`", stmt.span)),
        }
        Ok(())
    }

    /// `x = v` or `x op= v` on a local.
    fn assign_stmt(&mut self, op: AssignOp, place: &Expr, value: &Expr) -> Result<(), Unsupported> {
        let crate::ast::ExprKind::Name(name) = &place.kind else {
            return Err(unsupported(
                "an assignment to a field or element",
                place.span,
            ));
        };
        let Some(local) = self.lookup(name) else {
            return Err(unsupported("an assignment to a constant", place.span));
        };
        let op = match op {
            AssignOp::Assign => None,
            AssignOp::Add => Some(BinOp::Add),
            AssignOp::Sub => Some(BinOp::Sub),
            AssignOp::Mul => Some(BinOp::Mul),
            AssignOp::Div => Some(BinOp::Div),
            AssignOp::Rem => Some(BinOp::Rem),
            _ => return Err(unsupported("a bit operator", place.span)),
        };
        let Some(value) = self.expr(value)? else {
            return Ok(());
        };
        let rvalue = match op {
            None => Rvalue::Use(value),
            Some(op) => Rvalue::Binary(op, Operand::Local(local), value),
        };
        self.assign(local, rvalue);
        Ok(())
    }

    /// The loop a `break` or `continue` leaves, innermost first.
    fn target(&self, label: Option<&Ident>, stmt: &Stmt) -> Result<usize, Unsupported> {
        self.loops
            .iter()
            .rposition(|l| label.is_none_or(|label| l.label.as_deref() == Some(&label.name)))
            .ok_or_else(|| unsupported("a `break` outside a loop", stmt.span))
    }

    /// `while cond { body }`.
    fn while_(
        &mut self,
        label: Option<&Ident>,
        cond: &Expr,
        body: &Block,
    ) -> Result<(), Unsupported> {
        let head = self.block();
        self.goto(head);
        self.enter(head);
        let Some(cond) = self.expr(cond)? else {
            return Ok(());
        };
        let (inside, exit) = (self.block(), self.block());
        self.terminate(Terminator::Branch {
            cond,
            then: inside,
            else_: exit,
        });
        self.enter(inside);
        self.in_loop(label, head, exit, None, body)?;
        self.enter(exit);
        Ok(())
    }

    /// `loop { body }`, whose value comes from a `break`.
    pub fn loop_(&mut self, expr: &Expr, label: Option<&Ident>, body: &Block) -> Value {
        let ty = self.ty_of(expr)?;
        let result = match ty {
            Some(Ty::Unit) | None => None,
            Some(ty) => Some(self.local(ty, None)),
        };
        let (head, exit) = (self.block(), self.block());
        self.goto(head);
        self.enter(head);
        self.in_loop(label, head, exit, result, body)?;
        if ty.is_none() {
            // Nothing breaks out: control never gets past the loop.
            return Ok(None);
        }
        self.enter(exit);
        Ok(Some(result.map_or_else(unit, Operand::Local)))
    }

    /// A loop's body, then back to `head`.
    fn in_loop(
        &mut self,
        label: Option<&Ident>,
        head: super::BlockId,
        exit: super::BlockId,
        result: Option<Local>,
        body: &Block,
    ) -> Result<(), Unsupported> {
        self.loops.push(Loop {
            label: label.map(|l| l.name.clone()),
            exit,
            head,
            result,
        });
        self.scoped(body)?;
        self.goto(head);
        self.loops.pop();
        Ok(())
    }

    /// `if cond { then } else { … }`, as a statement or a value.
    pub fn if_(&mut self, expr: &Expr, cond: &Expr, then: &Block, else_: Option<&Expr>) -> Value {
        let ty = self.ty_of(expr)?;
        let Some(cond) = self.expr(cond)? else {
            return Ok(None);
        };
        let result = match ty {
            Some(Ty::Unit) | None => None,
            Some(ty) => Some(self.local(ty, None)),
        };
        let (yes, no, join) = (self.block(), self.block(), self.block());
        self.terminate(Terminator::Branch {
            cond,
            then: yes,
            else_: no,
        });
        self.enter(yes);
        let value = self.scoped(then)?;
        self.arm_end(value, result, join);
        self.enter(no);
        let value = match else_ {
            Some(else_) => self.expr(else_)?,
            None => Some(unit()),
        };
        self.arm_end(value, result, join);
        if ty.is_none() {
            return Ok(None);
        }
        self.enter(join);
        Ok(Some(result.map_or_else(unit, Operand::Local)))
    }

    /// The end of an arm: its value into `result`, then on to `join`.
    fn arm_end(&mut self, value: Option<Operand>, result: Option<Local>, join: super::BlockId) {
        if let (Some(value), Some(result)) = (value, result) {
            self.assign(result, Rvalue::Use(value));
        }
        self.goto(join);
    }

    /// `lhs && rhs` (`and`) or `lhs || rhs`: `rhs` runs only when it decides.
    pub fn short_circuit(&mut self, and: bool, lhs: &Expr, rhs: &Expr) -> Value {
        let Some(a) = self.expr(lhs)? else {
            return Ok(None);
        };
        let result = self.local(Ty::Bool, None);
        let (right, decided, join) = (self.block(), self.block(), self.block());
        let (then, else_) = if and {
            (right, decided)
        } else {
            (decided, right)
        };
        self.terminate(Terminator::Branch {
            cond: a,
            then,
            else_,
        });
        self.enter(decided);
        self.assign(result, Rvalue::Use(Operand::Const(Const::Bool(!and))));
        self.goto(join);
        self.enter(right);
        if let Some(b) = self.expr(rhs)? {
            self.assign(result, Rvalue::Use(b));
            self.goto(join);
        }
        self.enter(join);
        Ok(Some(Operand::Local(result)))
    }
}
