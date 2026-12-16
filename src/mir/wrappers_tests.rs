//! The bodies bridging function values, actors' handles and callable
//! structs to interfaces and function types.

use crate::mir::test_util::{bodies, ran};
use crate::mir::{print, verify};

/// `src` printed, every body verified first.
fn printed(src: &str) -> String {
    let program = bodies(src);
    for body in program.iter() {
        assert_eq!(verify(body), Ok(()), "{}", body.name);
    }
    print(&program)
}

#[test]
fn a_closure_as_a_function_interface_is_called_through_its_table() {
    let src = "interface Pricing: fun(i64): i64 {}\n\
        fun total(rule: Pricing, xs: i64[]): i64 {\n\
            let mut sum = 0;\n\
            for x of xs { sum += rule(x); }\n\
            sum\n\
        }\n\
        fun main(console: Console) {\n\
            let rate = 3;\n\
            console.println(total(fun(x: i64): i64 = x * rate, [1, 2]));\n\
        }\n";
    let printed = printed(src);
    for pin in [
        "table fun(i64): i64 as Pricing { call: call@fun(i64): i64 }",
        "fun call@fun(i64): i64(_1: fun(i64): i64, _2: i64): i64",
    ] {
        assert!(printed.contains(pin), "{pin:?} in\n{printed}");
    }
    assert_eq!(ran(src), ("9\n".into(), 0));
}

#[test]
fn an_interface_requiring_a_function_is_called_through_call() {
    let src = "interface Named { fun name(self): string; }\n\
        interface Job: fun(): i64 + Named {}\n\
        struct Answer {}\n\
        impl Named for Answer { fun name(self): string = \"answer\"; }\n\
        impl fun(): i64 for Answer { fun call(self): i64 = 42; }\n\
        impl Job for Answer {}\n\
        fun main(console: Console) {\n\
            let job: Job = Answer {};\n\
            console.println(\"{job.name()}: {job()}\");\n\
        }\n";
    let printed = printed(src);
    assert!(printed.contains("= call dyn _"), "{printed}");
    assert!(printed.contains(".call() -> "), "{printed}");
    assert_eq!(ran(src), ("answer: 42\n".into(), 0));
}

#[test]
fn a_struct_implementing_a_function_is_called_and_passed_as_one() {
    let src = "struct Scale { k: i64 }\n\
        impl fun(i64): i64 for Scale { fun call(self, x: i64): i64 = x * self.k; }\n\
        fun apply(f: fun(i64): i64, x: i64): i64 = f(x);\n\
        fun twice<F: fun(i64): i64>(f: F, x: i64): i64 = f(f(x));\n\
        fun main(console: Console) {\n\
            let s = Scale { k: 4 };\n\
            console.println(\"{s(2)} {apply(s, 3)} {twice(s, 1)}\");\n\
        }\n";
    let printed = printed(src);
    assert!(
        printed
            .contains("fun Scale as fun(i64): i64(_1: env Scale as fun(i64): i64, _2: i64): i64"),
        "{printed}"
    );
    assert_eq!(ran(src), ("8 12 16\n".into(), 0));
}

/// An actor behind an interface whose default reads the state.
const COUNTER: &str = "interface Counter {\n\
        fun add(mut self, n: i64);\n\
        fun total(self): i64;\n\
        fun twice(self): i64 = self.total() * 2;\n\
    }\n\
    actor Tally { n: i64 }\n\
    impl Counter for Tally {\n\
        fun add(mut self, n: i64) { self.n += n; }\n\
        fun total(self): i64 = self.n;\n\
    }\n\
    fun main(console: Console, root: Scope) {\n\
        let mut c: Counter = root.spawn(Tally { n: 0 });\n\
        c.add(5);\n\
        c.add(1);\n\
        console.println(\"{c.total()} {c.twice()}\");\n\
    }\n";

#[test]
fn an_actor_behind_an_interface_is_sent_messages_its_defaults_run_inside() {
    let printed = printed(COUNTER);
    for pin in [
        "table Tally as Counter { add: send Tally.add@Counter, total: send Tally.total@Counter, twice: send Counter.twice<Tally> }",
        // Nothing to wait for: the message is cast.
        "fun send Tally.add@Counter(mut _1: Tally, _2: i64)\nbb0: _0 = call rt.message<Tally.add@Counter cast>(_1, _2)",
        "bb0: _0 = call rt.message<Tally.total@Counter>(_1)",
        "bb0: _0 = call rt.message<Counter.twice<Tally>>(_1)",
    ] {
        assert!(printed.contains(pin), "{pin:?} in\n{printed}");
    }
    assert_eq!(ran(COUNTER), ("6 12\n".into(), 0));
}

#[test]
fn a_generic_actor_s_instances_get_a_table_each() {
    let src = "interface Source<T> { fun next_one(mut self): Option<T>; }\n\
        actor Queue<T: Sendable> { items: T[] }\n\
        impl<T: Sendable> Source<T> for Queue<T> {\n\
            fun next_one(mut self): Option<T> = self.items.pop();\n\
        }\n\
        fun main(console: Console, root: Scope) {\n\
            let mut a: Source<i64> = root.spawn(Queue { items: [1, 2, 3] });\n\
            let mut b: Source<string> = root.spawn(Queue { items: [\"a\", \"b\"] });\n\
            console.println(\"{a.next_one().debug()} {b.next_one().debug()}\");\n\
        }\n";
    let printed = printed(src);
    for pin in [
        "table Queue<i64> as Source<i64> {",
        "table Queue<string> as Source<string> {",
    ] {
        assert!(printed.contains(pin), "{pin:?} in\n{printed}");
    }
    assert_eq!(ran(src), ("Some(3) Some(\"b\")\n".into(), 0));
}

#[test]
fn generic_code_over_one_function_s_own_type_calls_it() {
    let src = "fun apply_all<F: fun(i64): i64>(f: F, xs: i64[]): i64[] = xs.map(fun(x: i64): i64 = f(x));\n\
        fun double(x: i64): i64 = x * 2;\n\
        fun main(console: Console) {\n\
            let k = 10;\n\
            let add = fun(x: i64): i64 = x + k;\n\
            console.println(apply_all(add, [1, 2]).debug());\n\
            console.println(apply_all(double, [1, 2]).debug());\n\
        }\n";
    printed(src);
    assert_eq!(ran(src), ("[11, 12]\n[2, 4]\n".into(), 0));
}
