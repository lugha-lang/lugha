use crate::mir::test_util::{bodies, ran};
use crate::mir::{
    Block, BlockId, Body, Const, Invalid, Local, LocalDecl, Operand, Place, Rvalue, Statement,
    Stop, Terminator, Ty, print, run, verify,
};

/// What `src` prints; `ran` also checks every object was freed.
fn prints(src: &str) -> String {
    let (out, code) = ran(src);
    assert_eq!(code, 0, "{src}");
    out
}

#[test]
fn a_string_made_and_dropped_is_freed() {
    let src = "fun main(console: Console) { let s = \"a\" + \"b\"; let t = s + \"c\"; \
               console.println(t); let unused = \"x\" + \"y\"; }";
    assert_eq!(prints(src), "abc\n");
}

#[test]
fn writing_a_copy_leaves_the_original() {
    let src = "fun main(console: Console) { let a = [\"x\", \"y\"]; let mut b = a; \
               b[0] = \"z\" + \"\"; let mut c = b; c[1] = \"w\"; \
               console.println(a[0] + a[1] + b[0] + b[1] + c[0] + c[1]); }";
    assert_eq!(prints(src), "xyzyzw\n");
}

#[test]
fn structs_with_counted_fields_copy_overwrite_and_free() {
    let src = "struct P { name: string, tags: string[] }\n\
               fun main(console: Console) { let mut p = P { name: \"a\" + \"b\", tags: [\"t\"] }; \
               let q = p; p.name = \"c\" + \"d\"; p.tags[0] = \"u\"; p = P { name: \"e\", ..q }; \
               console.println(p.name + q.name + p.tags[0] + q.tags[0]); }";
    assert_eq!(prints(src), "eabtt\n");
}

#[test]
fn a_recursive_list_is_shared_and_freed() {
    let src = "enum L { Nil, Cons(string, L) }\n\
               fun len(l: L): i64 = match l { .Nil => 0, .Cons(_, t) => 1 + len(t) };\n\
               fun main(console: Console) { let mut l = L.Nil; \
               for i in 0..5 { l = L.Cons(\"n\" + \"\", l); } let m = l; \
               console.println(len(l) + len(m)); }";
    assert_eq!(prints(src), "10\n");
}

#[test]
fn leaving_by_break_continue_and_return_lets_go() {
    let src = "fun find(xs: string[], s: string): i64 { let mut i = 0; \
               for x of xs { let y = x + \"\"; if y == s { return i; } i += 1; } 0 - 1 }\n\
               fun main(console: Console) { let xs = [\"a\", \"b\", \"c\"]; \
               console.println(find(xs, \"b\")); console.println(find(xs, \"z\")); \
               let mut n = 0; loop { let t = \"t\" + \"\"; n += 1; if n < 3 { continue; } \
               if t.len == 1 { break; } } console.println(n); }";
    assert_eq!(prints(src), "1\n-1\n3\n");
}

#[test]
fn a_callee_storing_a_borrowed_argument_retains_it() {
    let src = "struct Box { item: string }\n\
               fun wrap(s: string): Box = Box { item: s };\n\
               fun pick(a: string, b: string): string = if a.len > b.len { a } else { b };\n\
               fun main(console: Console) { let s = \"ab\" + \"c\"; let b = wrap(s); \
               console.println(b.item + s + pick(s, \"x\")); }";
    assert_eq!(prints(src), "abcabcabc\n");
}

#[test]
fn the_last_use_of_a_local_moves_instead_of_retaining() {
    let src = "fun main(console: Console) { let xs = [\"a\" + \"\"]; let ys = xs; \
               console.println(ys[0]); }";
    let text = print(&bodies(src));
    assert!(text.contains("= move _"), "{text}");
    assert!(!text.contains("retain"), "{text}");
}

fn string() -> LocalDecl {
    LocalDecl {
        ty: Ty::Str,
        name: None,
        counted: true,
    }
}

/// `main` with `_0: ()` and `_1: string`, one block of `statements`
/// ending in `return`.
fn main_of(statements: Vec<Statement>) -> Body {
    main_with(vec![Block {
        statements,
        terminator: Terminator::Return,
    }])
}

fn main_with(blocks: Vec<Block>) -> Body {
    Body {
        name: "main".into(),
        params: 0,
        locals: vec![
            LocalDecl {
                ty: Ty::Unit,
                name: None,
                counted: false,
            },
            string(),
            LocalDecl {
                ty: Ty::Bool,
                name: None,
                counted: false,
            },
        ],
        blocks,
        frame_bytes: 0,
    }
}

fn made() -> Statement {
    let s = |t: &str| Operand::Const(Const::Str(t.into()));
    Statement::Assign(Place::local(Local(1)), Rvalue::Concat(s("a"), s("b")))
}

fn release() -> Statement {
    Statement::Release(Place::local(Local(1)))
}

fn unit() -> Statement {
    Statement::Assign(
        Place::local(Local(0)),
        Rvalue::Use(Operand::Const(Const::Unit)),
    )
}

fn read() -> Statement {
    Statement::Assign(Place::local(Local(2)), Rvalue::Len(Place::local(Local(1))))
}

#[test]
fn balanced_counting_is_accepted_and_runs() {
    let body = main_of(vec![made(), read(), release(), unit()]);
    assert_eq!(verify(&body), Ok(()));
    assert_eq!(run(&[body], &mut Vec::new()), Ok(0));
}

#[test]
fn a_leak_a_double_release_and_a_read_after_release_are_caught() {
    let problem = |body: &Body| match verify(body) {
        Err(Invalid::Ownership { problem, .. }) => problem,
        other => panic!("{other:?}"),
    };
    let leak = main_of(vec![made(), unit()]);
    assert_eq!(problem(&leak), "still held at `return`");
    assert_eq!(
        run(&[leak], &mut Vec::new()),
        Err(Stop::Bug("1 objects leaked".into()))
    );
    let twice = main_of(vec![made(), release(), release(), unit()]);
    assert_eq!(problem(&twice), "released when it holds nothing");
    assert!(matches!(run(&[twice], &mut Vec::new()), Err(Stop::Bug(_))));
    let after = main_of(vec![made(), release(), read(), unit()]);
    assert_eq!(problem(&after), "read when it holds nothing");
    assert!(matches!(run(&[after], &mut Vec::new()), Err(Stop::Bug(_))));
}

#[test]
fn a_move_then_a_read_and_a_release_on_one_path_are_rejected() {
    let moved = main_of(vec![
        made(),
        Statement::Assign(Place::local(Local(1)), Rvalue::Use(Operand::Move(Local(1)))),
        release(),
        Statement::Release(Place::local(Local(1))),
        unit(),
    ]);
    assert!(matches!(verify(&moved), Err(Invalid::Ownership { .. })));
    // bb0 branches: bb1 releases, bb2 doesn't, both reach bb3.
    let goto = |b| Terminator::Goto(BlockId(b));
    let one_path = main_with(vec![
        Block {
            statements: vec![made(), read()],
            terminator: Terminator::Branch {
                cond: Operand::local(Local(2)),
                then: BlockId(1),
                else_: BlockId(2),
            },
        },
        Block {
            statements: vec![release()],
            terminator: goto(3),
        },
        Block {
            statements: vec![],
            terminator: goto(3),
        },
        Block {
            statements: vec![unit()],
            terminator: Terminator::Return,
        },
    ]);
    match verify(&one_path) {
        Err(Invalid::Ownership { problem, local, .. }) => {
            assert_eq!(problem, "held on one path into the block but not another");
            assert_eq!(local, Local(1));
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_borrowed_parameter_is_never_let_go_of() {
    let mut body = main_of(vec![Statement::Release(Place::local(Local(1))), unit()]);
    body.params = 1;
    body.name = "f".into();
    match verify(&body) {
        Err(Invalid::Ownership { problem, .. }) => {
            assert_eq!(problem, "a borrowed parameter let go of");
        }
        other => panic!("{other:?}"),
    }
}
