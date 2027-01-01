//! Lowering a checked program to MIR: `main` and every function it
//! reaches, each to a [`Body`]. Expressions are in `lower_expr`, control
//! flow in `lower_control`.

use std::collections::HashMap;

use super::lower_control::Loop;
use super::{
    Block, BlockId, Body, Const, Local, LocalDecl, Operand, Place, Rvalue, Statement, Terminator,
    Ty, Unsupported,
};
use crate::ast::{Expr, ExprKind, FunDecl};
use crate::check::{Checked, Type, Unit};
use crate::span::Span;

/// `main` and every function it reaches, `main` first, as bodies, and the
/// tables its interface values use; each entry and loop counts down with
/// `counts_calls` (simulated call costs).
///
/// # Errors
///
/// The first construct the MIR can't lower yet, with its span.
pub fn lower(
    units: &[Unit],
    checked: &Checked,
    sources: &[crate::modules::Module],
    counts_calls: bool,
) -> Result<super::Program, Unsupported> {
    let funs = super::lower_calls::callables(units, checked);
    let externs = super::lower_externs::externs(units);
    let roots = super::lower_roots::roots(units, &funs, checked)?;
    // Constants first, in the order they are computed.
    let (mut bodies, called, mut tables) =
        super::lower_consts::const_bodies(units, checked, (&funs, &externs), sources)?;
    // Instances to lower: a function's key and its type arguments.
    // An owning instance (`f.$own`) is marked `true`.
    // `main` is popped first, so it is the first body.
    let mut queue: Vec<_> = (roots.iter().rev())
        .map(|k| (k.clone(), Vec::new(), false))
        .collect();
    let mut seen = roots.clone();
    for (key, args) in called {
        let name = super::lower_calls::body_name(&key, &funs[&key], &args);
        if !seen.contains(&name) {
            seen.push(name);
            queue.insert(0, (key, args, false));
        }
    }
    while let Some((key, args, own)) = queue.pop() {
        let callable = &funs[&key];
        let decl = callable.decl;
        let mut lowerer = Lowerer::new(checked, (&funs, &externs), sources);
        lowerer.counts_down = counts_calls.then_some(true);
        // A method's block's parameters come first, then its own.
        let params = callable.block.iter().cloned();
        let params = params.chain(decl.type_params.iter().map(|p| p.name.name.clone()));
        lowerer.subst = params.zip(args.iter().cloned()).collect();
        let receiver = (callable.owner.as_ref())
            .filter(|_| decl.receiver.is_some())
            .map(|(ty, _)| lowerer.concrete(ty));
        let mut name = super::lower_calls::body_name(&key, callable, &args);
        lowerer.hands_over = true;
        if own {
            name.push_str(OWN);
            lowerer.kept = checked.keeps_any_type[&key].clone();
        }
        lowerer.name = name.clone();
        // A `@caller_location` function's caller's place comes last.
        let located = checked.located.contains(&key);
        let receiving = receiver.is_some();
        let mut body = lowerer.function(&name, decl, (receiver, located))?;
        body.origin = super::Origin::instance(key.clone(), args, (own, receiving));
        // The interpreter hands `main` a `Console`, the root scope and
        // the program's arguments; the other capabilities `main` may take
        // are interface values, which the interpreter refuses to make.
        let given = |ty: &Ty| match ty {
            Ty::Array(item) => **item == Ty::Str,
            ty => matches!(ty, Ty::Scope | Ty::Interface(_)),
        };
        if key == "main"
            && let Some(p) = (0..decl.params.len()).find(|&i| !given(&body.locals[i + 1].ty))
        {
            return Err(unsupported(
                "`main` taking the program's arguments",
                decl.params[p].name.span,
            ));
        }
        if roots.contains(&key) {
            let entry = if checked.tests.is_some() {
                let integration = checked.integration.contains(&key);
                Some(crate::check::Entry::Test { integration })
            } else {
                (key == "main").then_some(crate::check::Entry::Main)
            };
            lowerer.root_needs(decl, &body, entry)?;
        }
        let owning = lowerer.owning.into_iter().map(|i| (i, true));
        for ((key, args), own) in lowerer.called.into_iter().map(|i| (i, false)).chain(owning) {
            let mut name = super::lower_calls::body_name(&key, &funs[&key], &args);
            if own {
                name.push_str(OWN);
            }
            if !seen.contains(&name) {
                seen.push(name);
                queue.insert(0, (key, args, own));
            }
        }
        bodies.push(body);
        for table in lowerer.tables {
            if !tables.iter().any(|t| t.name == table.name) {
                tables.push(table);
            }
        }
        // A named function's wrapper is made wherever it is used as a value.
        for made in lowerer.closures {
            if !bodies.iter().any(|b| b.name == made.name) {
                bodies.push(made);
            }
        }
    }
    Ok(super::Program { bodies, tables })
}

/// The state of lowering one function.
pub(super) struct Lowerer<'a> {
    pub checked: &'a Checked,
    pub funs: &'a HashMap<String, super::lower_calls::Callable<'a>>,
    /// Every module's `extern fun`, by key.
    pub externs: &'a HashMap<String, &'a crate::ast::ExternDecl>,
    /// Every module's file and text, for the places panics report.
    pub sources: &'a [crate::modules::Module],
    /// In a `@caller_location` function, its hidden last parameter: the
    /// place of the call that reached it, as ` at file:line:col`, which
    /// its panics report.
    pub located: Option<Local>,
    /// The offset a call being lowered reports to a `@caller_location`
    /// callee, when not the call's own: a method's name.
    pub call_place: Option<usize>,
    /// Whether compiled code counts down, once asked (see `tick`).
    pub counts_down: Option<bool>,
    pub locals: Vec<LocalDecl>,
    /// Blocks being built: a block gets its terminator when it ends.
    pub blocks: Vec<(Vec<Statement>, Option<Terminator>)>,
    /// The block statements go into; `None` after control has left (a
    /// `return`, `break` or `continue`), where what follows is dead.
    pub current: Option<BlockId>,
    /// Names in scope, innermost last.
    pub scopes: Vec<Vec<(String, Local)>>,
    /// A closure's captures, by name: fields of the environment in `_1`.
    pub captured: Vec<(String, Ty)>,
    /// `for … of mut` loop variables: the element each names, and the
    /// depth of the scope it was bound in.
    pub aliases: Vec<(String, Place, usize)>,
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
    /// The body's name, which its closures' names extend (`main.0`).
    pub name: String,
    /// The closures lowered inside, nested ones included, and how many
    /// this body has made so far.
    pub closures: Vec<Body>,
    pub closure_count: u32,
    /// A spawned call's parts its spawner evaluated, by expression: the
    /// names of the locals (or captures) holding them.
    pub presets: HashMap<crate::ast::ExprId, String>,
    /// The scopes whose bodies are being lowered, innermost last: each
    /// one's handle, the depth of its body's block, and its catch.
    pub task_scopes: Vec<(Local, usize, BlockId)>,
    /// The interface tables this body's conversions use.
    pub tables: Vec<super::Table>,
    /// Expressions being lowered as their own type, before the conversion
    /// the checker gives them.
    pub unconverted: std::collections::HashSet<crate::ast::ExprId>,
    /// Calls whose result isn't their expression's type, by id: a map's
    /// `$entry` at `m[k]`, which gives a `Result`.
    pub returns: HashMap<crate::ast::ExprId, Ty>,
    /// Whether a direct call of a function keeping a parameter reaches its
    /// owning instance: in a function's body, not a closure's or a
    /// constant's.
    pub hands_over: bool,
    /// The owning instances this body calls.
    pub owning: Vec<(String, Vec<Type>)>,
    /// In an owning instance, which slots it keeps, receiver first.
    pub kept: Vec<bool>,
    pub hidden: super::lower_through::Hidden,
}

/// The suffix of an owning instance's name (`insert.$own`).
pub(super) const OWN: &str = ".$own";

/// The name of a `@caller_location` function's hidden last parameter.
pub const PLACE: &str = "$place";

impl<'a> Lowerer<'a> {
    pub(super) fn new(
        checked: &'a Checked,
        (funs, externs): super::lower_calls::Known<'a>,
        sources: &'a [crate::modules::Module],
    ) -> Self {
        Lowerer {
            checked,
            funs,
            externs,
            sources,
            located: None,
            call_place: None,
            counts_down: None,
            locals: Vec::new(),
            blocks: Vec::new(),
            current: None,
            scopes: vec![Vec::new()],
            captured: Vec::new(),
            aliases: Vec::new(),
            loops: Vec::new(),
            called: Vec::new(),
            subst: HashMap::new(),
            fixed: std::collections::HashSet::new(),
            ret: Type::Unit,
            defers: Vec::new(),
            unwind: None,
            unwinding: false,
            unwinds: HashMap::new(),
            name: String::new(),
            closures: Vec::new(),
            closure_count: 0,
            presets: HashMap::new(),
            task_scopes: Vec::new(),
            tables: Vec::new(),
            unconverted: std::collections::HashSet::new(),
            returns: HashMap::new(),
            hands_over: false,
            owning: Vec::new(),
            kept: Vec::new(),
            hidden: Default::default(),
        }
    }

    /// Lowers function `decl`, whose body is named `key`, `located` when
    /// it takes its caller's place.
    fn function(
        &mut self,
        key: &str,
        decl: &FunDecl,
        (receiver, located): (Option<Type>, bool),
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
        let mut params = decl.params.len() + usize::from(decl.receiver.is_some());
        if located {
            self.located = Some(self.local(Ty::Str, Some(PLACE.into())));
            params += 1;
        }
        self.body_of(&decl.body, key, params as u32, mutable)
    }

    /// The blocks built, in order, each with its unwind block; one control
    /// never reached ends in `unreachable`, and renumbering drops it.
    pub(super) fn finish(&mut self) -> Vec<Block> {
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
        self.locals.push(LocalDecl {
            ty,
            name,
            counted,
            borrows: None,
        });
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

    /// The module whose source holds byte offset `at`.
    pub fn module_at(&self, at: usize) -> Option<&crate::modules::Module> {
        (self.sources.iter())
            .filter(|m| m.base <= at)
            .max_by_key(|m| m.base)
    }

    /// Whether every local `place` reads is one no later code assigns.
    pub fn is_fixed(&self, place: &Place) -> bool {
        self.fixed.contains(&place.local)
            && place.projection.iter().all(|step| match step {
                super::Projection::Index(at, ..) => self.fixed.contains(at),
                _ => true,
            })
    }
}

/// A literal, a name, or a field, element or arithmetic of those: reading
/// it may panic but changes no local.
fn is_simple(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Int(_)
        | ExprKind::Bool(_)
        | ExprKind::Char(_)
        | ExprKind::Name(_)
        | ExprKind::Str(_) => true,
        ExprKind::Field(base, _) | ExprKind::Unary(_, base) => is_simple(base),
        ExprKind::Index(base, _, index) => is_simple(base) && is_simple(index),
        ExprKind::Binary(_, _, a, b) => is_simple(a) && is_simple(b),
        _ => false,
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
        // The prelude's bodies the console and printing reach aside.
        let names: Vec<&str> = (b.iter().map(|b| b.name.as_str()))
            .filter(|n| !n.starts_with("$prelude."))
            .collect();
        assert_eq!(names, ["main", "f"]);
    }

    #[test]
    fn a_hand_written_debug_inside_a_ref_prints_through_lugha() {
        let src = "struct P { x: i64 }\nimpl Debug for P { fun debug(self): string = \"p\"; }\n\
                   fun main(console: Console) { console.println(Ref.new(P { x: 1 }).debug()); }";
        assert_eq!(crate::mir::test_util::ran(src), ("Ref(p)\n".into(), 0));
    }

    #[test]
    fn main_may_take_the_programs_arguments() {
        assert!(lowered("fun main(args: string[]) {}").is_ok());
    }

    #[test]
    fn casts_to_floats_parsers_and_stderr_print_by_name() {
        let src = "fun main(console: Console) {\n\
                   let n: u8 = 7; let h: f32 = 0.5;\n\
                   console.eprintln(\"{n as f64} {h as f64} {parse_f64(\"1\").is_some()}\");\n}\n";
        let printed = crate::mir::print(&crate::mir::test_util::bodies(src));
        for pin in [
            "cast _2 as f64",
            "cast _3 as f64",
            "parse_f64 const \"1\"",
            "call dyn _4.eprintln(_",
        ] {
            assert!(printed.contains(pin), "{pin:?} in\n{printed}");
        }
    }
}
