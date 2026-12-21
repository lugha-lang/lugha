//! The operators the built-in ones don't cover, constants, `for … of mut`
//! and variants as values, each checked against what compiled lughac does.
use crate::mir::test_util::{bodies, ran};
const OBJECTIVE: &str = "const LIMIT: i64 = 3;\nconst SQUARES: i64[] = squares(LIMIT);\nconst ORIGIN: Point = Point { x: 0, y: 0 };\n\nstruct Point { x: i64, y: i64 } with Eq, Ord\n\nstruct Vec2 { x: f64, y: f64 }\n\nimpl Add for Vec2 {\n    fun add(self, o: Vec2): Vec2 = Vec2 { x: self.x + o.x, y: self.y + o.y };\n}\n\nimpl Mul<Vec2> for f64 {\n    fun mul(self, v: Vec2): Vec2 = Vec2 { x: self * v.x, y: self * v.y };\n}\n\nenum Shape { Circle(f64), Square(f64) }\n\nfun squares(n: i64): i64[] {\n    let mut out: i64[] = [];\n    for i in 0..n {\n        out.push(i * i);\n    }\n    out\n}\n\nfun main(console: Console) {\n    console.println(SQUARES.debug());\n    let mut xs = SQUARES;\n    xs.push(LIMIT);\n    console.println(\"{xs.len} {SQUARES.len}\");\n    let p = Point { x: 1, y: 2 };\n    console.println(\"{p == ORIGIN} {ORIGIN < p} {p <= p}\");\n    console.println((\"b\", 1) > (\"a\", 9));\n    console.println([1, 2] == [1, 2]);\n    console.println(Some(3) == Some(3));\n    console.println(() == ());\n    let v = 2.0 * Vec2 { x: 1.0, y: 2.0 } + Vec2 { x: 0.5, y: 0.5 };\n    console.println(\"{v.x} {v.y}\");\n    console.println(([1] + [2, 3]).debug());\n    let flags: u8 = 0b1010;\n    console.println(\"{flags & 0b0010} {flags | 1} {flags ^ 0xff} {~flags} {flags << 2} {flags >> 1}\");\n    console.println(-16 >> 2);\n    let mut ps = [Point { x: 1, y: 1 }, Point { x: 2, y: 2 }];\n    for q of mut ps {\n        q.x *= 10;\n    }\n    console.println(\"{ps[0].x} {ps[1].x}\");\n    let make = Shape.Circle;\n    match make(1.5) {\n        .Circle(r) => console.println(r),\n        .Square(s) => console.println(s),\n    }\n    let n = 70;\n    console.println(1 << n);\n}\n";
const OPERATORS: &str = "struct Point { x: i64, y: i64 } with Eq, Ord\n\nstruct Vec2 { x: f64, y: f64 }\n\nimpl Add for Vec2 {\n    fun add(self, o: Vec2): Vec2 = Vec2 { x: self.x + o.x, y: self.y + o.y };\n}\n\nimpl Neg for Vec2 {\n    fun neg(self): Vec2 = Vec2 { x: -self.x, y: -self.y };\n}\n\nimpl Mul<Vec2> for f64 {\n    fun mul(self, v: Vec2): Vec2 = Vec2 { x: self * v.x, y: self * v.y };\n}\n\nenum Money { Cents(i64), Free } with Eq, Ord\n\nstruct Version { major: i64, minor: i64 }\n\nimpl Eq for Version {\n    fun eq(self, o: Version): bool = self.major == o.major;\n}\n\nfun main(console: Console) {\n    let p = Point { x: 1, y: 2 };\n    let o = Point { x: 0, y: 0 };\n    console.println(\"{p == o} {p != o} {o < p} {p <= p} {p > o} {o >= p}\");\n    console.println((\"b\", 1) > (\"a\", 9));\n    console.println((\"a\" + \"\", 1) == (\"a\", 1));\n    console.println([1, 2] == [1, 2]);\n    console.println([\"a\" + \"\"] != [\"a\"]);\n    console.println(Some(3) == Some(3));\n    console.println(() == ());\n    console.println(\"{Money.Cents(1) < Money.Free} {Money.Cents(5) == Money.Cents(5)} {Money.Cents(5) > Money.Cents(2)} {Money.Free == Money.Cents(1)}\");\n    console.println(Version { major: 1, minor: 2 } == Version { major: 1, minor: 9 });\n    let mut v = 2.0 * Vec2 { x: 1.0, y: 2.0 } + Vec2 { x: 0.5, y: 0.5 };\n    v += -v + Vec2 { x: 1.0, y: 1.0 };\n    console.println(\"{v.x} {v.y}\");\n    let mut xs = [1] + [2, 3];\n    xs += [4];\n    let words = [\"a\" + \"\"] + [\"b\" + \"\"];\n    console.println(\"{xs.debug()} {words.debug()}\");\n}\n";
const BITS: &str = "fun main(console: Console) {\n    let flags: u8 = 0b1010;\n    console.println(\"{flags & 0b0010} {flags | 1} {flags ^ 0xff} {~flags} {flags << 2} {flags >> 1}\");\n    console.println(-16 >> 2);\n    let a: i8 = -128;\n    let b: u8 = 255;\n    console.println(\"{a >> 7} {b >> 7} {a << 0} {b << 7} {~a} {~0}\");\n    let mut h: u64 = 7;\n    h ^= 3;\n    h <<= 60;\n    h |= 1;\n    h &= 0xffff;\n    console.println(h);\n    let n: i32 = 32;\n    console.println(1 << (n - 1));\n    let neg = -1;\n    console.println(1 << neg);\n}\n";
const OF_MUT: &str = "struct P { x: i64 }\n\nstruct Grid { cells: i64[][] }\n\nfun main(console: Console) {\n    let mut ps = [P { x: 1 }, P { x: 2 }, P { x: 3 }];\n    for q of mut ps {\n        q.x *= 10;\n    }\n    console.println(\"{ps[0].x} {ps[1].x} {ps[2].x}\");\n    let mut xs = [1, 2, 3, 4, 5];\n    for x of mut xs {\n        if x == 2 {\n            continue;\n        }\n        if x == 4 {\n            break;\n        }\n        x += 100;\n    }\n    console.println(xs.debug());\n    let mut g = Grid { cells: [[1], [2, 3]] };\n    for row of mut g.cells {\n        row.push(0);\n    }\n    console.println(g.cells.debug());\n    let mut r = [[\"a\" + \"\"], [\"b\" + \"\"]];\n    let keep = r;\n    for s of mut r[0] {\n        s = s + \"!\";\n        let s = \"hidden\";\n        console.println(s);\n    }\n    console.println(\"{r.debug()} {keep.debug()}\");\n}\n";
const CONSTS: &str = "const BASE: string = \"n\" + \"=\";\nconst NAMES: string[] = [BASE + \"a\", BASE + \"b\"];\nconst TWICE: i64 = double(LIMIT);\nconst LIMIT: i64 = 21;\n\nenum Shape { Circle(f64), Square(f64), Dot }\n\nfun double(x: i64): i64 = x * 2;\n\nfun main(console: Console) {\n    let mut copy = NAMES;\n    copy.push(\"c\");\n    console.println(\"{NAMES.debug()} {copy.debug()} {TWICE}\");\n    let make = Shape.Circle;\n    let shapes = [make(1.5), Shape.Square(2.0)];\n    console.println(shapes.len);\n    let wrap: fun(i64): Option<i64> = Some;\n    let label: fun(string): Option<string> = Some;\n    console.println(\"{wrap(3).debug()} {label(BASE).debug()}\");\n    match make(2.5) {\n        .Circle(r) => console.println(r),\n        _ => console.println(\"other\"),\n    }\n}\n";
const BAD_CONST: &str = "const ZERO: i64 = 0;\nconst BAD: i64 = 10 / ZERO;\n\nfun main(console: Console) {\n    console.println(\"never\");\n    console.println(BAD);\n}\n";

#[test]
fn every_gap_runs_as_compiled_code() {
    let printed = "[0, 1, 4]\n4 3\nfalse true true\ntrue\ntrue\ntrue\ntrue\n2.5 4.5\n[1, 2, 3]\n2 11 245 245 40 5\n-4\n10 20\n1.5\n";
    assert_eq!(ran(OBJECTIVE), (printed.into(), 101));
}

#[test]
fn equality_ordering_and_operator_blocks_reach_the_right_item() {
    let printed = "false true true true true false\ntrue\ntrue\ntrue\nfalse\ntrue\ntrue\ntrue true true false\ntrue\n1.0 1.0\n[1, 2, 3, 4] [\"a\", \"b\"]\n";
    assert_eq!(ran(OPERATORS), (printed.into(), 0));
}

#[test]
fn bit_operators_keep_to_the_rules_at_their_edges() {
    let printed = "2 11 245 245 40 5\n-4\n-1 1 -128 128 127 -1\n1\n-2147483648\n";
    assert_eq!(ran(BITS), (printed.into(), 101));
}

#[test]
fn a_mut_loop_variable_is_the_element_itself() {
    let printed = "10 20 30\n[101, 2, 103, 4, 5]\n[[1, 0], [2, 3, 0]]\nhidden\n[[\"a!\"], [\"b\"]] [[\"a\"], [\"b\"]]\n";
    assert_eq!(ran(OF_MUT), (printed.into(), 0));
}

#[test]
fn constants_are_computed_before_main_and_read_as_copies() {
    // Nothing is left live: `ran` fails a run that ends holding objects,
    // the constants' own values included.
    let printed = "[\"n=a\", \"n=b\"] [\"n=a\", \"n=b\", \"c\"] 42\n2\nSome(3) Some(\"n=\")\n2.5\n";
    assert_eq!(ran(CONSTS), (printed.into(), 0));
}

#[test]
fn a_constant_that_panics_ends_the_program_before_main() {
    assert_eq!(ran(BAD_CONST), (String::new(), 101));
}

#[test]
fn operators_constants_and_variant_values_print_as_written() {
    let text = crate::mir::print(&bodies(OBJECTIVE));
    for line in [
        "bitand _80, const 2",
        "bitnot _80",
        "shl _80, const 2",
        "global SQUARES",
        "fun $const.SQUARES(): i64[]",
        "fun $variant.Shape.Circle(_1: env, _2: f64): Shape",
        "call $prelude.Eq@struct.eq<Point>(_21, _23)",
        "call $prelude.Ord@struct.cmp<Point>(_27, _21)",
        "call $prelude.Eq@array.eq<i64>(_47, _48)",
        "call Mul<Vec2>@f64.mul(",
        "call Vec2.add@Add(",
    ] {
        assert!(text.contains(line), "{line} in {text}");
    }
}

#[test]
fn units_order_as_equal_and_both_sides_run() {
    let src = "fun unit(console: Console, s: string) { console.print(s); }\n\
               fun main(console: Console) {\n\
               console.println(\" {unit(console, \"a\") < unit(console, \"b\")}\");\n\
               console.println(\"{() <= ()} {() > ()} {() >= ()}\");\n}\n";
    assert_eq!(ran(src), ("ab false\ntrue false true\n".into(), 0));
}

#[test]
fn a_constant_pattern_on_a_struct_or_enum_calls_its_eq() {
    let src = "struct Point { x: i64, y: i64 } with Eq\n\
               enum Light { Red, Green(i64) } with Eq\n\
               struct Loose { a: i64, b: i64 }\n\
               impl Eq for Loose { fun eq(self, o: Loose): bool = self.a == o.a; }\n\
               const ORIGIN: Point = Point { x: 0, y: 0 };\n\
               const GO: Light = Light.Green(1);\n\
               const ONE: Loose = Loose { a: 1, b: 0 };\n\
               fun place(p: Point): string = match p { == ORIGIN => \"origin\", _ => \"elsewhere\" };\n\
               fun light(l: Light): string = match l { == GO => \"go\", _ => \"wait\" };\n\
               fun loose(l: Loose): string = match l { == ONE => \"one\", _ => \"other\" };\n\
               fun main(console: Console) {\n\
               console.println(\"{place(Point { x: 0, y: 0 })} {place(Point { x: 1, y: 0 })}\");\n\
               console.println(\"{light(Light.Green(1))} {light(Light.Green(2))} {light(Light.Red)}\");\n\
               console.println(\"{loose(Loose { a: 1, b: 9 })} {loose(Loose { a: 2, b: 0 })}\");\n}\n";
    assert_eq!(
        ran(src),
        ("origin elsewhere\ngo wait wait\none other\n".into(), 0)
    );
}
