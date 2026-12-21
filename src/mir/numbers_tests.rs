use crate::mir::test_util::{bodies, ran};

const OBJECTIVE: &str = "interface Label { fun label(self): string; }\n\nimpl Label for f64 { fun label(self): string = \"{self} m\"; }\nimpl Label for bool { fun label(self): string = if self { \"yes\" } else { \"no\" }; }\n\nfun main(console: Console) {\n    console.println(300.truncate<u8>());\n    console.println((-1).truncate<u8>());\n    console.println(300.saturate<u8>());\n    console.println(2.5.round<i64>());\n    console.println((-2.5).floor<i64>());\n    console.println(7.try_into<u8>().debug());\n    let b: u8 = 255;\n    console.println(b.wrapping_add(3));\n    console.println(b.checked_add(10).debug());\n    console.println(12.count_ones());\n    console.println(1.5.to_bits());\n    console.println(2.5.label());\n    console.println(true.label());\n    let found: Option<string> = Some(\"x\" + \"y\");\n    console.println(found.unwrap());\n    let parsed: Result<i64, string> = Err(\"bad\" + \"\");\n    console.println(parsed.is_ok());\n    console.println(parsed.unwrap_or(4));\n    console.println(1.0e20.round<i64>());\n}\n";

#[test]
fn number_methods_impls_for_built_in_types_and_the_preludes_methods_run() {
    let printed =
        "44\n255\n255\n3\n-3\nSome(7)\n2\nNone\n2\n4609434218613702656\n2.5 m\nyes\nxy\nfalse\n4\n";
    assert_eq!(ran(OBJECTIVE), (printed.into(), 101));
    let text = crate::mir::print(&bodies(OBJECTIVE));
    for line in [
        "truncate<u8> const 300",
        "wrapping_add _",
        "fun Label@f64.label(",
        "fun $prelude.$option.unwrap<string>(",
    ] {
        assert!(text.contains(line), "{line} in {text}");
    }
}

/// What `main`'s lines print, each `console.println(<line>)`.
fn printed(lines: &[&str]) -> String {
    let body: String = lines
        .iter()
        .map(|l| format!("console.println({l}); "))
        .collect();
    let (out, code) = ran(&format!("fun main(console: Console) {{ {body}}}"));
    assert_eq!(code, 0, "{out}");
    out
}

#[test]
fn conversions_keep_to_the_rules_at_their_edges() {
    let out = printed(&[
        "(-1).truncate<i8>()",
        "(-129).truncate<i8>()",
        "(-5).saturate<u8>()",
        "(0.0 / 0.0).saturate<i32>()",
        "(1.0 / 0.0).saturate<i8>()",
        "(-2.7).saturate<i64>()",
        "1.0e300.saturate<f32>()",
        "(-2.5).round<i64>()",
        "2.5.ceil<i64>()",
        "2.5.try_into<i64>().debug()",
        "300.try_into<u8>().debug()",
        "9007199254740993.try_into<f64>().debug()",
        "7.round<f64>()",
        "(0.0 / 0.0).try_into<f32>().debug()",
    ]);
    let want = "-1\n127\n0\n0\n127\n-2\n3.4028235e38\n-3\n3\nNone\nNone\nNone\n7.0\nSome(NaN)\n";
    assert_eq!(out, want);
}

#[test]
fn integer_methods_keep_to_the_rules_at_their_edges() {
    let out = printed(&[
        "(-9223372036854775807 - 1).checked_div(-1).debug()",
        "7.checked_div(0).debug()",
        "9223372036854775807.saturating_add(1)",
        "(-9223372036854775807).saturating_sub(5)",
        "1.rotate_left(-1)",
        "0.leading_zeros()",
        "0.trailing_zeros()",
        "f64.from_bits(1.5.to_bits())",
        "(-0.0).to_bits()",
    ]);
    let want = "None\nNone\n9223372036854775807\n-9223372036854775808\n-9223372036854775808\n64\n64\n1.5\n9223372036854775808\n";
    assert_eq!(out, want);
}

#[test]
fn rounding_past_the_target_panics_where_compiled_code_does() {
    let src = "fun main(console: Console) { console.println(\"a\"); let n = (0.0 / 0.0).round<i64>(); console.println(n); }";
    assert_eq!(ran(src), ("a\n".into(), 101));
}

#[test]
fn a_prelude_block_runs_at_each_type_and_unwrap_on_none_panics() {
    let src = "struct P { x: i64 }\n\
               interface Show { fun show(self): string; }\n\
               impl Show for P[] { fun show(self): string = \"{self.len} points\"; }\n\
               fun all<T: Show>(x: T): string = x.show();\n\
               fun main(console: Console) { \
               let a: Option<i64> = Some(3); let b: Option<string> = Some(\"s\" + \"\"); \
               console.println(a.unwrap_or(0) + 1); console.println(b.unwrap()); \
               console.println(all([P { x: 1 }, P { x: 2 }])); console.println(Show.show([P { x: 1 }])); \
               let none: Option<i64> = None; console.println(none.unwrap()); }";
    assert_eq!(ran(src), ("4\ns\n2 points\n1 points\n".into(), 101));
    let names: Vec<String> = bodies(src).into_iter().map(|b| b.name).collect();
    for name in [
        "$prelude.$option.unwrap_or<i64>",
        "$prelude.$option.unwrap<string>",
    ] {
        assert!(names.iter().any(|n| n == name), "{name} in {names:?}");
    }
}

#[test]
fn a_generic_block_for_a_built_in_type_runs_at_each_instance() {
    let src = "interface Show { fun show(self): string; }\n\
               impl<T> Show for T[] { fun show(self): string = \"{self.len} items\"; }\n\
               fun main(console: Console) { console.println([1, 2].show()); \
               console.println([\"a\" + \"\"].show()); }";
    assert_eq!(ran(src), ("2 items\n1 items\n".into(), 0));
    let names: Vec<String> = (bodies(src).into_iter())
        .map(|b| b.name)
        .filter(|n| !n.starts_with("$prelude."))
        .collect();
    assert_eq!(names.len(), 3, "{names:?}");
}

#[test]
fn a_nan_from_two_constants_is_positive_as_llvm_folds_it() {
    // Divided at run time, the NaN's sign is the CPU's: only the folded
    // one is pinned.
    let src = "fun main(console: Console) { console.println((0.0 / 0.0).to_bits()); }";
    assert_eq!(ran(src), ("9221120237041090560\n".into(), 0));
}
