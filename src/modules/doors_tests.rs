//! A package's doors: another package imports its `lib.la` and the
//! modules `lib.la` re-exports whole, and nothing else (E0342).

use super::tests::{codes, run};

const GEO: &[u8] = b"[packages]\ngeo = \"libs/geo\"\n";
const SHAPES: (&str, &[u8]) = ("libs/geo/shapes.la", b"public fun area(): i64 = 1;\n");
const HIDDEN: (&str, &[u8]) = ("libs/geo/hidden.la", b"public fun two(): i64 = 2;\n");

/// The codes `main` (importing `import`) gives, with `lib` as geo's
/// `lib.la` (none when `None`).
fn importing(import: &str, lib: Option<&str>) -> (Vec<(&'static str, String)>, String) {
    let main = format!("{import}\nfun main() {{}}\n");
    let mut files = vec![
        ("main.la", main.as_bytes()),
        ("lugha.toml", GEO),
        SHAPES,
        HIDDEN,
        ("libs/geo/core/render.la", b"public fun draw() {}\n"),
    ];
    if let Some(lib) = lib {
        files.push(("libs/geo/lib.la", lib.as_bytes()));
    }
    let loaded = run(&files).unwrap();
    let help = loaded
        .diagnostics
        .iter()
        .find_map(|d| d.help.clone())
        .unwrap_or_default();
    (codes(&loaded), help)
}

#[test]
fn a_module_lib_la_re_exports_whole_is_a_door() {
    let (codes, _) = importing("import geo.shapes;", Some("public import shapes;\n"));
    assert_eq!(codes, []);
}

#[test]
fn a_door_re_exported_under_another_name_keeps_its_path() {
    let (codes, _) = importing("import geo.shapes;", Some("public import shapes as s;\n"));
    assert_eq!(codes, []);
}

#[test]
fn a_nested_door_is_imported_by_its_path() {
    let lib = "public import core.render;\n";
    assert_eq!(importing("import geo.core.render;", Some(lib)).0, []);
}

#[test]
fn the_entry_and_its_items_need_no_door() {
    let lib = "public import hidden { two };\n";
    assert_eq!(importing("import geo { two };", Some(lib)).0, []);
}

#[test]
fn a_module_lib_la_does_not_re_export_is_e0342() {
    let lib = "public import shapes;\npublic import hidden { two };\n";
    let (codes, help) = importing("import geo.hidden;", Some(lib));
    assert_eq!(codes, [("E0342", "geo.hidden".to_string())]);
    assert!(help.contains("geo, geo.shapes"), "{help}");
    assert!(help.contains("`public import hidden;`"), "{help}");
}

#[test]
fn named_items_from_an_internal_module_are_e0342_too() {
    let lib = "public import shapes;\n";
    let (codes, _) = importing("import geo.hidden { two };", Some(lib));
    assert_eq!(codes, [("E0342", "geo.hidden".to_string())]);
}

#[test]
fn a_package_without_lib_la_has_no_doors() {
    let (codes, help) = importing("import geo.shapes;", None);
    assert_eq!(codes, [("E0342", "geo.shapes".to_string())]);
    assert!(
        help.contains("no `lib.la`") && help.contains("`public import shapes;`"),
        "{help}"
    );
}

#[test]
fn only_lib_la_opens_doors() {
    // `shapes` re-exports `hidden`, but only `lib.la`'s own re-exports count.
    let loaded = run(&[
        ("main.la", b"import geo.hidden;\nfun main() {}\n"),
        ("lugha.toml", GEO),
        ("libs/geo/lib.la", b"public import shapes;\n"),
        ("libs/geo/shapes.la", b"public import hidden;\n"),
        HIDDEN,
    ])
    .unwrap();
    assert_eq!(codes(&loaded), [("E0342", "geo.hidden".to_string())]);
}

#[test]
fn a_package_imports_its_own_modules_freely() {
    let loaded = run(&[
        ("main.la", b"import geo;\nfun main() {}\n"),
        ("lugha.toml", GEO),
        (
            "libs/geo/lib.la",
            b"import hidden;\npublic fun one(): i64 = 1;\n",
        ),
        HIDDEN,
    ])
    .unwrap();
    assert_eq!(codes(&loaded), []);
}

#[test]
fn a_program_under_the_packages_manifest_sees_every_module() {
    // `main.la` sits outside `src`, under geo's own manifest, as a
    // `test/` or `cmd/` program does.
    let loaded = run(&[
        ("main.la", b"import geo.hidden;\nfun main() {}\n"),
        (
            "lugha.toml",
            b"[package]\nname = \"geo\"\nsource = \"src\"\n",
        ),
        ("src/lib.la", b"public fun one(): i64 = 1;\n"),
        ("src/hidden.la", b"public fun two(): i64 = 2;\n"),
    ])
    .unwrap();
    assert_eq!(codes(&loaded), []);
}

#[test]
fn std_has_no_doors_to_check() {
    let loaded = run(&[("main.la", b"import std.math;\nfun main() {}\n")]).unwrap();
    assert_eq!(codes(&loaded), []);
}
