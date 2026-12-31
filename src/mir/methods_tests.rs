use crate::mir::test_util::ran;
use crate::mir::{Block, Body, Const, Local, LocalDecl, Operand, Place, Statement, Terminator, Ty};
use crate::mir::{Invalid, verify};

const OBJECTIVE: &str = "struct Point { x: i64, y: f64 }\nenum Shape { Circle(f64), Empty }\n\nfun main(console: Console) {\n    let mut names = [\"a\\\"b\" + \"\", \"c\"];\n    names.push(\"tab\\there\");\n    console.println(names.debug());\n    console.println(names.pop().debug());\n    console.println(Point { x: 1, y: 2.5 }.debug());\n    console.println([Shape.Circle(1.5), Shape.Empty].debug());\n    let r: Result<i64, string> = Err(\"no\");\n    console.println((r, (), true).debug());\n    names.clear();\n    console.println(names.debug());\n}\n";

#[test]
fn debug_forms_and_array_methods_match_compiled_code() {
    let printed = "[\"a\\\"b\", \"c\", \"tab\\there\"]\nSome(\"tab\\there\")\nPoint { x: 1, y: 2.5 }\n\
                   [Circle(1.5), Empty]\n(Err(\"no\"), (), true)\n[]\n";
    assert_eq!(ran(OBJECTIVE), (printed.into(), 0));
}

#[test]
fn debug_forms_nest_and_show_bare_names() {
    let src = "struct Empty {}\nstruct Pair { a: f32, b: Option<string[]> }\n\
               enum Tree { Leaf(i64), Node(Tree, Tree) }\n\
               fun main(console: Console) { \
               console.println(Empty {}.debug()); \
               console.println(Pair { a: 0.1, b: Some([\"x\\ny\", \"\"]) }.debug()); \
               console.println(Pair { a: 1.0e20, b: None }.debug()); \
               console.println(Tree.Node(Tree.Leaf(1), Tree.Node(Tree.Leaf(-2), Tree.Leaf(3))).debug()); \
               let empty: i64[] = []; console.println(empty.debug()); \
               console.println((1, \"\\u{1}\").debug()); }";
    let printed = "Empty {}\nPair { a: 0.1, b: Some([\"x\\ny\", \"\"]) }\nPair { a: 1.0e20, b: None }\n\
                   Node(Leaf(1), Node(Leaf(-2), Leaf(3)))\n[]\n(1, \"\\u{01}\")\n";
    assert_eq!(ran(src), (printed.into(), 0));
}

#[test]
fn push_copies_a_shared_array_and_pop_and_clear_let_go() {
    let src = "fun main(console: Console) { let mut xs = [\"a\" + \"\"]; let ys = xs; \
               for i in 0..3 { xs.push(\"n{i}\"); } \
               console.println(xs.debug()); console.println(ys.debug()); \
               let mut none: string[] = []; console.println(none.pop().debug()); \
               if let .Some(s) = xs.pop() { console.println(s); } \
               xs.clear(); xs.push(\"again\"); console.println(xs.debug()); }";
    let printed = "[\"a\", \"n0\", \"n1\", \"n2\"]\n[\"a\"]\nNone\nn2\n[\"again\"]\n";
    assert_eq!(ran(src), (printed.into(), 0));
}

#[test]
fn a_push_into_a_local_holding_nothing_is_rejected() {
    let string = |name: &str| LocalDecl {
        ty: Ty::Array(Box::new(Ty::Str)),
        name: Some(name.into()),
        counted: true,
        borrows: None,
    };
    let unit = LocalDecl {
        ty: Ty::Unit,
        name: None,
        counted: false,
        borrows: None,
    };
    let body = Body {
        name: "main".into(),
        params: 0,
        locals: vec![unit, string("xs")],
        blocks: vec![Block {
            statements: vec![
                Statement::Assign(
                    Place::local(Local(1)),
                    crate::mir::Rvalue::Aggregate(crate::mir::Aggregate::Array, vec![]),
                ),
                Statement::Release(Place::local(Local(1))),
                Statement::Push(
                    Place::local(Local(1)),
                    Operand::Const(Const::Str("x".into())),
                    0,
                ),
                Statement::Assign(
                    Place::local(Local(0)),
                    crate::mir::Rvalue::Use(Operand::Const(Const::Unit)),
                ),
            ],
            terminator: Terminator::Return,
            unwind: None,
        }],
        frame_bytes: 64,
        mutable: Vec::new(),
        owned: Vec::new(),
        env: Vec::new(),
        origin: crate::mir::Origin::Made,
    };
    match verify(&body) {
        Err(Invalid::Ownership { problem, .. }) => {
            assert_eq!(problem, "read when it holds nothing")
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_hand_written_impl_debug_runs_inside_a_value_and_inside_a_ref() {
    let by_impl = "struct P { x: i64 }\nimpl Debug for P { fun debug(self): string = \"p\"; }\n\
                   fun main(console: Console) { console.println([P { x: 1 }].debug()); }";
    assert_eq!(crate::mir::test_util::ran(by_impl), ("[p]\n".into(), 0));
    // A `Ref`'s form wraps its contents' own, written in Lugha.
    let in_ref = "struct P { x: i64 }\nimpl Debug for P { fun debug(self): string = \"p\"; }\n\
                  fun main(console: Console) { console.println(Ref.new(P { x: 1 }).debug()); }";
    assert_eq!(crate::mir::test_util::ran(in_ref), ("Ref(p)\n".into(), 0));
    let own = "struct P { x: i64 }\nimpl P { fun debug(self): string = \"p\"; }\n\
               fun main(console: Console) { console.println(P { x: 1 }.debug()); }";
    // A type's own `debug` wins over the debug form, as any own method.
    assert_eq!(crate::mir::test_util::ran(own), ("p\n".into(), 0));
}

/// `debug(x)` prints only where the runtime says so: compiled code at
/// `-O2` drops the print, as a dependency's `debug` builds there.
#[test]
fn debug_prints_only_when_debugging() {
    let src = "fun main(console: Console) { console.println(debug(1 + 2)); }";
    let printed = crate::mir::test_util::printed(src);
    assert!(printed.contains("rt.debugging()"), "in\n{printed}");
    assert_eq!(ran(src), ("3\n".into(), 0));
}
