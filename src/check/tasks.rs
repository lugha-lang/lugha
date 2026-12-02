//! Green threads in the checker: `spawn call` is a `Task<T>` (a plain `Task` when the call returns
//! nothing), `Task`, `Chan`, `Sender` and `Receiver` are predeclared like `Ref`, and spawning a
//! call that changes its receiver is E0438.

use super::expr::Expect;
use super::{Checker, End, Type, errors};
use crate::ast::{Expr, ExprKind, spawned_call};
use crate::span::Span;

/// The codes that the closure around a spawned call reports when the call
/// changes its receiver; E0438 says it better.
const COPY_CHANGES: [&str; 4] = ["E0501", "E0502", "E0508", "E0511"];

impl Checker {
    /// Whether `name` in a type or expression means the predeclared `Task`,
    /// `Chan` (the maker), `Sender` or `Receiver`: no `name` declared in
    /// this module, and not a local.
    pub(super) fn predeclared_task(&self, name: &str) -> bool {
        matches!(
            name,
            "Task" | "Chan" | "Ring" | "Sender" | "Receiver" | "RingSender"
        ) && self.local(name).is_none()
            && self.named_type(&self.key(name)).is_none()
    }

    /// A written `Task`, `Task<T>`, `Sender<T>` or `Receiver<T>` (`args` as
    /// written); `None` when `name` is none of them or the module declares
    /// its own. `Chan` is only the maker: as a type it is E0305.
    pub(super) fn resolve_task_type(
        &mut self,
        name: &str,
        args: &[crate::ast::Type],
        span: Span,
    ) -> Option<Type> {
        if !self.predeclared_task(name) {
            return None;
        }
        let args: Vec<Type> = args.iter().map(|a| self.resolve(a)).collect();
        Some(match (name, args.as_slice()) {
            ("Task", []) => Type::Task(Box::new(Type::Unit)),
            ("Task", [t]) => Type::Task(Box::new(t.clone())),
            ("Chan" | "Ring", _) => {
                self.report(errors::unknown_type(name, span));
                Type::Error
            }
            ("Sender" | "Receiver" | "RingSender", [t]) => {
                // A channel carries its elements to other tasks.
                let head = format!("a channel can't carry `{t}` to another task");
                self.must_send(t, &head, span);
                let end = match name {
                    "Sender" => End::Send,
                    "RingSender" => End::Ring,
                    _ => End::Recv,
                };
                Type::Chan(end, Box::new(t.clone()))
            }
            _ => {
                self.report(errors::type_args(name, 1, args.len(), span));
                Type::Error
            }
        })
    }

    /// `spawn call`: the closure the parser wrapped the call in, checked
    /// as any closure, makes a `Task` of its result.
    pub(super) fn spawn(
        &mut self,
        closure: &Expr,
        expect: Option<&Expect>,
        scope_error: &Type,
    ) -> Type {
        // The prelude's own spawns (`s.merge`) run only through a scope
        // the program made or took, which marks it already.
        if !self.in_prelude() {
            self.uses_tasks = true;
        }
        self.effect("spawn", "starts a task", closure.span);
        // `let t: Task<u8> = spawn f(1)` types the call as a `u8`.
        let wanted = match expect.map(|e| &e.ty) {
            Some(Type::Task(inner)) if **inner != Type::Unit => {
                Some(Expect::of(Type::Fun(Vec::new(), inner.clone())))
            }
            _ => None,
        };
        let before = self.diagnostics.len();
        let call = spawned_call(closure);
        let outer = self.spawn_operand.replace(call.id);
        let ty = self.expr(closure, wanted.as_ref());
        self.spawn_operand = outer;
        // `spawn Counter { … }` and `spawn Counter.new(…)` start an actor.
        if let Type::Fun(_, ret) = &ty
            && let Some(handle) = self.spawned_actor(call, ret)
        {
            if handle != Type::Error {
                self.actor_crossings(closure, call, ret);
            }
            return handle;
        }
        if let Some(span) = self.changes_receiver(call) {
            // The closure's own complaint (a captured variable changed, or
            // a temporary) is about the wrapper the user never wrote.
            let inside = |d: &crate::diagnostic::Diagnostic| {
                COPY_CHANGES.contains(&d.code)
                    && d.span.start >= call.span.start
                    && d.span.end <= call.span.end
            };
            let mut index = before;
            while index < self.diagnostics.len() {
                if inside(&self.diagnostics[index]) {
                    self.diagnostics.remove(index);
                } else {
                    index += 1;
                }
            }
            self.report(errors::spawn_changes_copy(span));
        }
        if let Type::Fun(_, ret) = &ty {
            self.task_error(call, ret, scope_error);
            self.spawn_crossings(closure, call, ret);
        }
        match ty {
            Type::Fun(_, ret) if *ret == Type::Never => Type::Task(Box::new(Type::Unit)),
            Type::Fun(_, ret) => Type::Task(ret),
            _ => Type::Error,
        }
    }

    /// The call's span if it changes its receiver: `push`, `pop` or
    /// `clear` on an array, a `mut self` method, or `swap`.
    fn changes_receiver(&self, call: &Expr) -> Option<Span> {
        let ExprKind::Call(callee, args) = &call.kind else {
            return None;
        };
        // `spawn bump(mut c)`: the green thread would change `c` through a
        // copy of its place.
        if args
            .iter()
            .any(|a| matches!(a.kind, ExprKind::Pass(crate::ast::PassMode::Mut, _)))
        {
            return Some(call.span);
        }
        let changes = match &callee.kind {
            ExprKind::Name(name) => name == "swap" && self.local(name).is_none(),
            ExprKind::Field(base, name) => match self.types[base.id.0 as usize].as_ref() {
                Some(Type::Array(_)) => matches!(name.name.as_str(), "push" | "pop" | "clear"),
                Some(ty) => self
                    .method(ty, &name.name)
                    .is_some_and(|m| m.receiver == Some(true)),
                None => false,
            },
            _ => false,
        };
        changes.then_some(call.span)
    }
}

#[cfg(test)]
mod tests {
    use crate::check::Type;
    use crate::check::test_util::{errors, let_type, ok};

    const WORK: &str = "fun work(n: i64): i64 = n * n;\n";

    /// `Result<V, Stopped>`, what joining a task giving `V` gives.
    fn joined(v: Type) -> Type {
        let stopped = Type::Enum("$prelude.Stopped".into(), Vec::new());
        Type::Enum("$prelude.Result".into(), vec![v, stopped])
    }

    #[test]
    fn spawn_gives_a_task_of_the_calls_result() {
        let src = format!(
            "{WORK}fun main() {{ let _ = scope s {{ let t = s.spawn(work(3)); let n = t.join(); }}; }}"
        );
        assert_eq!(let_type(&src, "t"), Type::Task(Box::new(Type::I64)));
        assert_eq!(let_type(&src, "n"), joined(Type::I64));
        let void = "fun log(console: Console, s: string) { console.println(s); }\nfun main(console: Console) { let _ = scope s { let t = s.spawn(log(console, \"x\")); let _ = t.join(); }; }";
        assert_eq!(let_type(void, "t"), Type::Task(Box::new(Type::Unit)));
        ok(
            "fun main() { let k = 2; let _ = scope s { let t = s.spawn(fun(): i64 { k * 10 }()); let n = t.join(); }; }",
        );
        ok(
            "fun main(console: Console) { let _ = scope s { let t: Task = s.spawn(console.println(\"hi\")); let _ = t.join(); }; }",
        );
        ok(&format!(
            "{WORK}fun main() {{ let _ = scope s {{ let t: Task<i64> = s.spawn(work(1)); }}; }}"
        ));
    }

    #[test]
    fn joining_a_task_returning_a_result_gives_its_ok_value() {
        let src = "fun get(): Result<i64, string> = Ok(1);\nfun main() { let _ = scope s { let n = s.spawn(get()).join(); }; }";
        assert_eq!(let_type(src, "n"), joined(Type::I64));
    }

    #[test]
    fn spawn_takes_any_call() {
        ok("struct P { x: i64 }
            impl P { fun area(self): i64 = self.x; fun make(): P = P { x: 1 }; }
            fun main() {
                let p = P.make();
                let _ = scope s {
                    let a = s.spawn(p.area());
                    let b = s.spawn(P.make());
                    let (c, r) = Chan<i64>.new(1);
                    let d = s.spawn(fun() { c.send(1); }());
                    let ns = [P.make()];
                    let e = s.spawn(ns[0].area());
                };
            }");
    }

    #[test]
    fn the_callee_types_the_arguments() {
        ok(
            "fun f(x: u8) {}\nfun main() { let _ = scope s { s.spawn(f(1)); let t: Task<u8> = s.spawn(fun(): u8 { 2 }()); }; }",
        );
    }

    #[test]
    fn joining_a_plain_task_gives_unit() {
        let src = "fun main(console: Console) { let _ = scope s { let x = s.spawn(console.println(1)).join(); }; }";
        assert_eq!(let_type(src, "x"), joined(Type::Unit));
    }

    #[test]
    fn tasks_are_not_eq() {
        let src = format!(
            "{WORK}fun main() {{ let _ = scope s {{ let t = s.spawn(work(1)); let b = t == t; }}; }}"
        );
        assert_eq!(errors(&src), [("E0404", "t == t")]);
    }

    #[test]
    fn spawning_a_change_to_a_copy_is_e0438() {
        assert_eq!(
            errors("fun main() { let mut xs = [1]; let _ = scope s { s.spawn(xs.push(2)); }; }"),
            [("E0438", "xs.push(2)")]
        );
        assert_eq!(
            errors(
                "struct P { x: i64 }\nimpl P { fun bump(mut self) { self.x += 1; } }
                fun main() { let mut p = P { x: 1 }; let _ = scope s { s.spawn(p.bump()); }; }"
            ),
            [("E0438", "p.bump()")]
        );
        assert_eq!(
            errors(
                "fun main() { let mut a = 1; let mut b = 2; let _ = scope s { s.spawn(swap(a, b)); }; }"
            ),
            [("E0438", "swap(a, b)")]
        );
    }

    #[test]
    fn written_task_and_channel_types() {
        ok("fun f(t: Task<i64>, u: Task, c: Sender<string>, d: Receiver<u8>) {}\nfun main() {}");
        assert_eq!(
            errors("fun f(c: Sender) {}\nfun main() {}"),
            [("E0418", "Sender")]
        );
        assert_eq!(
            errors("fun f(t: Task<i64, i64>) {}\nfun main() {}"),
            [("E0418", "Task<i64, i64>")]
        );
        // A module's own `Task` and `Chan` win, as for `Ref`.
        ok("struct Task { x: i64 }\nstruct Chan<T> { v: T }
            fun main() { let t = Task { x: 1 }; let c = Chan { v: 2 }; }");
    }
}
