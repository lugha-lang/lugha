//! `Ref` boxes, `Weak` handles and the collector, each program checked
//! against what compiled lughac prints running it.

use crate::mir::print;
use crate::mir::test_util::{bodies, ran};

const BOXES: &str = r#"
struct Node { value: i64, next: Option<Ref<Node>> }

struct TreeNode { name: string, kids: Ref<TreeNode>[], parent: Option<Weak<TreeNode>> }

fun parent_name(node: Ref<TreeNode>): string = match node.get().parent {
    .Some(w) => match w.get() {
        .Some(p) => p.get().name,
        .None => "(gone)",
    },
    .None => "(root)",
};

fun ring(n: i64): i64 {
    let first = Ref.new(Node { value: 0, next: None });
    let mut last = first;
    for i in 1..n {
        let node = Ref.new(Node { value: i, next: None });
        last.update(fun(m) = Node { value: m.value, next: Some(node) });
        last = node;
    }
    last.update(fun(m) = Node { value: m.value, next: Some(first) });
    let mut sum = 0;
    let mut at = first;
    for i in 0..n {
        let node = at.get();
        sum += node.value;
        if let .Some(next) = node.next {
            at = next;
        }
    }
    sum
}

fun gone(): Weak<string> {
    let r = Ref.new("temporary");
    Weak.new(r)
}

fun main(console: Console) {
    let r = Ref.new(1);
    let s = r;
    s.set(2);
    r.update(fun(x) = x * 10);
    console.println("{r.get()} {s.get()} {r.is(s)} {r.is(Ref.new(20))}");
    let xs = Ref.new([1, 2]);
    let copy = xs.get();
    xs.update(fun(a) { let mut b = a; b.push(3); b });
    console.println("{copy.debug()} {xs.get().debug()} {xs.debug()}");
    let a = Ref.new(Node { value: 1, next: None });
    a.set(Node { value: 1, next: Some(a) });
    console.println(a.debug());
    console.println("{ring(1000)} {ring(10)}");
    let root = Ref.new(TreeNode { name: "root", kids: [], parent: None });
    let kid = Ref.new(TreeNode { name: "kid", kids: [], parent: Some(Weak.new(root)) });
    root.update(fun(t) = TreeNode { name: t.name, kids: [kid], parent: t.parent });
    console.println("{parent_name(kid)} {parent_name(root)} {kid.debug()}");
    let w = gone();
    console.println("{w.get().is_some()} {w.debug()}");
    let kept = Ref.new("kept");
    let wk = Weak.new(kept);
    console.println("{wk.get().is_some()} {kept.get()}");
}
"#;

#[test]
fn boxes_cycles_and_weak_handles_run_as_compiled() {
    let printed = "20 20 true false\n\
                   [1, 2] [1, 2, 3] Ref([1, 2, 3])\n\
                   Ref(Node { value: 1, next: Some(Ref(…)) })\n\
                   499500 45\n\
                   root (root) Ref(TreeNode { name: \"kid\", kids: [], parent: Some(Weak(…)) })\n\
                   false Weak(…)\n\
                   true kept\n";
    // A dead cycle left would be a leak, which `ran` refuses.
    assert_eq!(ran(BOXES), (printed.into(), 0));
}

#[test]
fn a_weak_to_a_dead_cycle_reads_none_once_the_collector_has_run() {
    let src = "struct Node { name: string, next: Option<Ref<Node>> }\n\
               fun pair(): Weak<Node> {\n\
               let a = Ref.new(Node { name: \"a\", next: None });\n\
               let b = Ref.new(Node { name: \"b\", next: Some(a) });\n\
               a.update(fun(n) = Node { name: n.name, next: Some(b) });\n\
               Weak.new(a)\n}\n\
               fun main(console: Console) {\n\
               let mut weaks: Weak<Node>[] = [];\n\
               for i in 0..3000 { weaks.push(pair()); }\n\
               let w = pair();\n\
               console.println(w.get().is_some());\n\
               let mut live = 0;\n\
               for x of weaks { if x.get().is_some() { live += 1; } }\n\
               console.println(live < 3000);\n}\n";
    assert_eq!(ran(src), ("true\ntrue\n".into(), 0));
}

#[test]
fn boxes_print_by_name() {
    let src = "fun main(console: Console) {\n\
               let r = Ref.new(1);\n\
               r.set(2);\n\
               r.update(fun(x) = x + 1);\n\
               let w = Weak.new(r);\n\
               console.println(\"{r.get()} {w.get().is_some()} {r.is(r)}\");\n}\n";
    let printed = print(&bodies(src));
    for pin in [
        "Ref<i64>",
        "Weak<i64>",
        "= ref_new const 1",
        "set _",
        "= ref_get _",
        "= weak_new _",
        "= weak_get _",
        "= same _",
    ] {
        assert!(printed.contains(pin), "{pin:?} in\n{printed}");
    }
}

#[test]
fn a_closure_called_while_a_constant_is_computed_gets_its_arguments() {
    let src = "fun twice(f: fun(i64): i64): i64 = f(2);\n\
               const D: i64 = twice(fun(x) = x * 2);\n\
               const DOUBLED: i64[] = [1, 2, 3].map(fun(x: i64): i64 = x * 2);\n\
               fun main(console: Console) { console.println(\"{D} {DOUBLED.debug()}\"); }\n";
    assert_eq!(ran(src), ("4 [2, 4, 6]\n".into(), 0));
}

/// A box holding itself through a struct whose part has a hand-written
/// `Debug`: its debug form is written in Lugha, the cycle cut short.
const OWN_FORM: &str = "struct P { x: i64 }\n\
    impl Debug for P { fun debug(self): string = \"p{self.x}\"; }\n\
    struct N { p: P, me: Option<Ref<N>> }\n\
    fun cycle(x: i64): Ref<N> {\n\
    let r = Ref.new(N { p: P { x: x }, me: None });\n\
    let mut n = r.get(); n.me = Some(r); r.set(n); r\n}\n\
    fun cut(r: Ref<N>) { let mut n = r.get(); n.me = None; r.set(n); }\n";

#[test]
fn a_box_whose_contents_print_in_lugha_cuts_its_cycle() {
    let src = format!(
        "{OWN_FORM}fun main(console: Console) {{\n\
         let r = cycle(1);\n\
         console.println(r.debug());\n\
         console.println(\"{{Ref.new(P {{ x: 2 }}).debug()}}\");\n\
         debug(Ref.new(P {{ x: 3 }}));\n\
         cut(r);\n}}\n"
    );
    let (out, code) = ran(&src);
    assert_eq!(code, 0);
    assert_eq!(out, "Ref(N { p: p1, me: Some(Ref(…)) })\nRef(p2)\n");
    let printed = crate::mir::test_util::printed(&src);
    for pin in [
        "= call rt.show_enter(_",
        "= const \"Ref(…)\"; goto bb",
        "concat const \"Ref(\", _",
        "= call rt.show_leave() -> bb",
    ] {
        assert!(printed.contains(pin), "{pin} in\n{printed}");
    }
}

#[test]
fn tasks_printing_their_own_cycles_side_by_side_each_keep_their_own_stack() {
    // Each task's print is long enough to be switched away from partway.
    let src = format!(
        "{OWN_FORM}fun long(x: i64): i64 {{\n\
         let r = cycle(x);\n\
         let mut all: Ref<N>[] = [];\n\
         for _ in 0..200 {{ all.push(r); }}\n\
         let n = all.debug().len;\n\
         cut(r); n\n}}\n\
         fun main(console: Console) {{\n\
         let alone = long(1);\n\
         let both = scope s {{\n\
         let a = s.spawn(long(1));\n\
         let b = s.spawn(long(2));\n\
         [a.join().unwrap(), b.join().unwrap()]\n\
         }}.unwrap();\n\
         console.println(\"{{both[0] == alone}} {{both[1] == alone}}\");\n}}\n"
    );
    assert_eq!(ran(&src), ("true true\n".into(), 0));
}
