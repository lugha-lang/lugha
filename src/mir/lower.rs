//! Lowering a checked program to MIR: `main` and every function it
//! reaches, each to a [`Body`]. Expressions are in `lower_expr`, control
//! flow in `lower_control`.

use std::collections::HashMap;

use super::{
    Block, BlockId, Body, Const, IntTy, Local, LocalDecl, Operand, Place, Rvalue, Statement,
    Terminator, Ty, Unsupported,
};
use crate::ast::{Expr, ExprKind, FunDecl};
use crate::check::{Checked, Type, Unit};
use crate::span::Span;

/// `main` and every function it reaches, `main` first, each lowered to a
/// body.
///
/// # Errors
///
/// The first construct the MIR can't lower yet, with its span.
pub fn lower(units: &[Unit], checked: &Checked) -> Result<Vec<Body>, Unsupported> {
    let funs = super::lower_calls::callables(units);
    if !funs.contains_key("main") {
        return Err(Unsupported {
            what: "a program without `main`".to_string(),
            span: Span { start: 0, end: 0 },
        });
    }
    let mut bodies = Vec::new();
    // Instances to lower: a function's key and its type arguments.
    let mut queue: Vec<(String, Vec<Type>)> = vec![("main".to_string(), Vec::new())];
    let mut seen = vec!["main".to_string()];
    while let Some((key, args)) = queue.pop() {
        let callable = &funs[&key];
        let decl = callable.decl;
        let mut lowerer = Lowerer::new(checked, &funs);
        // A method's block's parameters come first, then its own.
        let params = callable.block.iter().cloned();
        let params = params.chain(decl.type_params.iter().map(|p| p.name.name.clone()));
        lowerer.subst = params.zip(args.iter().cloned()).collect();
        let receiver = (callable.owner.as_ref())
            .filter(|_| decl.receiver.is_some())
            .map(|(ty, _)| lowerer.concrete(ty));
        let name = super::lower_calls::body_name(&key, callable, &args);
        let body = lowerer.function(&name, decl, receiver)?;
        // The interpreter hands `main` a `Console` and nothing else.
        if key == "main"
            && let Some(p) = (0..decl.params.len()).find(|&i| body.locals[i + 1].ty != Ty::Console)
        {
            return Err(unsupported(
                "`main` taking the program's arguments",
                decl.params[p].name.span,
            ));
        }
        for (key, args) in lowerer.called {
            let name = super::lower_calls::body_name(&key, &funs[&key], &args);
            if !seen.contains(&name) {
                seen.push(name);
                queue.insert(0, (key, args));
            }
        }
        bodies.push(body);
    }
    Ok(bodies)
}

/// The prelude and std: compiled only where reached, and not lowered.
pub(super) fn is_library(unit: &Unit) -> bool {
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
    /// How many blocks of pending defers enclose the loop: a jump out of
    /// its body runs those opened inside it.
    pub defers: usize,
}

/// The state of lowering one function.
pub(super) struct Lowerer<'a> {
    pub checked: &'a Checked,
    pub funs: &'a HashMap<String, super::lower_calls::Callable<'a>>,
    pub locals: Vec<LocalDecl>,
    /// Blocks being built: a block gets its terminator when it ends.
    pub blocks: Vec<(Vec<Statement>, Option<Terminator>)>,
    /// The block statements go into; `None` after control has left (a
    /// `return`, `break` or `continue`), where what follows is dead.
    pub current: Option<BlockId>,
    /// Names in scope, innermost last.
    pub scopes: Vec<Vec<(String, Local)>>,
    pub loops: Vec<Loop>,
    /// The instances this body calls, in order: keys and type arguments.
    pub called: Vec<(String, Vec<Type>)>,
    /// The instance's type parameters, by name, and the types replacing
    /// them: every type lowering reads goes through it.
    pub subst: HashMap<String, Type>,
    /// Locals assigned once, by [`Self::temp`], and never again: a value
    /// read from one can't be changed by what follows.
    pub fixed: std::collections::HashSet<Local>,
    /// The function's return type, as the checker resolved it.
    pub ret: Type,
    /// The `defer`s reached in each block being lowered, innermost last.
    pub defers: Vec<Vec<super::lower_defer::Deferred>>,
    /// Where a panic in the code being lowered goes: the unwind chain of
    /// the defers pending there.
    pub unwind: Option<BlockId>,
    /// True while an unwind chain is lowered: a panic in it ends the run.
    pub unwinding: bool,
    /// Each terminated block's unwind block.
    pub unwinds: HashMap<BlockId, BlockId>,
}

impl<'a> Lowerer<'a> {
    fn new(
        checked: &'a Checked,
        funs: &'a HashMap<String, super::lower_calls::Callable<'a>>,
    ) -> Self {
        Lowerer {
            checked,
            funs,
            locals: Vec::new(),
            blocks: Vec::new(),
            current: None,
            scopes: vec![Vec::new()],
            loops: Vec::new(),
            called: Vec::new(),
            subst: HashMap::new(),
            fixed: std::collections::HashSet::new(),
            ret: Type::Unit,
            defers: Vec::new(),
            unwind: None,
            unwinding: false,
            unwinds: HashMap::new(),
        }
    }

    /// Lowers function `decl`, whose key is `key`.
    fn function(
        &mut self,
        key: &str,
        decl: &FunDecl,
        receiver: Option<Type>,
    ) -> Result<Body, Unsupported> {
        let ret = match &decl.ret {
            Some(t) => {
                self.ret = self.concrete(&self.checked.annotations[&t.span]);
                self.written(t)?
            }
            None => Ty::Unit,
        };
        self.local(ret, None);
        // `mut self` and `mut` parameters hold their caller's lent value.
        let mut mutable = Vec::new();
        if let Some(ty) = receiver {
            let local = self.local(
                self.convert_value(&ty, decl.name.span)?,
                Some("self".into()),
            );
            self.bind("self", local);
            mutable.extend(decl.receiver.as_ref().filter(|r| r.mutable).map(|_| local));
        }
        for param in &decl.params {
            let ty = self.written(&param.ty)?;
            let local = self.local(ty, Some(param.name.name.clone()));
            self.bind(&param.name.name, local);
            match &param.mode {
                Some((crate::ast::PassMode::Mut, _)) => mutable.push(local),
                Some((_, at)) => return Err(unsupported("a parameter passed to C", *at)),
                None => {}
            }
        }
        let entry = self.block();
        self.current = Some(entry);
        if let Some(value) = self.block_value(&decl.body)? {
            self.assign_local(Local(0), Rvalue::Use(value));
            self.terminate(Terminator::Return);
        }
        let locals = std::mem::take(&mut self.locals);
        // A call's return address and saved registers, then its locals.
        let frame_bytes = 32 + locals.iter().map(|l| self.bytes(&l.ty)).sum::<u64>();
        let mut body = Body {
            name: key.to_string(),
            params: (decl.params.len() + usize::from(decl.receiver.is_some())) as u32,
            locals,
            blocks: self.finish(),
            frame_bytes,
            mutable,
        };
        super::unwind::renumber(&mut body);
        super::count::count(&mut body, self.checked);
        Ok(body)
    }

    /// The blocks built, in order, each with its unwind block; one control
    /// never reached ends in `unreachable`, and renumbering drops it.
    fn finish(&mut self) -> Vec<Block> {
        let blocks = std::mem::take(&mut self.blocks);
        blocks
            .into_iter()
            .enumerate()
            .map(|(i, (statements, terminator))| Block {
                statements,
                terminator: terminator.unwrap_or(Terminator::Unreachable),
                unwind: self.unwinds.get(&BlockId(i as u32)).copied(),
            })
            .collect()
    }

    /// A new local of type `ty`.
    pub fn local(&mut self, ty: Ty, name: Option<String>) -> Local {
        let counted = super::count::holds_counts(&ty, self.checked);
        self.locals.push(LocalDecl { ty, name, counted });
        Local(self.locals.len() as u32 - 1)
    }

    /// A new, empty block.
    pub fn block(&mut self) -> BlockId {
        self.blocks.push((Vec::new(), None));
        BlockId(self.blocks.len() as u32 - 1)
    }

    /// `place = rvalue` in the current block.
    pub fn assign(&mut self, place: Place, rvalue: Rvalue) {
        let current = self.current.expect("statements go only where control is");
        self.blocks[current.0 as usize]
            .0
            .push(Statement::Assign(place, rvalue));
    }

    /// `local = rvalue` in the current block.
    pub fn assign_local(&mut self, local: Local, rvalue: Rvalue) {
        self.assign(Place::local(local), rvalue);
    }

    /// `rvalue` in a new local of type `ty`, as an operand.
    pub fn temp(&mut self, ty: Ty, rvalue: Rvalue) -> Operand {
        let local = self.local(ty, None);
        self.assign_local(local, rvalue);
        self.fixed.insert(local);
        Operand::local(local)
    }

    /// Ends the current block; control has left until [`Self::enter`].
    pub fn terminate(&mut self, terminator: Terminator) {
        let current = self
            .current
            .take()
            .expect("a block ends only where control is");
        self.blocks[current.0 as usize].1 = Some(terminator);
        if let Some(unwind) = self.unwind {
            self.unwinds.insert(current, unwind);
        }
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
        convert(&self.checked_ty(expr), expr.span)
    }

    /// The checker's own type of `expr`, in this instance.
    pub fn checked_ty(&self, expr: &Expr) -> Type {
        self.concrete(&self.checked.types[expr.id.0 as usize])
    }

    /// `ty` with this instance's type parameters replaced.
    pub fn concrete(&self, ty: &Type) -> Type {
        if self.subst.is_empty() {
            ty.clone()
        } else {
            ty.substitute(&self.subst)
        }
    }

    /// The variants of enum or `Option` type `ty`, with their payload
    /// types, in declaration order.
    pub fn variants(&self, ty: &Type, span: Span) -> Result<Vec<(String, Vec<Type>)>, Unsupported> {
        match ty {
            Type::Enum(..) => Ok(self.checked.enums[&ty.to_string()].clone()),
            Type::Option(inner) => Ok(vec![
                ("None".into(), Vec::new()),
                ("Some".into(), vec![(**inner).clone()]),
            ]),
            other => Err(unsupported(&format!("a variant of `{other}`"), span)),
        }
    }

    /// The fields of struct type `ty`, with their types, in declaration
    /// order.
    pub fn fields(&self, ty: &Type, span: Span) -> Result<Vec<(String, Type)>, Unsupported> {
        match ty {
            Type::Struct(..) => self
                .checked
                .structs
                .get(&ty.to_string())
                .cloned()
                .ok_or_else(|| unsupported(&format!("a value of type `{ty}`"), span)),
            other => Err(unsupported(&format!("a field of `{other}`"), span)),
        }
    }

    /// `ty` as a MIR type, which must have values.
    pub fn convert_value(&self, ty: &Type, span: Span) -> Result<Ty, Unsupported> {
        convert(ty, span)?.ok_or_else(|| unsupported("a value that never exists", span))
    }

    /// The type a written type resolved to.
    fn written(&self, ty: &crate::ast::Type) -> Result<Ty, Unsupported> {
        let resolved = self
            .checked
            .annotations
            .get(&ty.span)
            .expect("the checker resolves every written type");
        convert(&self.concrete(resolved), ty.span)?
            .ok_or_else(|| unsupported("`Never` as a type", ty.span))
    }

    /// `operand` in a fresh local when `later` may change a local before
    /// it is used: the value read now is the one used.
    pub fn settle(&mut self, operand: Operand, later: &[&Expr], ty: Ty) -> Operand {
        match operand {
            Operand::Place(ref place)
                if !self.is_fixed(place) && later.iter().any(|e| !is_simple(e)) =>
            {
                self.temp(ty, Rvalue::Use(operand))
            }
            other => other,
        }
    }

    /// Whether every local `place` reads is one no later code assigns.
    pub fn is_fixed(&self, place: &Place) -> bool {
        self.fixed.contains(&place.local)
            && place.projection.iter().all(|step| match step {
                super::Projection::Index(at) => self.fixed.contains(at),
                _ => true,
            })
    }
}

/// A literal, a name, or a field, element or arithmetic of those: reading
/// it may panic but changes no local.
fn is_simple(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Int(_) | ExprKind::Bool(_) | ExprKind::Name(_) | ExprKind::Str(_) => true,
        ExprKind::Field(base, _) | ExprKind::Unary(_, base) => is_simple(base),
        ExprKind::Index(base, _, index) => is_simple(base) && is_simple(index),
        ExprKind::Binary(_, _, a, b) => is_simple(a) && is_simple(b),
        _ => false,
    }
}

/// `ty` as a MIR type: `None` for `Never`.
pub(super) fn convert(ty: &Type, span: Span) -> Result<Option<Ty>, Unsupported> {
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
        Type::F32 => Ok(Some(Ty::Float(super::FloatTy::F32))),
        Type::F64 => Ok(Some(Ty::Float(super::FloatTy::F64))),
        Type::String => Ok(Some(Ty::Str)),
        Type::Bool => Ok(Some(Ty::Bool)),
        Type::Unit => Ok(Some(Ty::Unit)),
        Type::Never => Ok(None),
        Type::Struct(key, _) | Type::Interface(key, _) if key == CONSOLE => Ok(Some(Ty::Console)),
        Type::Struct(..) => Ok(Some(Ty::Struct(ty.to_string()))),
        Type::Enum(..) => Ok(Some(Ty::Enum(ty.to_string()))),
        Type::Option(inner) => Ok(Some(Ty::Option(Box::new(value(inner, span)?)))),
        Type::Array(inner) => Ok(Some(Ty::Array(Box::new(value(inner, span)?)))),
        other => Err(unsupported(&format!("a value of type `{other}`"), span)),
    }
}

/// `ty` as a MIR type, which must have values.
fn value(ty: &Type, span: Span) -> Result<Ty, Unsupported> {
    convert(ty, span)?.ok_or_else(|| unsupported("a value that never exists", span))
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
    fn struct_equality_chars_and_format_specs_are_unsupported() {
        let cases = [
            (
                "struct P { x: i64 } with Eq\nfun main(console: Console) { let same = P { x: 1 } == P { x: 1 }; }",
                "P { x: 1 } == P { x: 1 }",
                "an operator on this type",
            ),
            (
                "fun main(console: Console) { let c = 'x'; }",
                "'x'",
                "a char literal",
            ),
            (
                "fun main(console: Console) { let x = 2.5; console.println(\"{x:.1}\"); }",
                ":.1",
                "a format spec",
            ),
            (
                "fun main(console: Console) { let x = 2.5; let n = x.round<i64>(); }",
                "x.round<i64>()",
                "a method call",
            ),
        ];
        for (src, at, what) in cases {
            let e = lowered(src).unwrap_err();
            assert_eq!(
                (&src[e.span.start..e.span.end], e.what.as_str()),
                (at, what),
                "{src}"
            );
        }
    }

    #[test]
    fn main_taking_the_arguments_is_unsupported() {
        let e = lowered("fun main(args: string[]) {}").unwrap_err();
        assert_eq!(e.what, "`main` taking the program's arguments");
    }

    #[test]
    fn a_float_cast_is_unsupported_at_its_span() {
        let src = "fun main(console: Console) { let n: u8 = 7; let f = n as f64; }";
        let e = lowered(src).unwrap_err();
        assert_eq!(&src[e.span.start..e.span.end], "n as f64");
        assert_eq!(e.what, "`as` to or from a type other than an integer");
    }
}
