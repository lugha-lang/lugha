//! Lowering a checked program to MIR: `main` and every function it
//! reaches, each to a [`Body`]. Expressions are in `lower_expr`, control
//! flow in `lower_control`.

use std::collections::HashMap;

use super::{
    Block, BlockId, Body, Const, IntTy, Local, LocalDecl, Operand, Rvalue, Statement, Terminator,
    Ty, Unsupported,
};
use crate::ast::{Expr, ExprKind, FunDecl, Item};
use crate::check::{Checked, Type, Unit, qualify};
use crate::span::Span;

/// `main` and every function it reaches, `main` first, each lowered to a
/// body.
///
/// # Errors
///
/// The first construct the MIR can't lower yet, with its span.
pub fn lower(units: &[Unit], checked: &Checked) -> Result<Vec<Body>, Unsupported> {
    let mut funs: HashMap<String, &FunDecl> = HashMap::new();
    for unit in units.iter().filter(|u| !is_library(u)) {
        for item in &unit.program.items {
            if let Item::Fun(f) = item
                && f.test.is_none()
            {
                funs.insert(qualify(unit.path, &f.name.name), f);
            }
        }
    }
    if !funs.contains_key("main") {
        return Err(Unsupported {
            what: "a program without `main`".to_string(),
            span: Span { start: 0, end: 0 },
        });
    }
    let mut bodies = Vec::new();
    let mut queue = vec!["main".to_string()];
    let mut seen: Vec<String> = queue.clone();
    while let Some(key) = queue.pop() {
        let decl = funs[&key];
        let mut lowerer = Lowerer::new(checked, &funs);
        let body = lowerer.function(&key, decl)?;
        for called in lowerer.called {
            if !seen.contains(&called) {
                seen.push(called.clone());
                queue.insert(0, called);
            }
        }
        bodies.push(body);
    }
    Ok(bodies)
}

/// The prelude and std: compiled only where reached, and not lowered.
fn is_library(unit: &Unit) -> bool {
    (unit.path.len() == 1 && unit.path[0] == crate::modules::PRELUDE_PATH)
        || unit.path.first().is_some_and(|p| p == "std")
}

/// A loop being lowered: where `break` and `continue` go.
pub(super) struct Loop {
    pub label: Option<String>,
    pub exit: BlockId,
    pub head: BlockId,
    /// Where `break value` puts its value; `None` for a loop without one.
    pub result: Option<Local>,
}

/// The state of lowering one function.
pub(super) struct Lowerer<'a> {
    pub checked: &'a Checked,
    pub funs: &'a HashMap<String, &'a FunDecl>,
    pub locals: Vec<LocalDecl>,
    /// Blocks being built: a block gets its terminator when it ends.
    pub blocks: Vec<(Vec<Statement>, Option<Terminator>)>,
    /// The block statements go into; `None` after control has left (a
    /// `return`, `break` or `continue`), where what follows is dead.
    pub current: Option<BlockId>,
    /// Names in scope, innermost last.
    pub scopes: Vec<Vec<(String, Local)>>,
    pub loops: Vec<Loop>,
    /// The functions this one calls, in order.
    pub called: Vec<String>,
}

impl<'a> Lowerer<'a> {
    fn new(checked: &'a Checked, funs: &'a HashMap<String, &'a FunDecl>) -> Self {
        Lowerer {
            checked,
            funs,
            locals: Vec::new(),
            blocks: Vec::new(),
            current: None,
            scopes: vec![Vec::new()],
            loops: Vec::new(),
            called: Vec::new(),
        }
    }

    /// Lowers function `decl`, whose key is `key`.
    fn function(&mut self, key: &str, decl: &FunDecl) -> Result<Body, Unsupported> {
        if !decl.type_params.is_empty() {
            return Err(unsupported("a generic function", decl.name.span));
        }
        let ret = match &decl.ret {
            Some(t) => self.written(t)?,
            None => Ty::Unit,
        };
        self.local(ret, None);
        for param in &decl.params {
            let ty = self.written(&param.ty)?;
            let local = self.local(ty, Some(param.name.name.clone()));
            self.bind(&param.name.name, local);
        }
        let entry = self.block();
        self.current = Some(entry);
        if let Some(value) = self.block_value(&decl.body)? {
            self.assign(Local(0), Rvalue::Use(value));
            self.terminate(Terminator::Return);
        }
        Ok(Body {
            name: key.to_string(),
            params: decl.params.len() as u32,
            locals: std::mem::take(&mut self.locals),
            blocks: self.finish(),
        })
    }

    /// The blocks reachable from `bb0`, renumbered in order.
    fn finish(&mut self) -> Vec<Block> {
        let mut order = vec![0usize];
        let mut index: HashMap<usize, u32> = HashMap::from([(0, 0)]);
        let mut i = 0;
        while i < order.len() {
            if let Some(t) = &self.blocks[order[i]].1 {
                for next in t.successors() {
                    let next = next.0 as usize;
                    if let std::collections::hash_map::Entry::Vacant(slot) = index.entry(next) {
                        slot.insert(order.len() as u32);
                        order.push(next);
                    }
                }
            }
            i += 1;
        }
        let renumber = |b: BlockId| BlockId(index[&(b.0 as usize)]);
        order
            .iter()
            .map(|&b| {
                let (statements, terminator) = std::mem::take(&mut self.blocks[b]);
                let terminator = match terminator
                    .expect("lowering ends every block control reaches with a terminator")
                {
                    Terminator::Goto(t) => Terminator::Goto(renumber(t)),
                    Terminator::Branch { cond, then, else_ } => Terminator::Branch {
                        cond,
                        then: renumber(then),
                        else_: renumber(else_),
                    },
                    Terminator::Call {
                        callee,
                        args,
                        dest,
                        next,
                    } => Terminator::Call {
                        callee,
                        args,
                        dest,
                        next: renumber(next),
                    },
                    Terminator::Return => Terminator::Return,
                };
                Block {
                    statements,
                    terminator,
                }
            })
            .collect()
    }

    /// A new local of type `ty`.
    pub fn local(&mut self, ty: Ty, name: Option<String>) -> Local {
        self.locals.push(LocalDecl { ty, name });
        Local(self.locals.len() as u32 - 1)
    }

    /// A new, empty block.
    pub fn block(&mut self) -> BlockId {
        self.blocks.push((Vec::new(), None));
        BlockId(self.blocks.len() as u32 - 1)
    }

    /// `local = rvalue` in the current block.
    pub fn assign(&mut self, local: Local, rvalue: Rvalue) {
        let current = self.current.expect("statements go only where control is");
        self.blocks[current.0 as usize]
            .0
            .push(Statement::Assign(local, rvalue));
    }

    /// Ends the current block; control has left until [`Self::enter`].
    pub fn terminate(&mut self, terminator: Terminator) {
        let current = self
            .current
            .take()
            .expect("a block ends only where control is");
        self.blocks[current.0 as usize].1 = Some(terminator);
    }

    /// Continues in `block`.
    pub fn enter(&mut self, block: BlockId) {
        self.current = Some(block);
    }

    /// Ends the current block with a jump to `target`, if control is here.
    pub fn goto(&mut self, target: BlockId) {
        if self.current.is_some() {
            self.terminate(Terminator::Goto(target));
        }
    }

    /// Makes `name` mean `local` in the innermost scope.
    pub fn bind(&mut self, name: &str, local: Local) {
        self.scopes
            .last_mut()
            .expect("a function has a scope")
            .push((name.to_string(), local));
    }

    /// The local `name` means here, innermost first.
    pub fn lookup(&self, name: &str) -> Option<Local> {
        self.scopes
            .iter()
            .rev()
            .flat_map(|s| s.iter().rev())
            .find(|(n, _)| n == name)
            .map(|(_, l)| *l)
    }

    /// The checker's type of `expr`, as a MIR type; `None` for `Never`.
    pub fn ty_of(&self, expr: &Expr) -> Result<Option<Ty>, Unsupported> {
        convert(&self.checked.types[expr.id.0 as usize], expr.span)
    }

    /// The type a written type resolved to.
    fn written(&self, ty: &crate::ast::Type) -> Result<Ty, Unsupported> {
        let resolved = self
            .checked
            .annotations
            .get(&ty.span)
            .expect("the checker resolves every written type");
        convert(resolved, ty.span)?.ok_or_else(|| unsupported("`Never` as a type", ty.span))
    }

    /// `operand` in a fresh local when `later` may change a local before
    /// it is used: the value read now is the one used.
    pub fn settle(&mut self, operand: Operand, later: &[&Expr], ty: Ty) -> Operand {
        match operand {
            Operand::Local(_) if later.iter().any(|e| !is_simple(e)) => {
                let copy = self.local(ty, None);
                self.assign(copy, Rvalue::Use(operand));
                Operand::Local(copy)
            }
            other => other,
        }
    }
}

/// A literal or a name: reading it changes nothing.
fn is_simple(expr: &Expr) -> bool {
    matches!(
        expr.kind,
        ExprKind::Int(_) | ExprKind::Bool(_) | ExprKind::Name(_) | ExprKind::Str(_)
    )
}

/// `ty` as a MIR type: `None` for `Never`.
fn convert(ty: &Type, span: Span) -> Result<Option<Ty>, Unsupported> {
    let int = |bits, signed| Ok(Some(Ty::Int(IntTy { bits, signed })));
    match ty {
        Type::I8 => int(8, true),
        Type::I16 => int(16, true),
        Type::I32 => int(32, true),
        Type::I64 => int(64, true),
        Type::U8 => int(8, false),
        Type::U16 => int(16, false),
        Type::U32 => int(32, false),
        Type::U64 => int(64, false),
        Type::Bool => Ok(Some(Ty::Bool)),
        Type::Unit => Ok(Some(Ty::Unit)),
        Type::Never => Ok(None),
        Type::Struct(key, _) | Type::Interface(key, _) if key == CONSOLE => Ok(Some(Ty::Console)),
        other => Err(unsupported(&format!("a value of type `{other}`"), span)),
    }
}

/// The prelude's `Console`.
pub(super) const CONSOLE: &str = "$prelude.Console";

/// `Unsupported` for `what` at `span`.
pub(super) fn unsupported(what: &str, span: Span) -> Unsupported {
    Unsupported {
        what: what.to_string(),
        span,
    }
}

/// The unit value.
pub(super) fn unit() -> Operand {
    Operand::Const(Const::Unit)
}

#[cfg(test)]
mod tests {
    use crate::mir::test_util::{bodies, lowered};

    #[test]
    fn only_main_and_what_it_reaches_are_lowered() {
        let b = bodies(
            "fun unused(): string = \"x\";\nfun f(): i64 = 1;\nfun main(console: Console) { console.println(f()); }",
        );
        let names: Vec<&str> = b.iter().map(|b| b.name.as_str()).collect();
        assert_eq!(names, ["main", "f"]);
    }

    #[test]
    fn a_struct_literal_is_unsupported_at_its_span() {
        let src = "struct P { x: i64 }\nfun main(console: Console) { let p = P { x: 1 }; }";
        let e = lowered(src).unwrap_err();
        assert_eq!(&src[e.span.start..e.span.end], "P { x: 1 }");
        assert_eq!(e.what, "a struct literal");
    }

    #[test]
    fn main_taking_the_arguments_is_unsupported() {
        let e = lowered("fun main(args: string[]) {}").unwrap_err();
        assert_eq!(e.what, "a value of type `string[]`");
    }

    #[test]
    fn for_of_and_a_float_cast_are_unsupported_at_their_spans() {
        let src = "fun main(console: Console) { let xs = [1, 2]; }";
        assert_eq!(lowered(src).unwrap_err().what, "an array");
        let src = "fun main(console: Console) { let n: u8 = 7; let f = n as f64; }";
        let e = lowered(src).unwrap_err();
        assert_eq!(&src[e.span.start..e.span.end], "n as f64");
        assert_eq!(e.what, "`as` to or from a type other than an integer");
    }
}
