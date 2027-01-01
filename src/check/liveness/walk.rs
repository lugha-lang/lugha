//! The walk behind move on last use: every store site of a body, in
//! evaluation order, with the loops around it (`check::liveness` decides each move).

use std::collections::HashMap;

use super::{Dead, Frame, Holds, Liveness, Mention};
use crate::ast::{Block, Expr, ExprId, ExprKind, ForIter, Part, SelectKind, Stmt, StmtKind};
use crate::span::Span;

pub(super) struct Walk<'a> {
    pub(super) mentions: &'a HashMap<ExprId, Mention>,
    /// Where each binding is mentioned, in order.
    pub(super) positions: HashMap<Span, Vec<usize>>,
    /// The function each call calls, for keeping through hand-ons.
    pub(super) callees: &'a HashMap<ExprId, String>,
    /// The chosen calls of brace literals built as collections.
    pub(super) collections: &'a std::collections::HashSet<ExprId>,
    /// What a value may hold: only values holding arrays make a parameter
    /// kept in codegen's tables, any holding counts in the MIR's.
    pub(super) holds: &'a dyn Fn(ExprId) -> Holds,
    /// The loops enclosing the current point.
    pub(super) loops: Vec<Span>,
    /// How many closures enclose the current point.
    pub(super) closures: usize,
    /// Enclosing `b = …` statements: `b`'s declaration, where the value
    /// ends, and the closure depth of the statement.
    pub(super) overwrites: Vec<(Span, usize, usize)>,
    /// The function being walked.
    pub(super) frame: Option<Frame>,
    /// Where each enclosing block ends, innermost last: a deferred
    /// statement runs there.
    pub(super) block_ends: Vec<usize>,
    /// Locals an earlier argument or operand still holds, read but not yet
    /// passed: nothing reading them before their call or operator runs is
    /// their last use.
    pub(super) held: Vec<Span>,
    pub(super) out: Liveness,
}

impl Walk<'_> {
    pub(super) fn block(&mut self, block: &Block) {
        self.block_ends.push(block.span.end);
        for stmt in &block.stmts {
            self.stmt(stmt);
        }
        if let Some(tail) = &block.tail {
            self.expr(tail);
        }
        self.block_ends.pop();
        self.last_mentions(block);
    }

    /// Records the arms of a match on `scrutinee` that never mention it,
    /// when it is a plain local.
    fn borrowing(&mut self, scrutinee: &Expr, arms: &[crate::ast::Arm]) {
        let Some(mention) = self.mentions.get(&scrutinee.id) else {
            return;
        };
        let at = self.positions.get(&mention.decl);
        for arm in arms {
            let inside = |p: &usize| arm.span.start <= *p && *p < arm.span.end;
            if !at.is_some_and(|ps| ps.iter().any(inside)) {
                self.out.borrowing_arms.insert(arm.body.span);
            }
        }
    }

    /// Records, for each `let` local `block` declares, the statement of
    /// `block` holding its last mention (its own `let` if it has none),
    /// when later statements or a tail follow that one. A mention in a
    /// `defer` counts at the block's end; one in the tail leaves the local
    /// to the block. A local shadowed up to that statement is left too:
    /// its name would find the newer one.
    fn last_mentions(&mut self, block: &Block) {
        let stmts = &block.stmts;
        for (j, stmt) in stmts.iter().enumerate() {
            let StmtKind::Let { name, .. } = &stmt.kind else {
                continue;
            };
            let last = self
                .positions
                .get(&name.span)
                .and_then(|p| p.last().copied());
            let i = match last {
                None => j,
                Some(at) => match stmts[j..]
                    .iter()
                    .position(|s| s.span.start <= at && at < s.span.end)
                {
                    Some(k) => j + k,
                    None => continue,
                },
            };
            if i + 1 == stmts.len() && block.tail.is_none() {
                continue;
            }
            let shadowed = stmts[j + 1..=i]
                .iter()
                .any(|s| matches!(&s.kind, StmtKind::Let { name: n, .. } if n.name == name.name));
            if !shadowed {
                self.out
                    .dead_after
                    .entry(stmts[i].span)
                    .or_default()
                    .push(name.name.clone());
            }
        }
    }

    /// `defer e;`: `e` runs when its block ends, after
    /// everything written below it, so each local it mentions is also
    /// mentioned at the block's end and nothing below hands it over.
    fn deferred(&mut self, e: &Stmt) {
        let end = *self.block_ends.last().expect("a statement is in a block");
        for m in self.mentions.values() {
            if e.span.start <= m.at && m.at < e.span.end {
                let list = self.positions.entry(m.decl).or_default();
                list.push(end);
                list.sort_unstable();
            }
        }
        self.stmt(e);
    }

    fn stmt(&mut self, stmt: &Stmt) {
        match &stmt.kind {
            StmtKind::Let { init, .. } => self.store(init),
            StmtKind::Assign {
                place, value, op, ..
            } => {
                self.expr(place);
                // `b = …` overwrites `b` whole.
                let whole = match (&place.kind, op) {
                    (ExprKind::Name(_), crate::ast::AssignOp::Assign) => {
                        self.mentions.get(&place.id)
                    }
                    _ => None,
                };
                if let Some(m) = whole {
                    self.overwrites
                        .push((m.decl, value.span.end, self.closures));
                }
                self.store(value);
                if whole.is_some() {
                    self.overwrites.pop();
                }
            }
            StmtKind::Expr { expr, .. } => self.expr(expr),
            StmtKind::Return(value) => value.iter().for_each(|v| self.result(v)),
            StmtKind::While { cond, body, .. } => {
                self.loops.push(stmt.span);
                self.expr(cond);
                self.block(body);
                self.loops.pop();
            }
            // The scrutinee is read, as a `match`'s is.
            StmtKind::WhileLet {
                scrutinee, body, ..
            } => {
                self.loops.push(stmt.span);
                self.expr(scrutinee);
                self.block(body);
                self.loops.pop();
            }
            StmtKind::LetElse { init, else_, .. } => {
                self.expr(init);
                if let Some(e) = else_ {
                    self.block(e);
                }
            }
            StmtKind::For { iter, body, .. } => {
                // `for x of e` stores `e` in the loop's own local, once,
                // before the loop: its last use there hands it over.
                if let ForIter::Array(xs) = iter {
                    self.store(xs);
                }
                // The bounds are evaluated once, but counting them as
                // inside the loop only errs towards copying.
                self.loops.push(stmt.span);
                match iter {
                    ForIter::Range { start, end, .. } => {
                        self.expr(start);
                        self.expr(end);
                    }
                    ForIter::Array(_) => {}
                    ForIter::MutOf(xs) => self.expr(xs),
                }
                self.block(body);
                self.loops.pop();
            }
            StmtKind::Defer(inner) => self.deferred(inner),
            // A loop's value is stored where the loop's result goes.
            StmtKind::Break { value, .. } => value.iter().for_each(|v| self.store(v)),
            StmtKind::Continue { .. } => {}
        }
    }

    /// A value stored into a new place (a copy site): a move if it can be.
    fn store(&mut self, value: &Expr) {
        match self.dead_after(value) {
            Dead::Local => {
                self.out.moves.insert(value.id);
            }
            Dead::Param(slot, holds) => {
                let frame = self.frame.as_mut().expect("parameters are a frame's");
                frame.kept_any_type[slot] |= holds >= Holds::Counts;
                if holds == Holds::Arrays {
                    self.out.param_moves.insert(value.id);
                    frame.kept[slot] = true;
                }
            }
            Dead::No => {}
        }
        self.expr(value);
    }

    /// A function's result: stored by its caller. Only a parameter can
    /// move here (an owned local's result already moves).
    pub(super) fn result(&mut self, value: &Expr) {
        if self.closures == 0
            && let Dead::Param(slot, holds) = self.dead_after(value)
        {
            let frame = self.frame.as_mut().expect("parameters are a frame's");
            frame.kept_any_type[slot] |= holds >= Holds::Counts;
            if holds == Holds::Arrays {
                self.out.param_moves.insert(value.id);
                frame.kept[slot] = true;
            }
        }
        self.expr(value);
    }

    /// An argument (or receiver, `slot` 0 of a method) of `call`: handed
    /// over on its root's last use.
    /// Notes that `value`, once read, holds its root local until the
    /// enclosing call or operator runs, unless reading it handed it over.
    fn hold(&mut self, value: &Expr) {
        if self.out.hands.contains(&value.id) || self.out.param_hands.contains(&value.id) {
            return;
        }
        if let Some(root) = super::root(value)
            && let Some(mention) = self.mentions.get(&root.id)
        {
            self.held.push(mention.decl);
        }
    }

    fn argument(&mut self, call: &Expr, slot: usize, value: &Expr) {
        match self.dead_after(value) {
            Dead::Local => {
                self.out.hands.insert(value.id);
            }
            Dead::Param(mine, holds) => {
                if holds == Holds::Arrays {
                    self.out.param_hands.insert(value.id);
                }
                let callee = self.callees.get(&call.id).cloned().unwrap_or_default();
                let frame = self.frame.as_mut().expect("parameters are a frame's");
                frame.passed.push((mine, callee, slot, value.id, holds));
            }
            Dead::No => {}
        }
        self.expr(value);
    }

    fn expr(&mut self, expr: &Expr) {
        match &expr.kind {
            ExprKind::Array(elements) | ExprKind::Tuple(elements) => {
                elements.iter().for_each(|e| self.store(e))
            }
            // `out place`: the place C fills, written after the call.
            ExprKind::Pass(_, place) => self.expr(place),
            // `Map { k: v }`: the call it stands for, its arrays stored.
            ExprKind::StructLit(lit)
                if let Some(call) = lit.collection.as_deref().and_then(|c| {
                    [&c.entries, &c.items]
                        .into_iter()
                        .flatten()
                        .find(|call| self.collections.contains(&call.id))
                }) =>
            {
                self.expr(call)
            }
            ExprKind::StructLit(lit) => {
                lit.fields.iter().for_each(|(_, e)| self.store(e));
                // Its unwritten fields are stored too: copied from a place, moved on its last use.
                lit.base.iter().for_each(|e| self.store(e));
            }
            ExprKind::Unary(_, e) | ExprKind::Cast(e, _) | ExprKind::Field(e, _) => self.expr(e),
            ExprKind::Binary(_, _, a, b) | ExprKind::Index(a, _, b) | ExprKind::Repeat(a, b) => {
                let mark = self.held.len();
                self.expr(a);
                self.hold(a);
                self.expr(b);
                self.held.truncate(mark);
            }
            ExprKind::Call(callee, args) => {
                // `xs.push(v)` stores `v`; for a user `push` the mark is unused.
                let push = matches!(&callee.kind, ExprKind::Field(_, m) if m.name == "push");
                // A receiver is a method's slot 0; a module or type name has no mention.
                let receiver = match &callee.kind {
                    ExprKind::Field(base, _) if !push => Some(base),
                    _ => None,
                };
                // Each argument read holds its local until the call is made.
                let mark = self.held.len();
                match receiver {
                    Some(base) => {
                        self.argument(expr, 0, base);
                        self.hold(base);
                    }
                    None => self.expr(callee),
                }
                // A method's arguments come after its receiver; `m.f(…)` and
                // `T.f(…)` name a module or type, never a local. A wrong slot
                // could only cost marks: codegen decides from the callee.
                let first = usize::from(receiver.is_some_and(|b| {
                    !matches!(b.kind, ExprKind::Name(_)) || self.mentions.contains_key(&b.id)
                }));
                for (i, a) in args.iter().enumerate() {
                    if push {
                        self.store(a)
                    } else {
                        self.argument(expr, first + i, a)
                    }
                    self.hold(a);
                }
                self.held.truncate(mark);
            }
            ExprKind::If { cond, then, else_ } => {
                self.expr(cond);
                self.block(then);
                else_.iter().for_each(|e| self.expr(e));
            }
            ExprKind::IfLet(parts) => {
                self.expr(&parts.scrutinee);
                self.block(&parts.then);
                parts.else_.iter().for_each(|e| self.expr(e));
            }
            ExprKind::Block(block) => self.block(block),
            // Labelled jumps need nothing more: a local moves only when it is
            // declared inside every enclosing loop (`check::liveness`), so any jump
            // runs its declaration again first.
            ExprKind::Loop { body, .. } => {
                self.loops.push(expr.span);
                self.block(body);
                self.loops.pop();
            }
            // A closure's own lets can move; captures never do (`Binding::Param`).
            ExprKind::Closure(c) => {
                self.closures += 1;
                self.block(&c.body);
                self.closures -= 1;
            }
            ExprKind::Try(e) => self.expr(e),
            ExprKind::Match(scrutinee, arms) => {
                self.borrowing(scrutinee, arms);
                self.expr(scrutinee);
                arms.iter().for_each(|arm| self.expr(&arm.body));
            }
            // What a green thread runs is a closure.
            ExprKind::Spawn(scope, closure) => {
                scope.iter().for_each(|s| self.expr(s));
                self.expr(closure)
            }
            ExprKind::Scope(scope) => {
                // Its settings are read as it starts.
                for w in &scope.words {
                    w.arg.iter().for_each(|a| self.expr(a));
                }
                self.block(&scope.body)
            }
            ExprKind::Shield(block) => self.block(block),
            ExprKind::Select(arms) => {
                for arm in arms {
                    match &arm.kind {
                        SelectKind::Recv { call, .. } => self.expr(call),
                        // A sent value is stored in the channel.
                        SelectKind::Send(call) => {
                            if let ExprKind::Call(callee, args) = &call.kind {
                                self.expr(callee);
                                args.iter().for_each(|a| self.store(a));
                            }
                        }
                        SelectKind::After(ms) => self.expr(ms),
                        SelectKind::Default(_) => {}
                    }
                    self.expr(&arm.body);
                }
            }
            // Interpolated values are read, like any other mention.
            ExprKind::Interp(parts, _) => parts
                .iter()
                .filter_map(Part::expr)
                .for_each(|e| self.expr(e)),
            ExprKind::Format(call) => call.args.iter().for_each(|e| self.expr(e)),
            ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::Char(_)
            | ExprKind::Str(_)
            | ExprKind::Bool(_)
            | ExprKind::Name(_) => {}
        }
    }
}
