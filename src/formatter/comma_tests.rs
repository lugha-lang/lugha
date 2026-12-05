//! A trailing comma keeps a list broken; without one a list joins when it
//! fits.

use super::format;

fn check(src: &str, want: &str) {
    let out = format(src).unwrap_or_else(|e| panic!("{src:?}: {e}"));
    assert_eq!(out, want);
    let again = format(want).unwrap_or_else(|e| panic!("{want:?}: {e}"));
    assert_eq!(again, want, "not idempotent");
}

/// `fun t() { <body> }`, its body one statement per line.
fn body(lines: &[&str]) -> String {
    let mut s = String::from("fun t() {\n");
    for l in lines {
        s.push_str("    ");
        s.push_str(l);
        s.push('\n');
    }
    s.push_str("}\n");
    s
}

#[test]
fn every_kind_of_list_stays_broken_with_the_comma() {
    let kept = [
        "let a = f(\n        1,\n        2,\n    );",
        "let a = format(\n        \"{}\",\n        x,\n    );",
        "let a = [\n        1,\n        2,\n    ];",
        "let a = (\n        1,\n        2,\n    );",
        "let a = m[\n        1,\n        2,\n    ];",
        "let a = P {\n        x: 1,\n        y,\n    };",
        "let a = P {\n        x: 1,\n        ..b,\n    };",
        "let a = Map {\n        \"k\": 1,\n    };",
        "let a = fun(\n        x: i64,\n        y: i64,\n    ) = x + y;",
    ];
    for k in kept {
        let src = body(&[k]);
        check(&src, &src);
    }
}

#[test]
fn without_the_comma_a_list_joins() {
    check(
        &body(&[
            "let a = f(\n        1,\n        2\n    );",
            "let b = [\n    1,\n    2\n];",
        ]),
        &body(&["let a = f(1, 2);", "let b = [1, 2];"]),
    );
}

#[test]
fn parameters_and_imports_stay_broken_with_the_comma() {
    let src =
        "import m {\n    a,\n    b,\n};\n\nfun f(\n    x: i64,\n    y: i64,\n): i64 = x + y;\n";
    check(src, src);
    check(
        "import m {\n    a,\n    b\n};\n\nfun f(\n    x: i64,\n    y: i64\n): i64 = x + y;\n",
        "import m { a, b };\n\nfun f(x: i64, y: i64): i64 = x + y;\n",
    );
}

#[test]
fn a_comma_on_one_line_breaks_the_list() {
    check(
        &body(&["f(a, b,);"]),
        &body(&["f(\n        a,\n        b,\n    );"]),
    );
}

#[test]
fn a_kept_last_argument_doesnt_hug_but_a_plain_one_still_does() {
    check(
        &body(&["column(\n        [1, 2],\n    );"]),
        &body(&["column(\n        [1, 2],\n    );"]),
    );
    check(
        &body(&["column(\n        [1, 2]\n    );"]),
        &body(&["column([1, 2]);"]),
    );
}

#[test]
fn a_closure_last_argument_hugs_only_without_the_comma() {
    let hugged = body(&["each(xs, fun(x) {", "    use(x);", "});"]);
    check(&hugged, &hugged);
    let kept = body(&[
        "each(",
        "    xs,",
        "    fun(x) {",
        "        use(x);",
        "    },",
        ");",
    ]);
    check(&kept, &kept);
}
