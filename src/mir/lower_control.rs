//! Lowering control flow: blocks, statements, `if`, `while`, `loop`,
//! `break`, `continue`, `return`, and `&&`/`||` as branches.

use super::lower::{Lowerer, unit, unsupported};
use super::lower_expr::Value;
use super::{
    BinOp, Const, IntTy, Local, Operand, Place, Projection, Rvalue, Terminator, Ty, Unsupported,
};
use crate::ast::{AssignOp, Block, Expr, ForIter, Ident, Stmt, StmtKind};

/// A loop being lowered: where `break` and `continue` go.
pub(super) struct Loop {
    pub label: Option<String>,
    pub exit: super::BlockId,
    pub head: super::BlockId,
    /// Where `break value` puts its value; `None` for a loop without one.
    pub result: Option<Local>,
    /// How many blocks of pending defers enclose the loop: a jump out of
    /// its body runs those opened inside it.
    pub defers: usize,
}

impl Lowerer<'_> {
    /// A block's statements and tail, in a scope of its own.
    pub fn scoped(&mut self, block: &Block) -> Value {
        self.scopes.push(Vec::new());
        let value = self.block_value(block);
        self.keep_receivers(self.scopes.len() - 1);
        self.scopes.pop();
        value
    }

    /// A block's statements and tail, in the current scope.
    pub fn block_value(&mut self, block: &Block) -> Value {
        self.defers.push(Vec::new());
        let value = self.block_inner(block);
        self.close_defers(value)
    }

    /// [`Self::block_value`] before its defers run.
    pub(super) fn block_inner<'b>(
        &mut self,
        block: &'b Block,
    ) -> Result<Option<(Operand, Option<&'b Expr>)>, Unsupported> {
        for stmt in &block.stmts {
            self.stmt(stmt)?;
            if self.current.is_none() {
                return Ok(None);
            }
        }
        match &block.tail {
            Some(tail) => Ok(self.expr(tail)?.map(|v| (v, Some(&**tail)))),
            None => Ok(Some((unit(), None))),
        }
    }

    /// One statement.
    pub fn stmt(&mut self, stmt: &Stmt) -> Result<(), Unsupported> {
        match &stmt.kind {
            StmtKind::Let { name, init, .. } => {
                if let Some(value) = self.expr(init)? {
                    let ty = self.value_ty(init)?;
                    let local = self.local(ty, Some(name.name.clone()));
                    self.assign_local(local, Rvalue::Use(value));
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
                    self.assign_local(Local(0), Rvalue::Use(value));
                    self.run_defers(0)?;
                    self.keep_receivers(0);
                    if self.current.is_some() {
                        self.terminate(Terminator::Return);
                    }
                }
            }
            StmtKind::Break { label, value } => {
                let target = self.target(label.as_ref(), stmt)?;
                if let Some(value) = value {
                    let Some(value) = self.expr(value)? else {
                        return Ok(());
                    };
                    if let Some(result) = self.loops[target].result {
                        self.assign_local(result, Rvalue::Use(value));
                    }
                }
                self.run_defers(self.loops[target].defers)?;
                self.goto(self.loops[target].exit);
            }
            StmtKind::Continue { label } => {
                let target = self.target(label.as_ref(), stmt)?;
                self.run_defers(self.loops[target].defers)?;
                self.goto(self.loops[target].head);
            }
            StmtKind::WhileLet {
                label,
                pattern,
                scrutinee,
                body,
            } => self.while_let(label.as_ref(), pattern, scrutinee, body)?,
            StmtKind::LetElse {
                pattern,
                init,
                else_,
            } => self.let_else(pattern, init, else_.as_deref())?,
            StmtKind::For {
                label,
                var,
                iter:
                    ForIter::Range {
                        start,
                        end,
                        inclusive,
                    },
                body,
            } => self.for_range(label.as_ref(), var, (start, end, *inclusive), body)?,
            StmtKind::For {
                label,
                var,
                iter: ForIter::Array(array),
                body,
            } => self.for_of(label.as_ref(), var, array, body)?,
            StmtKind::For {
                label,
                var,
                iter: ForIter::MutOf(array),
                body,
            } => self.for_of_mut(label.as_ref(), var, array, body)?,
            StmtKind::Defer(deferred) => self.defer_stmt(deferred)?,
        }
        Ok(())
    }

    /// `place = v` or `place op= v`: a local, or a field or element in one.
    fn assign_stmt(&mut self, op: AssignOp, place: &Expr, value: &Expr) -> Result<(), Unsupported> {
        let op = match op {
            AssignOp::Assign => None,
            AssignOp::Add => Some(BinOp::Add),
            AssignOp::Sub => Some(BinOp::Sub),
            AssignOp::Mul => Some(BinOp::Mul),
            AssignOp::Div => Some(BinOp::Div),
            AssignOp::Rem => Some(BinOp::Rem),
            AssignOp::BitAnd => Some(BinOp::BitAnd),
            AssignOp::BitOr => Some(BinOp::BitOr),
            AssignOp::BitXor => Some(BinOp::BitXor),
            AssignOp::Shl => Some(BinOp::Shl),
            AssignOp::Shr => Some(BinOp::Shr),
        };
        if let Some(op) = op
            && let Some(done) = self.compound_operator(op, place, value)
        {
            return done;
        }
        let Some(value) = self.expr(value)? else {
            return Ok(());
        };
        let Some(target) = self.place_of(place)? else {
            return Ok(());
        };
        let rvalue = match op {
            None => Rvalue::Use(value),
            Some(op) => {
                let ty = self.value_ty(place)?;
                let current = Operand::Place(target.clone());
                if matches!(ty, Ty::Str | Ty::Array(_)) {
                    // `s += t` is `s = s + t`, and `xs += ys` likewise.
                    Rvalue::Concat(current, value)
                } else {
                    Rvalue::Binary(op, ty, current, value)
                }
            }
        };
        self.assign(target, rvalue);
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
        self.tick();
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

    /// `for var in start..end { body }` (`..=` when `inclusive`), as
    /// compiled code runs it: both ends evaluated once, the test at the
    /// head, `continue` to the step, and `..=` leaving at `end` before it
    /// would add past it.
    fn for_range(
        &mut self,
        label: Option<&Ident>,
        var: &Ident,
        (start, end, inclusive): (&Expr, &Expr, bool),
        body: &Block,
    ) -> Result<(), Unsupported> {
        let int = [start, end]
            .iter()
            .find_map(|e| match self.ty_of(e) {
                Ok(Some(Ty::Int(int))) => Some(int),
                _ => None,
            })
            .ok_or_else(|| unsupported("a range of this type", start.span))?;
        let ty = Ty::Int(int);
        let Some(first) = self.expr(start)? else {
            return Ok(());
        };
        let counter = self.local(ty.clone(), None);
        self.assign_local(counter, Rvalue::Use(first));
        let Some(last) = self.expr(end)? else {
            return Ok(());
        };
        let limit = self.local(ty.clone(), None);
        self.assign_local(limit, Rvalue::Use(last));
        let (counter_op, limit_op) = (Operand::local(counter), Operand::local(limit));

        let head = self.block();
        self.goto(head);
        self.enter(head);
        self.tick();
        let more = self.local(Ty::Bool, None);
        let test = if inclusive { BinOp::Le } else { BinOp::Lt };
        self.assign_local(
            more,
            Rvalue::Binary(test, ty.clone(), counter_op.clone(), limit_op.clone()),
        );
        let (inside, step, exit) = (self.block(), self.block(), self.block());
        self.terminate(Terminator::Branch {
            cond: Operand::local(more),
            then: inside,
            else_: exit,
        });

        self.enter(inside);
        self.scopes.push(Vec::new());
        let each = self.local(ty.clone(), Some(var.name.clone()));
        self.assign_local(each, Rvalue::Use(counter_op.clone()));
        self.bind(&var.name, each);
        let looped = self.in_loop(label, step, exit, None, body);
        self.scopes.pop();
        looped?;

        self.enter(step);
        if inclusive {
            let at_end = self.local(Ty::Bool, None);
            self.assign_local(
                at_end,
                Rvalue::Binary(BinOp::Eq, ty.clone(), counter_op.clone(), limit_op),
            );
            let add = self.block();
            self.terminate(Terminator::Branch {
                cond: Operand::local(at_end),
                then: exit,
                else_: add,
            });
            self.enter(add);
        }
        // Can't overflow: the head's test held, and `..=` left at `end`.
        let one = Operand::Const(Const::Int(1, int));
        self.assign_local(counter, Rvalue::Binary(BinOp::Add, ty, counter_op, one));
        self.goto(head);
        self.enter(exit);
        Ok(())
    }

    /// `for var of array { body }`: the array evaluated once and kept in a
    /// local of its own, then each element by index, `continue` to the step.
    fn for_of(
        &mut self,
        label: Option<&Ident>,
        var: &Ident,
        array: &Expr,
        body: &Block,
    ) -> Result<(), Unsupported> {
        let element = match &self.checked_ty(array) {
            crate::check::Type::Chan(crate::check::End::Recv, element) => {
                let element = self.convert_value(element, array.span)?;
                return self.for_of_receiver(label, var, array, element, body);
            }
            crate::check::Type::Array(element)
                if !self.checked.iterations.contains_key(&array.id) =>
            {
                self.convert_value(element, array.span)?
            }
            _ => return Err(unsupported("`for … of` over an iterator", array.span)),
        };
        let Some(op) = self.expr(array)? else {
            return Ok(());
        };
        let array_ty = self.value_ty(array)?;
        let items = self.local(array_ty, None);
        self.assign_local(items, Rvalue::Use(op));
        let int = IntTy {
            bits: 64,
            signed: true,
        };
        let i64_ty = Ty::Int(int);
        let len = self.temp(i64_ty.clone(), Rvalue::Len(Place::local(items)));
        let counter = self.local(i64_ty.clone(), None);
        self.assign_local(counter, Rvalue::Use(Operand::Const(Const::Int(0, int))));

        let head = self.block();
        self.goto(head);
        self.enter(head);
        self.tick();
        let more = self.temp(
            Ty::Bool,
            Rvalue::Binary(BinOp::Lt, i64_ty.clone(), Operand::local(counter), len),
        );
        let (inside, step, exit) = (self.block(), self.block(), self.block());
        self.terminate(Terminator::Branch {
            cond: more,
            then: inside,
            else_: exit,
        });

        self.enter(inside);
        self.scopes.push(Vec::new());
        let each = self.local(element, Some(var.name.clone()));
        let at = Place::local(items).project(Projection::Index(counter));
        self.assign_local(each, Rvalue::Use(Operand::Place(at)));
        self.bind(&var.name, each);
        let looped = self.in_loop(label, step, exit, None, body);
        self.scopes.pop();
        looped?;

        self.enter(step);
        let one = Operand::Const(Const::Int(1, int));
        self.assign_local(
            counter,
            Rvalue::Binary(BinOp::Add, i64_ty, Operand::local(counter), one),
        );
        self.goto(head);
        self.enter(exit);
        Ok(())
    }

    /// `loop { body }`, whose value comes from a `break`.
    pub fn loop_(&mut self, expr: &Expr, label: Option<&Ident>, body: &Block) -> Value {
        let ty = self.ty_of(expr)?;
        let result = match &ty {
            Some(Ty::Unit) | None => None,
            Some(ty) => Some(self.local(ty.clone(), None)),
        };
        let (head, exit) = (self.block(), self.block());
        self.goto(head);
        self.enter(head);
        self.tick();
        self.in_loop(label, head, exit, result, body)?;
        if ty.is_none() {
            // Nothing breaks out: control never gets past the loop.
            return Ok(None);
        }
        self.enter(exit);
        Ok(Some(result.map_or_else(unit, Operand::local)))
    }

    /// A loop's body, then back to `head`.
    pub(super) fn in_loop(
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
            defers: self.defers.len(),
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
        let result = match &ty {
            Some(Ty::Unit) | None => None,
            Some(ty) => Some(self.local(ty.clone(), None)),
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
        Ok(Some(result.map_or_else(unit, Operand::local)))
    }

    /// The end of an arm: its value into `result`, then on to `join`.
    pub(super) fn arm_end(
        &mut self,
        value: Option<Operand>,
        result: Option<Local>,
        join: super::BlockId,
    ) {
        if let (Some(value), Some(result)) = (value, result) {
            self.assign_local(result, Rvalue::Use(value));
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
        self.assign_local(result, Rvalue::Use(Operand::Const(Const::Bool(!and))));
        self.goto(join);
        self.enter(right);
        if let Some(b) = self.expr(rhs)? {
            self.assign_local(result, Rvalue::Use(b));
            self.goto(join);
        }
        self.enter(join);
        Ok(Some(Operand::local(result)))
    }
}
