use crate::mir::test_util::{bodies, ran};
use crate::mir::verify::Invalid;
use crate::mir::{Local, Place, Statement};

const OBJECTIVE: &str = "interface Zero { fun zero(): Self; }\n\nimpl Zero for i64 { fun zero(): i64 = 0; }\n\nfun double(x: i64): i64 = x * 2;\n\nfun bigger<T: Ord>(a: T, b: T): T = if a > b { a } else { b };\n\nfun apply(f: fun(i64): i64, x: i64): i64 = f(x);\n\nfun start<T: Zero>(): T = T.zero();\n\nfun main(console: Console) {\n    let tag = \"n=\" + \"\";\n    let rate = 3;\n    let label = fun(x: i64): string = tag + to_string(x * rate);\n    let f = double;\n    let first: fun(i64, i64): i64 = bigger;\n    console.println(apply(f, 4));\n    console.println(apply(fun(x) = x + rate, 4));\n    console.println(label(5));\n    console.println(first(3, 9));\n    let fs = [double, fun(x: i64): i64 = x - rate];\n    console.println(fs[1](10));\n    console.println(to_string(2.5) + to_string(true));\n    console.println(parse_i64(\"-42\").debug());\n    console.println(parse_i64(\"4x\").debug());\n    let bytes: u8[] = [104, 105, 255];\n    console.println(string_from_utf8(bytes).debug());\n    let good: u8[] = [104, 105];\n    console.println(string_from_utf8(good).debug());\n    let mut a = [1, 2];\n    let mut b = [3];\n    swap(a, b);\n    console.println(\"{a.len} {b.len}\");\n    let n: i64 = start();\n    console.println(n);\n    let boom = fun(x: i64): i64 = x / (x - x);\n    defer console.println(\"still {tag}\");\n    console.println(boom(1));\n}\n";

const COPIES: &str = "struct Op { name: string, run: fun(i64): i64 }\n\nfun adder(k: i64): fun(i64): i64 = fun(x: i64): i64 = x + k;\n\nfun keep<T>(x: T): fun(): T = fun(): T = x;\n\nfun main(console: Console) {\n    let mut xs = [1, 2];\n    let size = fun(): i64 = xs.len;\n    xs.push(3);\n    console.println(\"{size()} {xs.len}\");\n    let op = Op { name: \"inc\" + \"\", run: fun(x: i64): i64 = x + 1 };\n    console.println(op.name + \" \" + to_string((op.run)(4)));\n    let add5 = adder(5);\n    console.println(add5(1));\n    let s = keep(\"k\" + \"\");\n    let n = keep(7);\n    console.println(s() + to_string(n()));\n}\n";

const NESTED: &str = "struct Counter { n: i64 }\n\nimpl Counter {\n    fun start(): Counter = Counter { n: 1 };\n}\n\nfun pair<T>(a: T, b: T): T[] = [a, b];\n\nfun make(base: string): fun(i64): fun(): string {\n    let outer = fun(k: i64): fun(): string = fun(): string = base + to_string(k);\n    outer\n}\n\nfun main(console: Console) {\n    let f = make(\"b\" + \"\");\n    let g = f(4);\n    let h = g;\n    console.println(h() + h());\n    let s = Counter.start;\n    console.println(s().n);\n    let p: fun(string, string): string[] = pair;\n    console.println(p(\"x\" + \"\", \"y\").debug());\n    let nothing = fun(): i64 = 42;\n    console.println(nothing());\n}\n";

const BUILTINS: &str = "struct P { x: i64, tags: string[] }\n\nfun main(console: Console) {\n    for s of [\"9223372036854775807\", \"-9223372036854775808\", \"9223372036854775808\", \"+1\", \" 1\", \"\", \"-\", \"0x1\", \"007\"] {\n        console.println(parse_i64(s).debug());\n    }\n    let overlong: u8[] = [65, 192, 128];\n    let surrogate: u8[] = [65, 66, 237, 160, 128];\n    let truncated: u8[] = [65, 226, 130];\n    let four: u8[] = [240, 159, 152, 128];\n    console.println(string_from_utf8(overlong).debug());\n    console.println(string_from_utf8(surrogate).debug());\n    console.println(string_from_utf8(truncated).debug());\n    console.println(string_from_utf8(four).debug());\n    let mut xs = [\"a\" + \"\", \"b\" + \"\", \"c\" + \"\"];\n    swap(xs[0], xs[2]);\n    console.println(xs.debug());\n    let mut p = P { x: 1, tags: [\"t\" + \"\"] };\n    let mut other = [\"u\" + \"\", \"v\" + \"\"];\n    swap(p.tags, other);\n    console.println(\"{p.tags.len} {other.len}\");\n}\n";

const BOUNDS: &str = "interface Maker { fun make(): Self; fun name(self): string; }\n\nstruct Widget { id: i64 }\n\nimpl Maker for Widget {\n    fun make(): Widget = Widget { id: 7 };\n    fun name(self): string = \"widget {self.id}\";\n}\n\nimpl Maker for bool {\n    fun make(): bool = true;\n    fun name(self): string = if self { \"yes\" } else { \"no\" };\n}\n\nfun build<T: Maker>(): string = T.make().name();\n\nfun main(console: Console) {\n    console.println(build<Widget>());\n    console.println(build<bool>());\n}\n";

#[test]
fn closures_function_values_and_builtins_run_as_compiled_code() {
    let printed = "8\n7\nn=15\n9\n7\n2.5true\nSome(-42)\nNone\nErr(\"invalid UTF-8 at byte 2\")\nOk(\"hi\")\n1 2\n0\nstill n=\n";
    assert_eq!(ran(OBJECTIVE), (printed.into(), 101));
}

#[test]
fn closures_keep_their_copies_and_live_in_fields_and_results() {
    assert_eq!(ran(COPIES), ("2 3\ninc 5\n6\nk7\n".into(), 0));
    let names: Vec<String> = bodies(COPIES).into_iter().map(|b| b.name).collect();
    for name in ["main.0", "adder.0", "keep<string>.0", "keep<i64>.0"] {
        assert!(names.iter().any(|n| n == name), "{name} in {names:?}");
    }
}

#[test]
fn builtin_functions_keep_to_the_rules_at_their_edges() {
    let printed = "Some(9223372036854775807)\nSome(-9223372036854775808)\nNone\nNone\nNone\nNone\nNone\nNone\nSome(7)\n\
                   Err(\"invalid UTF-8 at byte 1\")\nErr(\"invalid UTF-8 at byte 2\")\nErr(\"invalid UTF-8 at byte 1\")\n\
                   Ok(\"\u{1f600}\")\n[\"c\", \"b\", \"a\"]\n2 1\n";
    assert_eq!(ran(BUILTINS), (printed.into(), 0));
}

#[test]
fn an_associated_function_runs_through_a_bound_at_each_type() {
    assert_eq!(ran(BOUNDS), ("widget 7\nyes\n".into(), 0));
}

#[test]
fn closures_values_and_swaps_print_as_written() {
    let text = crate::mir::print(&bodies(OBJECTIVE));
    for line in [
        "_5 = env main.0 { tag: _3, rate: _4 }",
        "closure main.0(move _5)",
        "fun main.0(_1: env main.0, _2: i64): string",
        "retain _1.tag; _3 = _1.tag; _4 = mul _2, _1.rate",
        "_61 = env main.3 {}",
        "const $ref.double",
        "fun $ref.double(_1: env, _2: i64): i64",
        "call _7(const 5)",
        "swap _48, _50",
    ] {
        assert!(text.contains(line), "{line} in {text}");
    }
}

#[test]
fn a_closure_letting_go_of_a_capture_is_rejected() {
    let mut all = bodies(OBJECTIVE);
    let closure = all
        .iter_mut()
        .find(|b| b.name == "main.0")
        .expect("lowered");
    closure.blocks[0]
        .statements
        .insert(0, Statement::Release(Place::local(Local(1))));
    match crate::mir::verify(closure) {
        Err(Invalid::Ownership { problem, .. }) => {
            assert_eq!(problem, "a borrowed parameter let go of")
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn copying_a_whole_array_on_each_step_counts_toward_the_limit() {
    // Through a function value, which never hands its argument over,
    // each call copies the caller's array before pushing: quadratic work
    // in few steps, which ends as too long rather than running for hours.
    let src = "struct Bag { items: i64[] }\n\
               fun insert(b: Bag, k: i64): Bag { let mut out = b; out.items.push(k); out }\n\
               fun main(console: Console) { let mut bag = Bag { items: [] }; let f = insert; \
               for k in 0..100000 { bag = f(bag, k); } console.println(bag.items.len); }";
    let started = std::time::Instant::now();
    let mut out = Vec::new();
    let stop = crate::mir::run(&bodies(src), &mut out, Default::default());
    assert!(matches!(stop, Err(crate::mir::Stop::TooLong)), "{stop:?}");
    assert!(
        started.elapsed().as_secs() < 60,
        "took {:?}",
        started.elapsed()
    );
}

#[test]
fn environments_are_copied_nested_and_freed_with_their_last_value() {
    // Nothing is left live: `ran` fails a run that ends holding objects.
    assert_eq!(ran(NESTED), ("b4b4\n1\n[\"x\", \"y\"]\n42\n".into(), 0));
    let text = crate::mir::print(&bodies(NESTED));
    for line in [
        "retain _1.base; _3 = env make.0.0 { base: _1.base, k: _2 }",
        "fun $ref.Counter.start(_1: env): Counter",
        "fun $ref.pair<string>(_1: env, _2: string, _3: string): string[]",
    ] {
        assert!(text.contains(line), "{line} in {text}");
    }
}

#[test]
fn an_environment_of_an_unassigned_local_is_rejected() {
    let mut all = bodies(OBJECTIVE);
    let main = all.iter_mut().find(|b| b.name == "main").expect("lowered");
    // `_4` (`rate`) read before anything is put in it.
    let first = &mut main.blocks[0].statements;
    let at = first
        .iter()
        .position(|s| matches!(s, Statement::Assign(p, _) if *p == Place::local(Local(4))))
        .expect("`rate` is assigned in the first block");
    first.remove(at);
    assert!(crate::mir::verify(main).is_err());
}
