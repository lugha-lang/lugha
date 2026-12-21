use crate::mir::test_util::{bodies, ran};

const OBJECTIVE: &str = "struct Pair<A, B> { first: A, second: B }\n\nenum Tree<T> { Leaf, Node(Tree<T>, T, Tree<T>) }\n\nfun flip<A, B>(p: Pair<A, B>): Pair<B, A> = Pair { first: p.second, second: p.first };\n\nfun size<T>(t: Tree<T>): i64 = match t {\n    .Leaf => 0,\n    .Node(left, _, right) => size(left) + 1 + size(right),\n};\n\nfun main(console: Console) {\n    let p = flip(Pair { first: 1, second: \"one\" + \"\" });\n    console.println(p.first);\n    console.println(flip(p).second);\n    let words: Tree<string> = Tree.Node(Tree.Leaf, \"x\" + \"\", Tree.Node(Tree.Leaf, \"y\", Tree.Leaf));\n    console.println(size(words));\n    let floats: Tree<f64> = Tree.Node(Tree.Leaf, 2.5, Tree.Leaf);\n    console.println(size(floats));\n    console.println(words.debug());\n}\n";

#[test]
fn each_instance_is_its_own_body_and_runs_as_compiled_code() {
    // The prelude's bodies the console and printing reach aside.
    let names: Vec<String> = (bodies(OBJECTIVE).into_iter())
        .map(|b| b.name)
        .filter(|n| !n.starts_with("$prelude."))
        .collect();
    assert_eq!(
        names,
        [
            "main",
            "size<string>",
            "size<f64>",
            // `flip` keeps its parameter: direct calls reach its owning
            // instance.
            "flip<i64, string>.$own",
            "flip<string, i64>.$own"
        ]
    );
    let printed = "one\none\n2\n1\nNode(Leaf, \"x\", Node(Leaf, \"y\", Leaf))\n";
    assert_eq!(ran(OBJECTIVE), (printed.into(), 0));
}

#[test]
fn an_instance_at_a_string_counts_where_one_at_an_integer_does_not() {
    let src = "fun keep<T>(x: T): T { let y = x; y }\n\
               fun main(console: Console) { console.println(keep(1)); console.println(keep(\"a\" + \"b\")); }";
    let text = crate::mir::print(&bodies(src));
    let body = |name: &str| {
        let start = text.find(&format!("fun {name}(")).expect("lowered");
        let rest = &text[start + 1..];
        rest[..rest.find("\nfun ").unwrap_or(rest.len())].to_string()
    };
    assert!(!body("keep<i64>").contains("retain"), "{text}");
    // At a string, `keep` takes `x` over and moves it into `y`; the caller
    // hands it a fresh value.
    assert!(body("keep<string>.$own").contains("= move _1"), "{text}");
    assert!(text.contains("call own keep<string>.$own(move _"), "{text}");
    assert_eq!(ran(src), ("1\nab\n".into(), 0));
}

#[test]
fn instances_call_instances_at_their_own_parameters() {
    let src = "struct Two<T> { a: T, b: T }\n\
               fun both<T>(x: T): Two<T> = Two { a: x, b: x };\n\
               fun twice<T>(x: T): Two<Two<T>> = both(both(x));\n\
               fun pick<T>(xs: T[], i: i64): T = xs[i];\n\
               fun depth<T>(n: i64, x: T): T = if n == 0 { x } else { depth(n - 1, x) };\n\
               fun main(console: Console) { \
               console.println(twice(\"s\" + \"\").debug()); \
               console.println(pick<i64>([4, 5], 1)); \
               console.println(depth(3, \"deep\" + \"\")); }";
    let printed = "Two { a: Two { a: \"s\", b: \"s\" }, b: Two { a: \"s\", b: \"s\" } }\n5\ndeep\n";
    assert_eq!(ran(src), (printed.into(), 0));
}

#[test]
fn a_call_through_a_bound_reaches_the_prelude_block_for_its_type() {
    let src = "fun show<T: Display>(x: T): string = x.show();\n\
               fun main(console: Console) { console.println(show(true)); }";
    // The call reaches the prelude's `impl Display for bool`.
    assert_eq!(crate::mir::test_util::ran(src), ("true\n".into(), 0));
    let names: Vec<String> = bodies(src).into_iter().map(|b| b.name).collect();
    assert!(
        names
            .iter()
            .any(|n| n.starts_with("$prelude.Display@bool.show")),
        "{names:?}"
    );
}

#[test]
fn a_panic_reports_where_it_was_written_unless_its_caller_does() {
    let src = "fun main(console: Console) {\n    let n: Option<i64> = None;\n    if true {\n        panic(\"boom\");\n    }\n    console.println(n.unwrap());\n}\n";
    let text = crate::mir::print(&bodies(src));
    assert!(
        text.contains("panic const \"boom at test.la:4:9\""),
        "{text}"
    );
    // `unwrap` reports its caller's place: its name's.
    assert!(
        text.contains("call $prelude.$option.unwrap<i64>(_3, const \" at test.la:6:23\")"),
        "{text}"
    );
}

const LOCATED: &str = "@caller_location\nfun positive(n: i64): i64 {\n    if n <= 0 {\n        panic(\"{n} isn't positive\");\n    }\n    n\n}\n\n@caller_location\nfun checked(n: i64): i64 = positive(n);\n\nfun main(console: Console) {\n    console.println(positive(3));\n    console.println(checked(-1));\n}\n";

#[test]
fn a_marked_function_takes_its_callers_place_and_passes_it_on() {
    let text = crate::mir::print(&bodies(LOCATED));
    for want in [
        // The hidden place comes last, and the panic adds it.
        "fun positive(_1: i64, _2: string): i64",
        "concat _5, _2",
        // A marked caller passes on the place it was given.
        "fun checked(_1: i64, _2: string): i64",
        "call positive(_1, _2)",
        // An unmarked one passes its call's.
        "call positive(const 3, const \" at test.la:13:21\")",
        "call checked(const -1, const \" at test.la:14:21\")",
    ] {
        assert!(text.contains(want), "{want} in {text}");
    }
}

#[test]
fn the_interpreter_reports_the_first_unmarked_caller() {
    let program = bodies(LOCATED);
    let mut out = Vec::new();
    let stop = crate::mir::run(&program, &mut out, Default::default());
    assert_eq!(out, b"3\n");
    let want = "-1 isn't positive at test.la:14:21";
    assert!(
        matches!(&stop, Err(crate::mir::Stop::Panic(m)) if m == want),
        "{stop:?}"
    );
}
