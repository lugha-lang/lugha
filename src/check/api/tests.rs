//! What `lughac api` records for small packages.

use super::Api;
use crate::check::modules::test_util::loaded;
use crate::check::{Unit, check_api};

/// The API of package `geo` among `files` (`main.la` first, importing it),
/// checked with the prelude.
fn api(files: &[(&str, &str)]) -> Api {
    let mut loaded = loaded(files);
    let mut errors = Vec::new();
    crate::modules::with_prelude(&mut loaded.modules, &mut errors);
    assert!(errors.is_empty(), "{errors:?}");
    let units: Vec<Unit> = loaded
        .modules
        .iter()
        .map(|m| Unit {
            path: &m.path,
            program: m.program.as_ref().expect("parsed"),
            imports: &m.imports,
            ffi_denied: m.ffi_denied.as_deref(),
            package: m.package.as_deref(),
            origin: None,
        })
        .collect();
    check_api(&units, "geo")
        .unwrap_or_else(|d| panic!("{d:?}"))
        .0
}

/// The lines of module `geo`, written as `geo.la`.
fn lines(src: &str) -> Vec<String> {
    let api = api(&[("main.la", "import geo;\n"), ("geo.la", src)]);
    let module = api.modules.iter().find(|m| m.path == "geo");
    let module = module.unwrap_or_else(|| panic!("no module geo in {api:?}"));
    module.items.iter().map(|i| i.line.clone()).collect()
}

#[test]
fn functions_print_their_types_and_bounds_without_parameter_names() {
    assert_eq!(
        lines(
            "public fun area(w: i64, h: i64): i64 = w * h;\n\
             public fun biggest<T: Ord>(xs: T[]): T = xs[0];\n\
             public fun hello() {}\n"
        ),
        [
            "fun area(i64, i64): i64",
            "fun biggest<T: Ord>(T[]): T",
            "fun hello()",
        ]
    );
}

#[test]
fn private_and_package_items_are_left_out() {
    assert_eq!(
        lines(
            "public fun shown(): i64 = 1;\n\
             fun package_wide(): i64 = 2;\n\
             private fun hidden(): i64 = 3;\n\
             struct Inner { x: i64 }\n"
        ),
        ["fun shown(): i64"]
    );
}

#[test]
fn a_struct_lists_its_public_fields_and_dots_for_the_rest() {
    assert_eq!(
        lines(
            "public struct Point { public x: f64, public y: f64 }\n\
             public struct Account { public id: i64, balance: i64 }\n\
             public struct Opaque { secret: i64 }\n\
             public struct Box<T> { public item: T }\n"
        ),
        [
            "struct Account { id: i64, .. }",
            "struct Box<T> { item: T }",
            "struct Opaque { .. }",
            "struct Point { x: f64, y: f64 }",
        ]
    );
}

#[test]
fn an_enum_lists_its_variants_and_their_payloads() {
    assert_eq!(
        lines("public enum Shape { Circle(f64), Rect(f64, f64), Empty }\n"),
        ["enum Shape { Circle(f64), Rect(f64, f64), Empty }"]
    );
}

#[test]
fn an_interface_lists_its_items_and_marks_defaults() {
    assert_eq!(
        lines(
            "public interface Named { fun name(self): string; }\n\
             public interface Shape: Named {\n\
                 fun area(self): f64;\n\
                 fun grow(mut self, by: f64);\n\
                 fun twice(self): f64 { self.area() * 2.0 }\n\
             }\n"
        ),
        [
            "interface Named { fun name(self): string }",
            "interface Shape: geo.Named { fun area(self): f64; fun grow(mut self, f64); default fun twice(self): f64 }",
        ]
    );
}

#[test]
fn constants_are_recorded_by_type_only() {
    assert_eq!(
        lines("public const LIMIT: i64 = 10;\nconst HIDDEN: i64 = 2;\n"),
        ["const LIMIT: i64"]
    );
}

#[test]
fn methods_associated_functions_and_impls() {
    assert_eq!(
        lines(
            "public struct Counter { n: i64 }\n\
             impl Counter {\n\
                 public fun new(): Counter = Counter { n: 0 };\n\
                 public fun get(self): i64 = self.n;\n\
                 public fun bump(mut self, by: i64) { self.n += by; }\n\
                 fun secret(self): i64 = 1;\n\
             }\n\
             public interface Show { fun show(self): string; }\n\
             interface Hidden { fun h(self): i64; }\n\
             impl Show for Counter { fun show(self): string = \"c\"; }\n\
             impl Hidden for Counter { fun h(self): i64 = 1; }\n"
        ),
        [
            "fun Counter.new(): geo.Counter",
            "impl geo.Show for geo.Counter",
            "interface Show { fun show(self): string }",
            "method Counter.bump(mut self, i64)",
            "method Counter.get(self): i64",
            "struct Counter { .. }",
        ]
    );
}

#[test]
fn derived_interfaces_are_impls() {
    assert_eq!(
        lines("public struct P { public x: i64 } with Eq\n"),
        ["impl Eq for geo.P", "struct P { x: i64 }"]
    );
}

#[test]
fn types_from_other_modules_print_with_their_path() {
    let api = api(&[
        ("main.la", "import geo;\n"),
        (
            "geo.la",
            "import geo.shapes;\npublic fun unit(): shapes.Square = shapes.Square { side: 1.0 };\n",
        ),
        (
            "geo/shapes.la",
            "public struct Square { public side: f64 }\n",
        ),
    ]);
    let paths: Vec<&str> = api.modules.iter().map(|m| m.path.as_str()).collect();
    assert_eq!(paths, ["geo", "geo.shapes"]);
    assert_eq!(
        api.modules[0].items[0].line,
        "fun unit(): geo.shapes.Square"
    );
}

#[test]
fn re_exports_are_recorded() {
    let api = api(&[
        ("main.la", "import geo;\n"),
        (
            "geo.la",
            "public import geo.shapes { Square };\npublic import geo.lines as l;\n",
        ),
        (
            "geo/shapes.la",
            "public struct Square { public side: f64 }\n",
        ),
        ("geo/lines.la", "public fun len(): f64 = 1.0;\n"),
    ]);
    let lines: Vec<&str> = api.modules[0]
        .items
        .iter()
        .map(|i| i.line.as_str())
        .collect();
    assert_eq!(
        lines,
        [
            "re-export Square from geo.shapes",
            "re-export module geo.lines as l",
        ]
    );
}

#[test]
fn other_packages_and_the_root_are_left_out() {
    let api = api(&[
        ("main.la", "import geo;\npublic fun root(): i64 = 1;\n"),
        ("geo.la", "public fun area(): i64 = 1;\n"),
    ]);
    let paths: Vec<&str> = api.modules.iter().map(|m| m.path.as_str()).collect();
    assert_eq!(paths, ["geo"]);
}
