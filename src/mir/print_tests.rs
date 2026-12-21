use crate::mir::test_util::printed;

#[test]
fn a_loop_and_a_call_print_as_blocks() {
    let src = "fun sum_to(n: i64): i64 {\n    let mut i = 0;\n    let mut s = 0;\n    \
               while i < n { s += i; i += 1; }\n    s\n}\n\
               fun main(console: Console) { console.println(sum_to(10)); }\n";
    let expected = "\
table i64 as $prelude.Display { show: $prelude.Display@i64.show }

fun main(_1: $prelude.Console)
  let _2: $prelude.Console
  let _3: i64
  let _4: $prelude.Display
  let _5: ()
bb0: _2 = _1; _3 = call sum_to(const 10) -> bb1
bb1 (unwind bb3): _4 = box _3 as $prelude.Display via i64; _5 = call dyn _2.println(_4) -> bb2
bb2: release _4; _0 = const (); return
bb3: release _4; resume

fun sum_to(_1: i64): i64
  let _2: i64  // i
  let _3: i64  // s
  let _4: bool
bb0: _2 = const 0; _3 = const 0; goto bb1
bb1: _4 = lt _2, _1; branch _4 -> bb2, bb3
bb2: _3 = add _3, _2; _2 = add _2, const 1; goto bb1
bb3: _0 = _3; return
";
    assert_eq!(printed(src), expected);
}

#[test]
fn a_range_loop_has_a_step_block_and_casts_print() {
    let src = "fun main(console: Console) {\n    let last: i32 = 3;\n    let mut total: i64 = 0;\n    \
               for i in 0..=last {\n        total += (i * i) as i64;\n    }\n    \
               console.println(total);\n}\n";
    let expected = "\
table i64 as $prelude.Display { show: $prelude.Display@i64.show }

fun main(_1: $prelude.Console)
  let _2: i32  // last
  let _3: i64  // total
  let _4: i32
  let _5: i32
  let _6: bool
  let _7: i32  // i
  let _8: i32
  let _9: i64
  let _10: bool
  let _11: $prelude.Display
  let _12: ()
bb0: _2 = const 3; _3 = const 0; _4 = const 0; _5 = _2; goto bb1
bb1: _6 = le _4, _5; branch _6 -> bb2, bb3
bb2: _7 = _4; _8 = mul _7, _7; _9 = cast _8 as i64; _3 = add _3, _9; goto bb4
bb3 (unwind bb7): _11 = box _3 as $prelude.Display via i64; _12 = call dyn _1.println(_11) -> bb5
bb4: _10 = eq _4, _5; branch _10 -> bb3, bb6
bb5: release _11; _0 = const (); return
bb6: _4 = add _4, const 1; goto bb1
bb7: release _11; resume
";
    assert_eq!(printed(src), expected);
}

#[test]
fn data_and_patterns_print_with_places_and_switches() {
    let src = "enum Shape { Square(i64), Rect(i64, i64) }\nstruct Box { shape: Shape, count: i64 }\n\nfun area(s: Shape): i64 = match s {\n    .Square(n) => n * n,\n    .Rect(w, h) => w * h,\n};\n\nfun main(console: Console) {\n    let boxes = [Box { shape: Shape.Square(3), count: 2 }, Box { shape: Shape.Rect(2, 5), count: 1 }];\n    let mut total = 0;\n    for b of boxes { total += area(b.shape) * b.count; }\n    console.println(total);\n}\n";
    let expected = "\
table i64 as $prelude.Display { show: $prelude.Display@i64.show }

fun main(_1: $prelude.Console)
  let _2: Shape
  let _3: Box
  let _4: Shape
  let _5: Box
  let _6: Box[]
  let _7: Box[]  // boxes
  let _8: i64  // total
  let _9: Box[]
  let _10: i64
  let _11: i64
  let _12: bool
  let _13: Box  // b
  let _14: i64
  let _15: i64
  let _16: $prelude.Display
  let _17: ()
bb0: _2 = Shape.Square(const 3); _3 = Box { shape: _2, count: const 2 }; _4 = Shape.Rect(const 2, const 5); _5 = Box { shape: _4, count: const 1 }; _6 = [_3, _5]; _7 = move _6; _8 = const 0; _9 = move _7; _10 = len _9; _11 = const 0; goto bb1
bb1: _12 = lt _11, _10; branch _12 -> bb2, bb3
bb2 (unwind bb7): _13 = _9[_11]; _14 = call area(_13.shape) -> bb4
bb3 (unwind bb8): release _9; _16 = box _8 as $prelude.Display via i64; _17 = call dyn _1.println(_16) -> bb5
bb4 (unwind bb7): _15 = mul _14, _13.count; _8 = add _8, _15; goto bb6
bb5: release _16; _0 = const (); return
bb6 (unwind bb7): _11 = add _11, const 1; goto bb1
bb7: release _9; resume
bb8: release _16; resume

fun area(_1: Shape): i64
  let _2: i64
  let _3: i64  // n
  let _4: i64
  let _5: i64  // w
  let _6: i64  // h
  let _7: i64
bb0: switch variant _1 -> [Square: bb1], otherwise bb2
bb1: _3 = _1.Square.0; _4 = mul _3, _3; _2 = _4; goto bb3
bb2: switch variant _1 -> [Rect: bb4], otherwise bb5
bb3: _0 = _2; return
bb4: _5 = _1.Rect.0; _6 = _1.Rect.1; _7 = mul _5, _6; _2 = _7; goto bb3
bb5: unreachable
";
    assert_eq!(printed(src), expected);
}

#[test]
fn strings_and_floats_print_with_concat_and_text() {
    let src = "struct Item { name: string, price: f64 }\n\nfun label(i: Item): string = match i.name {\n    \"tea\" => \"hot\",\n    _ => \"cold\",\n};\n\nfun main(console: Console) {\n    let items = [Item { name: \"tea\", price: 2.5 }, Item { name: \"juice\", price: 1.25 }];\n    let mut total = 0.0;\n    let mut names = \"\";\n    for i of items {\n        total += i.price;\n        names += i.name;\n    }\n    console.println(\"{names} {names.len} {total} {label(items[1])}\");\n    console.println(\"ab\" < \"abc\");\n}\n";
    let expected = "\
table string as $prelude.Display { show: $prelude.Display@string.show }
table bool as $prelude.Display { show: $prelude.Display@bool.show }

fun main(_1: $prelude.Console)
  let _2: Item
  let _3: Item
  let _4: Item[]
  let _5: Item[]  // items
  let _6: f64  // total
  let _7: string  // names
  let _8: Item[]
  let _9: i64
  let _10: i64
  let _11: bool
  let _12: Item  // i
  let _13: $prelude.Console
  let _14: string
  let _15: i64
  let _16: string
  let _17: string
  let _18: string
  let _19: string
  let _20: string
  let _21: string
  let _22: i64
  let _23: string
  let _24: string
  let _25: $prelude.Display
  let _26: ()
  let _27: bool
  let _28: $prelude.Display
  let _29: ()
  let _30: string
bb0: _2 = Item { name: const \"tea\", price: const 2.5 }; _3 = Item { name: const \"juice\", price: const 1.25 }; _4 = [move _2, move _3]; _5 = move _4; _6 = const 0.0; _7 = const \"\"; _8 = _5; _9 = len _8; _10 = const 0; goto bb1
bb1: _11 = lt _10, _9; branch _11 -> bb2, bb3
bb2 (unwind bb8): retain _8[_10]; _12 = _8[_10]; _6 = add _6, _12.price; _30 = concat _7, _12.name; release _7; release _12; _7 = move _30; goto bb4
bb3 (unwind bb9): _13 = _1; _14 = concat _7, const \" \"; _15 = len _7; release _7; _16 = text _15; _17 = concat _14, _16; release _14; release _16; _18 = concat _17, const \" \"; release _17; _19 = text _6; _20 = concat _18, _19; release _18; release _19; _21 = concat _20, const \" \"; release _20; _22 = const 1; _23 = call label(_5[_22]) -> bb5
bb4 (unwind bb8): _10 = add _10, const 1; goto bb1
bb5 (unwind bb10): release _5; _24 = concat _21, _23; release _21; release _23; _25 = box move _24 as $prelude.Display via string; _26 = call dyn _13.println(_25) -> bb6
bb6 (unwind bb11): release _25; _27 = lt const \"ab\", const \"abc\"; _28 = box _27 as $prelude.Display via bool; _29 = call dyn _1.println(_28) -> bb7
bb7: release _28; _0 = const (); return
bb8: release _5; release _7; resume
bb9: release _5; release _21; resume
bb10: release _25; resume
bb11: release _28; resume

fun label(_1: Item): string
  let _2: string
  let _3: bool
bb0: _3 = eq _1.name, const \"tea\"; branch _3 -> bb1, bb2
bb1: _2 = const \"hot\"; goto bb3
bb2: _2 = const \"cold\"; goto bb3
bb3: _0 = move _2; return
";
    assert_eq!(printed(src), expected);
}

#[test]
fn a_panic_unwinds_through_cleanup_blocks() {
    let src = "fun check(n: i64): i64 {\n    if n > 2 { panic(\"too big\"); }\n    n\n}\n\nfun main(console: Console) {\n    let names = [\"a\" + \"b\", \"c\"];\n    for i in 0..5 {\n        let label = names[0] + \"!\";\n        console.println(check(i));\n        console.println(label);\n    }\n}\n";
    let expected = "\
table i64 as $prelude.Display { show: $prelude.Display@i64.show }
table string as $prelude.Display { show: $prelude.Display@string.show }

fun main(_1: $prelude.Console)
  let _2: string
  let _3: string[]
  let _4: string[]  // names
  let _5: i64
  let _6: i64
  let _7: bool
  let _8: i64  // i
  let _9: i64
  let _10: string
  let _11: string  // label
  let _12: $prelude.Console
  let _13: i64
  let _14: $prelude.Display
  let _15: ()
  let _16: $prelude.Display
  let _17: ()
bb0: _2 = concat const \"a\", const \"b\"; _3 = [move _2, const \"c\"]; _4 = move _3; _5 = const 0; _6 = const 5; goto bb1
bb1: _7 = lt _5, _6; branch _7 -> bb2, bb3
bb2 (unwind bb9): _8 = _5; _9 = const 0; _10 = concat _4[_9], const \"!\"; _11 = move _10; _12 = _1; goto bb4
bb3: release _4; _0 = const (); return
bb4 (unwind bb10): _13 = call check(_8) -> bb5
bb5 (unwind bb11): _14 = box _13 as $prelude.Display via i64; _15 = call dyn _12.println(_14) -> bb6
bb6 (unwind bb12): release _14; _16 = box move _11 as $prelude.Display via string; _17 = call dyn _1.println(_16) -> bb7
bb7: release _16; goto bb8
bb8 (unwind bb9): _5 = add _5, const 1; goto bb1
bb9: release _4; resume
bb10: release _4; release _11; resume
bb11: release _4; release _11; release _14; resume
bb12: release _4; release _16; resume

fun check(_1: i64): i64
  let _2: bool
bb0: _2 = gt _1, const 2; branch _2 -> bb1, bb2
bb1: panic const \"too big at test.la:2:16\"
bb2: goto bb3
bb3: _0 = _1; return
";
    assert_eq!(printed(src), expected);
}
