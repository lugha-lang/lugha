//! `lughac api`: a package's public API printed, written to `lugha.api`
//! and checked against it, with the verdict, and its exit codes.

#[path = "common/cli.rs"]
mod cli;

use cli::{TempDir, lughac, text};

const MANIFEST: &str = "[package]\nname = \"geo\"\nversion = \"1.2.0\"\nsource = \"src\"\n";

const LIB: &str = "public fun area(w: i64, h: i64): i64 = w * h;
public enum Shape { Circle(f64), Square(f64) }
public struct Point { public x: f64, public y: f64 }
fun helper(): i64 = 1;
";

const API: &str = "lugha-api 1
package geo 1.2.0

module geo
  enum Shape { Circle(f64), Square(f64) }
  fun area(i64, i64): i64
  struct Point { x: f64, y: f64 }
";

/// A package folder with `manifest` and each of `sources` under `src/`.
fn package(manifest: &str, sources: &[(&str, &str)]) -> TempDir {
    let dir = TempDir::with(&[("lugha.toml", manifest.as_bytes())]);
    std::fs::create_dir_all(dir.0.join("src")).expect("temp dir is writable");
    for (name, text) in sources {
        std::fs::write(dir.0.join("src").join(name), text).expect("temp dir is writable");
    }
    dir
}

/// Rewrites `src/lib.la` of `dir`.
fn edit(dir: &TempDir, text: &str) {
    std::fs::write(dir.0.join("src/lib.la"), text).expect("temp dir is writable");
}

/// `lughac api --check`'s exit code and output, after `--write` and then
/// `lib.la` changed to `changed`, in a package of `manifest`.
fn check_after(manifest: &str, changed: &str) -> (Option<i32>, String) {
    let dir = package(manifest, &[("lib.la", LIB)]);
    let wrote = lughac(&dir.0, &["api", "--write"]);
    assert_eq!(wrote.status.code(), Some(0), "{}", text(&wrote.stderr));
    edit(&dir, changed);
    let out = lughac(&dir.0, &["api", "--check"]);
    (out.status.code(), text(&out.stdout))
}

#[test]
fn the_public_api_is_printed() {
    let dir = package(MANIFEST, &[("lib.la", LIB)]);
    let out = lughac(&dir.0, &["api"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout), API);
    // The manifest's path names the same package.
    let parent = dir.0.parent().expect("a parent");
    let named = format!(
        "{}/lugha.toml",
        dir.0.file_name().unwrap().to_string_lossy()
    );
    let out = lughac(parent, &["api", &named]);
    assert_eq!(text(&out.stdout), API);
}

#[test]
fn write_records_it_and_check_is_then_silent() {
    let dir = package(MANIFEST, &[("lib.la", LIB)]);
    let out = lughac(&dir.0, &["api", "--write"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert_eq!(
        text(&out.stdout),
        "wrote lugha.api: the public API of geo 1.2.0\n"
    );
    let written = std::fs::read_to_string(dir.0.join("lugha.api")).expect("written");
    assert_eq!(written, API);
    assert!(!dir.0.join("lugha.api.new").exists());
    let out = lughac(&dir.0, &["api", "--check"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout), "");
    // A private change changes nothing.
    edit(&dir, &LIB.replace("= 1;", "= 2;"));
    assert_eq!(lughac(&dir.0, &["api", "--check"]).status.code(), Some(0));
}

#[test]
fn a_new_variant_is_breaking_and_needs_the_next_major() {
    let changed = LIB.replace("Square(f64) }", "Square(f64), Triangle(f64) }");
    let (code, out) = check_after(MANIFEST, &changed);
    assert_eq!(code, Some(1));
    assert_eq!(
        out,
        "lugha.api is out of date: the public API changed
  breaking  geo.Shape gained variant Triangle(f64): an exhaustive `match` on it no longer compiles
verdict: breaking; geo 1.2.0 needs version 2.0.0
run `lughac api --write` to accept the change
"
    );
}

#[test]
fn each_breaking_change_is_named() {
    let cases = [
        (
            LIB.replace("public fun area", "fun area"),
            "breaking  geo.area was removed: code that uses it no longer compiles",
        ),
        (
            LIB.replace(
                "w: i64, h: i64): i64 = w * h",
                "w: f64, h: f64): f64 = w * h",
            ),
            "breaking  geo.area changed from `fun area(i64, i64): i64` to `fun area(f64, f64): f64`",
        ),
        (
            LIB.replace(", Square(f64)", ""),
            "breaking  geo.Shape lost variant Square(f64)",
        ),
        (
            LIB.replace("public y: f64 }", "public y: f64, public z: f64 }"),
            "breaking  geo.Point gained field z: f64: its literals outside geo no longer compile",
        ),
        (
            LIB.replace("public y: f64", "y: f64"),
            "breaking  geo.Point lost public field y",
        ),
    ];
    for (changed, line) in cases {
        let (code, out) = check_after(MANIFEST, &changed);
        assert_eq!(code, Some(1), "{out}");
        assert!(out.contains(line), "{line}\nnot in\n{out}");
        assert!(
            out.contains("verdict: breaking; geo 1.2.0 needs version 2.0.0\n"),
            "{out}"
        );
    }
}

#[test]
fn additions_are_minor() {
    let cases = [
        (
            format!("{LIB}public fun cube(x: i64): i64 = x * x * x;\n"),
            "minor     geo.cube was added",
        ),
        (
            format!("{LIB}public const LIMIT: i64 = 3;\n"),
            "minor     geo.LIMIT was added",
        ),
        (
            format!("{LIB}impl Point {{ public fun len(self): f64 = self.x; }}\n"),
            "minor     geo.Point.len was added",
        ),
    ];
    for (changed, line) in cases {
        let (code, out) = check_after(MANIFEST, &changed);
        assert_eq!(code, Some(1), "{out}");
        assert!(out.contains(line), "{line}\nnot in\n{out}");
        assert!(
            out.contains("verdict: minor; geo 1.2.0 needs version 1.3.0\n"),
            "{out}"
        );
    }
}

#[test]
fn below_one_each_step_is_one_place_down() {
    let young = MANIFEST.replace("1.2.0", "0.3.1");
    let (_, out) = check_after(&young, &LIB.replace(", Square(f64)", ""));
    assert!(
        out.contains("verdict: breaking; geo 0.3.1 needs version 0.4.0\n"),
        "{out}"
    );
    let (_, out) = check_after(&young, &format!("{LIB}public fun cube(): i64 = 1;\n"));
    assert!(
        out.contains("verdict: minor; geo 0.3.1 needs version 0.3.2\n"),
        "{out}"
    );
}

#[test]
fn a_manifest_already_bumped_is_said_to_reach_it() {
    let dir = package(MANIFEST, &[("lib.la", LIB)]);
    lughac(&dir.0, &["api", "--write"]);
    edit(&dir, &LIB.replace(", Square(f64)", ""));
    let bumped = MANIFEST.replace("1.2.0", "2.0.0");
    std::fs::write(dir.0.join("lugha.toml"), bumped).expect("temp dir is writable");
    let out = lughac(&dir.0, &["api", "--check"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        text(&out.stdout).contains(
            "verdict: breaking; geo 1.2.0 needs version 2.0.0, which lugha.toml's 2.0.0 reaches\n"
        ),
        "{}",
        text(&out.stdout)
    );
}

#[test]
fn no_lugha_api_yet_is_exit_one() {
    let dir = package(MANIFEST, &[("lib.la", LIB)]);
    let out = lughac(&dir.0, &["api", "--check"]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        text(&out.stdout),
        "no lugha.api yet: run `lughac api --write` to record the public API of geo 1.2.0\n"
    );
}

#[test]
fn a_folder_without_a_named_package_is_exit_two() {
    let dir = TempDir::with(&[("lib.la", LIB.as_bytes())]);
    let out = lughac(&dir.0, &["api"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(
        text(&out.stderr).contains("`lughac api` needs a package"),
        "{}",
        text(&out.stderr)
    );
    let unnamed = package("[package]\nsource = \"src\"\n", &[("lib.la", LIB)]);
    assert_eq!(lughac(&unnamed.0, &["api"]).status.code(), Some(2));
}

#[test]
fn a_package_with_an_error_is_exit_one_and_writes_nothing() {
    let dir = package(MANIFEST, &[("lib.la", "public fun f(): i64 = \"no\";\n")]);
    let out = lughac(&dir.0, &["api", "--write"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(text(&out.stderr).contains("E0403"), "{}", text(&out.stderr));
    assert!(!dir.0.join("lugha.api").exists());
}

#[test]
fn a_lugha_api_of_another_format_is_exit_two() {
    let dir = package(MANIFEST, &[("lib.la", LIB)]);
    std::fs::write(dir.0.join("lugha.api"), "lugha-api 2\n").expect("temp dir is writable");
    let out = lughac(&dir.0, &["api", "--check"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(
        text(&out.stderr).contains("was written by a newer lughac, or isn't one"),
        "{}",
        text(&out.stderr)
    );
}

#[cfg(unix)]
#[test]
fn a_lugha_api_that_is_a_link_is_exit_two() {
    let dir = package(MANIFEST, &[("lib.la", LIB)]);
    std::fs::write(dir.0.join("elsewhere"), "kept\n").expect("temp dir is writable");
    std::os::unix::fs::symlink(dir.0.join("elsewhere"), dir.0.join("lugha.api")).expect("a link");
    let out = lughac(&dir.0, &["api", "--write"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(
        text(&out.stderr).contains("is a link"),
        "{}",
        text(&out.stderr)
    );
    let kept = std::fs::read_to_string(dir.0.join("elsewhere")).expect("kept");
    assert_eq!(kept, "kept\n");
}

#[test]
fn the_entry_and_its_doors_are_recorded_in_path_order() {
    let dir = package(
        MANIFEST,
        &[
            (
                "lib.la",
                "public import util;\npublic fun area(): i64 = 1;\n",
            ),
            ("util.la", "public fun twice(x: i64): i64 = x * 2;\n"),
            ("hidden.la", "public fun inside(): i64 = 0;\n"),
            ("main.la", "fun main() {}\n"),
        ],
    );
    let out = lughac(&dir.0, &["api"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    // `hidden` is internal: no other package can import it.
    assert_eq!(
        text(&out.stdout),
        "lugha-api 1
package geo 1.2.0

module geo
  fun area(): i64
  re-export module geo.util as util

module geo.util
  fun twice(i64): i64
"
    );
}

#[test]
fn closing_a_door_is_breaking_and_opening_one_minor() {
    let dir = package(
        MANIFEST,
        &[
            ("lib.la", "public fun area(): i64 = 1;\n"),
            ("util.la", "public fun twice(x: i64): i64 = x * 2;\n"),
        ],
    );
    let verdict = |lib: &str| {
        let wrote = lughac(&dir.0, &["api", "--write"]);
        assert_eq!(wrote.status.code(), Some(0), "{}", text(&wrote.stderr));
        edit(&dir, lib);
        text(&lughac(&dir.0, &["api", "--check"]).stdout)
    };
    let opened = verdict("public import util;\npublic fun area(): i64 = 1;\n");
    assert!(opened.contains("verdict: minor"), "{opened}");
    let closed = verdict("public fun area(): i64 = 1;\n");
    assert!(closed.contains("verdict: breaking"), "{closed}");
}
