use crate::mir::test_util::{bodies, ran};
use crate::mir::{Block, BlockId, Place, Statement, Terminator, verify};

const OBJECTIVE: &str = "fun check(console: Console, n: i64): i64 {\n    let label = \"check \" + \"{n}\";\n    defer console.println(label);\n    if n > 1 { panic(\"too big\"); }\n    n\n}\n\nfun main(console: Console) {\n    for i in 0..3 {\n        defer console.println(\"iteration {i}\");\n        console.println(check(console, i));\n    }\n}\n";

#[test]
fn a_panic_runs_the_pending_defers_of_every_frame() {
    let printed = "check 0\n0\niteration 0\ncheck 1\n1\niteration 1\ncheck 2\niteration 2\n";
    assert_eq!(ran(OBJECTIVE), (printed.into(), 101));
}

#[test]
fn chains_print_as_unwind_blocks() {
    let expected = "\
fun main(_1: Console)
  let _2: i64
  let _3: i64
  let _4: bool
  let _5: i64  // i
  let _6: string
  let _7: string
  let _8: ()
  let _9: i64
  let _10: ()
  let _11: string
  let _12: string
  let _13: ()
bb0: _2 = const 0; _3 = const 3; goto bb1
bb1: _4 = lt _2, _3; branch _4 -> bb2, bb3
bb2: _5 = _2; goto bb4
bb3: _0 = const (); return
bb4 (unwind bb9): _9 = call check(_1, _5) -> bb5
bb5 (unwind bb9): _10 = call Console.println(_1, _9) -> bb6
bb6 (unwind bb10): _11 = text _5; _12 = concat const \"iteration \", _11; release _11; _13 = call Console.println(_1, _12) -> bb7
bb7: release _12; goto bb8
bb8: _2 = add _2, const 1; goto bb1
bb9 (unwind bb12): _6 = text _5; _7 = concat const \"iteration \", _6; release _6; _8 = call Console.println(_1, _7) -> bb11
bb10: release _12; resume
bb11: release _7; resume
bb12: release _7; resume

fun check(_1: Console, _2: i64): i64
  let _3: string
  let _4: string
  let _5: string  // label
  let _6: ()
  let _7: bool
  let _8: i64
  let _9: ()
bb0: _3 = text _2; _4 = concat const \"check \", _3; release _3; _5 = move _4; goto bb1
bb1: _7 = gt _2, const 1; branch _7 -> bb2, bb3
bb2 (unwind bb7): panic const \"too big at test.la:4:16\"
bb3: goto bb4
bb4: _8 = _2; goto bb5
bb5 (unwind bb8): _9 = call Console.println(_1, _5) -> bb6
bb6: release _5; _0 = _8; return
bb7 (unwind bb8): _6 = call Console.println(_1, _5) -> bb9
bb8: release _5; resume
bb9: release _5; resume
";
    assert_eq!(crate::mir::print(&bodies(OBJECTIVE)), expected);
}

#[test]
fn every_way_out_runs_the_defers_innermost_first() {
    let src = "fun early(console: Console, x: i64): i64 { defer console.println(\"early {x}\"); \
               if x > 0 { defer console.println(\"positive\"); return x * 10; } 0 }\n\
               fun half(n: i64): Result<i64, string> = if n % 2 == 0 { Ok(n / 2) } else { Err(\"odd\") };\n\
               fun quarter(console: Console, n: i64): Result<i64, string> { \
               defer console.println(\"quarter {n}\"); let h = half(n)?; half(h) }\n\
               fun main(console: Console) { console.println(early(console, 2)); console.println(early(console, 0)); \
               if let .Err(e) = quarter(console, 3) { console.println(e); } \
               outer: for i in 0..4 { defer console.println(\"i {i}\"); \
               for j in 0..3 { defer console.println(\"j {j}\"); \
               if j == 1 { continue; } if i == 1 { continue outer; } if i == 2 { break outer; } } } }";
    let printed = "positive\nearly 2\n20\nearly 0\n0\nquarter 3\nodd\n\
                   j 0\nj 1\nj 2\ni 0\nj 0\ni 1\nj 0\ni 2\n";
    assert_eq!(ran(src), (printed.into(), 0));
}

#[test]
fn defers_read_values_as_they_are_when_they_run_and_tails_are_held() {
    let src = "fun count(console: Console): i64 { let mut n = 1; defer { n += 100; console.println(n); } return n; }\n\
               fun main(console: Console) { let s = \"a\" + \"b\"; defer console.println(s); \
               let mut n = 1; defer console.println(\"n = {n}\"); n = 2; let n = 10; \
               let total = { let mut t = 5; defer { t = 0; } t * 2 }; \
               let word = { let mut w = \"x\" + \"y\"; defer { w = \"gone\" + \"\"; } w }; \
               console.println(count(console)); console.println(\"{n} {total} {word}\"); }";
    assert_eq!(ran(src), ("101\n1\n10 10 xy\nn = 2\nab\n".into(), 0));
}

#[test]
fn a_panicking_defer_runs_only_those_reached_before_it() {
    let src = "fun boom(console: Console, n: i64) { console.println(n); if n == 2 { panic(\"in defer\"); } }\n\
               fun main(console: Console) { let s = \"held\" + \"\"; defer boom(console, 1); \
               defer boom(console, 2); defer boom(console, 3); console.println(s); }";
    assert_eq!(ran(src), ("held\n3\n2\n1\n".into(), 101));
}

#[test]
fn a_panic_while_unwinding_ends_the_run() {
    let src = "fun main(console: Console) { defer console.println(\"outer, not run\"); \
               defer { console.println(\"cleaning up\"); panic(\"cleanup failed\"); }; \
               let s = \"a\" + \"b\"; panic(s); }";
    assert_eq!(ran(src), ("cleaning up\n".into(), 101));
}

#[test]
fn a_cleanup_letting_go_of_what_the_chain_reads_is_rejected() {
    let mut bodies = bodies(OBJECTIVE);
    let check = bodies
        .iter_mut()
        .find(|b| b.name == "check")
        .expect("lowered");
    // The `panic` goes straight to the chain, which prints `label` (`_5`).
    let (at, chain) = check
        .blocks
        .iter()
        .enumerate()
        .find_map(|(i, b)| match (&b.terminator, b.unwind) {
            (Terminator::Panic(_), Some(chain)) => Some((i, chain)),
            _ => None,
        })
        .expect("the panic has an unwind block");
    check.blocks.push(Block {
        statements: vec![Statement::Release(Place::local(crate::mir::Local(5)))],
        terminator: Terminator::Goto(chain),
        unwind: None,
    });
    check.blocks[at].unwind = Some(BlockId(check.blocks.len() as u32 - 1));
    assert!(verify(check).is_err());
}
