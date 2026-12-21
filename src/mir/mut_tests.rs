use crate::mir::test_util::{bodies, ran};
use crate::mir::verify::Invalid;
use crate::mir::{Local, Place, Statement};

const OBJECTIVE: &str = "struct Counter { n: i64, log: string[] }\n\nimpl Counter {\n    fun add(mut self, by: i64) {\n        self.n += by;\n        self.log.push(\"+{by}\");\n    }\n\n    fun reset(mut self) {\n        self = Counter { n: 0, log: [\"reset\" + \"\"] };\n    }\n\n    fun risky(mut self) {\n        self.n = 99;\n        if self.log.len > 0 { panic(\"halfway\"); }\n    }\n}\n\nfun bump(mut c: Counter, by: i64) {\n    c.add(by);\n    c.add(by);\n}\n\nfun main(console: Console) {\n    let mut c = Counter { n: 0, log: [] };\n    c.add(2);\n    bump(mut c, 5);\n    console.println(c.n);\n    console.println(c.log.debug());\n    let mut cs = [c, Counter { n: 1, log: [] }];\n    cs[1].add(10);\n    cs[0].reset();\n    console.println(cs[1].n);\n    console.println(cs[0].log.debug());\n    defer console.println(\"after the panic: {c.n}\");\n    c.risky();\n}\n";

#[test]
fn a_mut_self_method_changes_its_callers_place_even_when_it_panics() {
    let printed = "12\n[\"+2\", \"+5\", \"+5\"]\n11\n[\"reset\"]\nafter the panic: 99\n";
    assert_eq!(ran(OBJECTIVE), (printed.into(), 101));
}

#[test]
fn calls_print_their_lent_places_and_bodies_their_mut_parameters() {
    let text = crate::mir::print(&bodies(OBJECTIVE));
    assert!(
        text.contains("fun bump(mut _1: Counter, _2: i64)"),
        "{text}"
    );
    assert!(text.contains("call Counter.add(mut _1, _2)"), "{text}");
    assert!(text.contains("call Counter.reset(mut _17[_20])"), "{text}");
}

#[test]
fn an_element_lent_to_a_call_is_made_unique_first() {
    let src = "struct C { n: i64, log: string[] }\n\
               impl C { fun add(mut self, s: string) { self.n += 1; self.log.push(s); } }\n\
               fun main(console: Console) { \
               let mut cs = [C { n: 0, log: [\"a\" + \"\"] }]; let kept = cs; \
               cs[0].add(\"b\" + \"\"); \
               console.println(\"{cs[0].n} {cs[0].log.len} {kept[0].n} {kept[0].log.len}\"); }";
    assert_eq!(ran(src), ("1 2 0 1\n".into(), 0));
}

#[test]
fn a_mut_self_method_runs_through_a_bound_and_on_a_field() {
    let src = "interface Step { fun step(mut self); }\n\
               struct C { n: i64 }\nstruct Pair { a: C, b: C }\n\
               impl Step for C { fun step(mut self) { self.n += 1; } }\n\
               fun twice<T: Step>(mut t: T) { t.step(); t.step(); }\n\
               fun main(console: Console) { let mut p = Pair { a: C { n: 0 }, b: C { n: 5 } }; \
               p.b.step(); twice(mut p.a); console.println(\"{p.a.n} {p.b.n}\"); }";
    assert_eq!(ran(src), ("2 6\n".into(), 0));
}

#[test]
fn the_verifier_wants_a_mut_parameter_holding_a_value_at_the_end() {
    let mut all = bodies(OBJECTIVE);
    let add = all
        .iter_mut()
        .find(|b| b.name == "Counter.add")
        .expect("lowered");
    add.blocks[0]
        .statements
        .push(Statement::Release(Place::local(Local(1))));
    match crate::mir::verify(add) {
        Err(Invalid::Ownership { problem, .. }) => {
            assert_eq!(problem, "a `mut` parameter left holding nothing")
        }
        other => panic!("{other:?}"),
    }
    let reset = all
        .iter_mut()
        .find(|b| b.name == "Counter.reset")
        .expect("lowered");
    let release = Statement::Release(Place::local(Local(1)));
    reset.blocks[0].statements.retain(|s| *s != release);
    match crate::mir::verify(reset) {
        Err(Invalid::Ownership { problem, .. }) => {
            assert_eq!(problem, "assigned while it still holds a value")
        }
        other => panic!("{other:?}"),
    }
}
