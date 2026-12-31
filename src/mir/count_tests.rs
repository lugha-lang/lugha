use crate::mir::test_util::{bodies, ran};
use crate::mir::{
    Block, BlockId, Body, Const, Invalid, Local, LocalDecl, Operand, Place, Program, Rvalue,
    Statement, Stop, Terminator, Ty, print, run, verify,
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
    let text = crate::mir::test_util::printed(src);
    assert!(text.contains("_5 = move _4;"), "{text}");
    // The one retain is the element printing boxes as a `Display`.
    assert_eq!(text.matches("retain").count(), 1, "{text}");
    assert!(text.contains("retain _5[_6]; _7 = box _5[_6]"), "{text}");
}

fn string() -> LocalDecl {
    LocalDecl {
        ty: Ty::Str,
        name: None,
        counted: true,
        borrows: None,
    }
}

/// `main` with `_0: ()` and `_1: string`, one block of `statements`
/// ending in `return`.
fn main_of(statements: Vec<Statement>) -> Body {
    main_with(vec![Block {
        statements,
        terminator: Terminator::Return,
        unwind: None,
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
                borrows: None,
            },
            string(),
            LocalDecl {
                ty: Ty::Bool,
                name: None,
                counted: false,
                borrows: None,
            },
        ],
        blocks,
        frame_bytes: 0,
        mutable: Vec::new(),
        owned: Vec::new(),
        env: Vec::new(),
        origin: crate::mir::Origin::Made,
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
    assert_eq!(
        run(
            &Program::from(vec![body]),
            &mut Vec::new(),
            Default::default()
        ),
        Ok(0)
    );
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
        run(
            &Program::from(vec![leak]),
            &mut Vec::new(),
            Default::default()
        ),
        Err(Stop::Bug("1 objects leaked".into()))
    );
    let twice = main_of(vec![made(), release(), release(), unit()]);
    assert_eq!(problem(&twice), "released when it holds nothing");
    assert!(matches!(
        run(
            &Program::from(vec![twice]),
            &mut Vec::new(),
            Default::default()
        ),
        Err(Stop::Bug(_))
    ));
    let after = main_of(vec![made(), release(), read(), unit()]);
    assert_eq!(problem(&after), "read when it holds nothing");
    assert!(matches!(
        run(
            &Program::from(vec![after]),
            &mut Vec::new(),
            Default::default()
        ),
        Err(Stop::Bug(_))
    ));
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
            unwind: None,
        },
        Block {
            statements: vec![release()],
            terminator: goto(3),
            unwind: None,
        },
        Block {
            statements: vec![],
            terminator: goto(3),
            unwind: None,
        },
        Block {
            statements: vec![unit()],
            terminator: Terminator::Return,
            unwind: None,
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

#[test]
fn a_panic_deep_in_calls_lets_go_of_every_frame() {
    // `ran` fails on a leak, after a panic as after a return.
    let src = "fun check(n: i64): i64 { if n > 2 { panic(\"too big: \" + \"!\"); } n }\n\
               fun deeper(s: string, n: i64): i64 { let t = s + \"?\"; check(n) + t.len }\n\
               fun main(console: Console) { let names = [\"a\" + \"b\", \"c\"]; \
               for i in 0..5 { let label = names[0] + \"!\"; \
               console.println(deeper(label, i)); console.println(label); } }";
    assert_eq!(ran(src), ("4\nab!\n5\nab!\n6\nab!\n".into(), 101));
}

#[test]
fn arithmetic_an_index_and_a_repeat_panic_with_strings_held() {
    let overflow = "fun main(console: Console) { let s = \"a\" + \"b\"; let mut n: i8 = 120; \
                    for i in 0..10 { let t = s + \"!\"; n += 1; console.println(t); } }";
    assert_eq!(ran(overflow).1, 101);
    let index = "fun main(console: Console) { let xs = [\"a\" + \"\", \"b\"]; let mut i = 0; \
                 loop { let t = xs[i] + \"!\"; console.println(t); i += 1; } }";
    assert_eq!(ran(index), ("a!\nb!\n".into(), 101));
    let repeat = "fun main(console: Console) { let s = \"a\" + \"b\"; let n = 0 - 1; \
                  let xs = [s; n]; console.println(xs.len); }";
    assert_eq!(ran(repeat), (String::new(), 101));
}

#[test]
fn question_mark_passes_payloads_and_returns_early() {
    let src = "fun first(xs: string[]): Option<string> = if xs.len > 0 { Some(xs[0]) } else { None };\n\
               fun shout(xs: string[]): Option<string> { let held = \"h\" + \"\"; \
               let s = first(xs)?; Some(s + held + \"!\") }\n\
               fun half(n: i64): Result<i64, string> = if n % 2 == 0 { Ok(n / 2) } else { Err(\"odd\" + \"\") };\n\
               fun quarter(n: i64): Result<i64, string> { let h = half(n)?; half(h) }\n\
               fun main(console: Console) { \
               if let .Some(s) = shout([\"a\" + \"b\"]) { console.println(s); } \
               if let .None = shout([]) { console.println(\"none\"); } \
               match quarter(8) { .Ok(n) => console.println(n), .Err(e) => console.println(e) } \
               match quarter(6) { .Ok(n) => console.println(n), .Err(e) => console.println(e) } \
               match quarter(3) { .Ok(n) => console.println(n), .Err(e) => console.println(e) } }";
    assert_eq!(prints(src), "abh!\nnone\n2\nodd\nodd\n");
}

/// [`main_of`]'s locals, with `_3: string` beside `_1`.
fn two_strings(blocks: Vec<Block>) -> Body {
    let mut body = main_with(blocks);
    body.locals.push(string());
    body
}

fn make(local: u32) -> Statement {
    let s = |t: &str| Operand::Const(Const::Str(t.into()));
    Statement::Assign(Place::local(Local(local)), Rvalue::Concat(s("a"), s("b")))
}

#[test]
fn a_block_whose_panics_hold_different_values_is_rejected() {
    // `[1; 1]` can panic (a negative count would): once before `_3` is
    // made and once after.
    let int = |n| {
        Operand::Const(Const::Int(
            n,
            crate::mir::IntTy {
                bits: 64,
                signed: true,
            },
        ))
    };
    let read = Statement::Assign(Place::local(Local(2)), Rvalue::Repeat(int(1), int(1), 0));
    let body = two_strings(vec![
        Block {
            statements: vec![make(1), read.clone(), make(3), read, release(), unit()],
            terminator: Terminator::Return,
            unwind: Some(BlockId(1)),
        },
        Block {
            statements: vec![release()],
            terminator: Terminator::Resume,
            unwind: None,
        },
    ]);
    match verify(&body) {
        Err(Invalid::Ownership { problem, .. }) => {
            assert_eq!(
                problem,
                "held at one place in the block that can panic but not another"
            );
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_cleanup_must_let_go_of_exactly_what_is_held() {
    let panics = |cleanup: Vec<Statement>| {
        two_strings(vec![
            Block {
                statements: vec![make(1), make(3), Statement::Release(Place::local(Local(3)))],
                terminator: Terminator::Panic(Operand::Const(Const::Str("x".into()))),
                unwind: Some(BlockId(1)),
            },
            Block {
                statements: cleanup,
                terminator: Terminator::Resume,
                unwind: None,
            },
        ])
    };
    let problem = |body: &Body| match verify(body) {
        Err(Invalid::Ownership { problem, .. }) => problem,
        other => panic!("{other:?}"),
    };
    assert_eq!(problem(&panics(vec![])), "still held at `resume`");
    let extra = vec![release(), Statement::Release(Place::local(Local(3)))];
    assert_eq!(problem(&panics(extra)), "released when it holds nothing");
    let right = panics(vec![release()]);
    assert_eq!(verify(&right), Ok(()));
    assert_eq!(
        run(
            &Program::from(vec![right]),
            &mut Vec::new(),
            Default::default()
        ),
        Err(Stop::Panic("x".into()))
    );
}

#[test]
fn a_place_assigned_its_own_value_changes_nothing() {
    let src = "fun main(console: Console) { let mut xs = [1, 2]; xs = { xs.push(4); xs }; \
               console.println(xs.len); }";
    assert_eq!(crate::mir::test_util::ran(src), ("3\n".into(), 0));
}

#[test]
fn a_weak_reference_is_counted_and_let_go() {
    let src = "fun main(console: Console) { let r = Ref.new(1); let w = Weak.new(r); \
               let v = w; console.println(v.get().is_some()); }";
    let printed = print(&bodies(src));
    for pin in ["let _6: Weak<i64>  // v", "_8 = weak_get _6; release _6;"] {
        assert!(printed.contains(pin), "{pin} in\n{printed}");
    }
    // `r`'s last use made `w`, so its box is gone.
    assert_eq!(ran(src), ("false\n".into(), 0));
}
