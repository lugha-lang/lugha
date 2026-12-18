//! Actors in the interpreter, checked against what compiled lughac prints
//! running the same programs.

use crate::mir::print;
use crate::mir::test_util::{bodies, ran};

/// Building in the actor's task, casts past a full mailbox, a call, `is`,
/// a handle's debug form, `stop` then a call, a handler's panic failing
/// its scope, and a state built by the spawner.
const ACTORS: &str = r#"
actor Counter mailbox 2 {
    count: i64,
    fun new(start: i64): Self = Self { count: start };
    fun add(mut self, n: i64) { self.count += n; }
    fun get(self): i64 = self.count;
}

actor Fragile {
    n: i64,
    fun poke(mut self): i64 {
        self.n += 1;
        if self.n > 1 {
            panic("poked twice");
        }
        self.n
    }
}

fun main(console: Console) {
    let r = scope s {
        let c = s.spawn(Counter.new(10));
        let d = c;
        for i in 0..5 {
            c.add(i);
        }
        console.println("{c.get()} {c.is(d)} {c.debug()}");
        c.stop();
        c.get()
    };
    console.println(r.is_err());
    let r = scope s {
        let f = s.spawn(Fragile { n: 0 });
        console.println(f.poke());
        f.poke()
    };
    match r {
        .Err(f) => console.println("{f.task} failed"),
        .Ok(n) => console.println(n),
    }
    let r = scope s {
        let c = s.spawn(Counter { count: 1 });
        c.add(2);
        c.get()
    };
    console.println(r.debug());
}
"#;

#[test]
fn actors_run_as_compiled_code_runs_them() {
    let printed = "20 true <actor Counter>\ntrue\n1\nFragile failed\nOk(3)\n";
    assert_eq!(ran(ACTORS), (printed.into(), 0));
}

#[test]
fn a_handle_held_by_another_actor_is_let_go_of_with_its_state() {
    let src = "actor L { n: i64, fun get(self): i64 = self.n; }\n\
        actor W { log: L, fun work(mut self): i64 = self.log.get() + 1; }\n\
        fun main(console: Console, root: Scope) {\n\
            let log = root.spawn(L { n: 3 });\n\
            let w = root.spawn(W { log: log });\n\
            console.println(w.work());\n\
        }\n";
    assert_eq!(ran(src), ("4\n".into(), 0));
}

#[test]
fn an_idle_actor_cancelled_with_its_scope_ends_at_once() {
    let src = "actor A { n: i64, fun get(self): i64 = self.n; }\n\
        fun main(console: Console) {\n\
            let r = scope s {\n\
                let a = s.spawn(A { n: 1 });\n\
                console.println(a.get());\n\
                panic(\"body failed\");\n\
            };\n\
            console.println(r.is_err());\n\
        }\n";
    assert_eq!(ran(src), ("1\ntrue\n".into(), 0));
}

#[test]
fn messages_print_as_runtime_calls() {
    let src = "actor A { n: i64,\n\
            fun new(): Self = Self { n: 0 };\n\
            fun bump(mut self) { self.n += 1; }\n\
            fun get(self): i64 = self.n; }\n\
        fun main(console: Console) {\n\
            let r = scope s { let a = s.spawn(A.new()); a.bump(); a.stop(); 1 };\n\
            console.println(r.is_ok());\n\
        }\n";
    let printed = print(&bodies(src));
    for pin in [
        "rt.actor_spawn<A build>(",
        "rt.message<A.bump cast>(",
        "rt.actor_stop(",
        "fun A.bump(mut _1: A)",
    ] {
        assert!(printed.contains(pin), "{pin:?} in\n{printed}");
    }
}

#[test]
fn a_handle_names_its_states_instance_and_shows_the_actor() {
    let src = "actor Holder<T: Sendable> { v: T, fun get(self): T = self.v; }\n\
        fun main(console: Console, root: Scope) {\n\
            let a = root.spawn(Holder { v: 1 });\n\
            let b = root.spawn(Holder { v: \"x\" });\n\
            console.println(\"{a.get()} {b.get()} {a.debug()}\");\n\
        }\n";
    let program = bodies(src);
    let main = program.iter().find(|b| b.name == "main").expect("main");
    let handles: Vec<&crate::mir::Ty> = (main.locals.iter())
        .map(|d| &d.ty)
        .filter(|t| matches!(t, crate::mir::Ty::Actor(_)))
        .collect();
    for name in ["Holder<i64>", "Holder<string>"] {
        let named = crate::mir::Ty::Actor(name.to_string());
        assert!(handles.contains(&&named), "{name}: {handles:?}");
    }
    assert_eq!(ran(src), ("1 x <actor Holder>\n".into(), 0));
}

#[test]
fn a_handles_actor_is_its_states_bare_name() {
    assert_eq!(crate::mir::actor_shown("m.Store<n.Key, i64>"), "Store");
    assert_eq!(crate::mir::actor_shown("Tally"), "Tally");
}
