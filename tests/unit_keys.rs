//! A debug build reuses a unit's object by a key taken from its code
//! before the unit is lowered. Each edit here rebuilds exactly the units
//! it must, and the program then prints what a build from scratch prints.
//! Every build runs with `LUGHA_UNITS_CHECK=1`, which lowers each reused
//! unit anyway and fails the build if its code is not what its kept
//! object was made from.

#[path = "common/cli.rs"]
mod cli;

use std::path::Path;
use std::process::{Command, Output};

use cli::{TempDir, text};

const SHAPES: &str = "public interface Shape {
    fun area(self): i64;
}

public struct Square { side: i64 }

impl Shape for Square {
    fun area(self): i64 = self.side * self.side;
}

public enum Mark { Dot, Cross(i64) }

public const SIDES: i64 = 4;

public fun square(side: i64): Shape = Square { side };

public fun biggest<T: Ord>(xs: T[]): T {
    let mut best = xs[0];
    for x of xs {
        if x > best {
            best = x;
        }
    }
    best
}
";

const STATS: &str = "import geo.shapes;

public fun top(xs: i64[]): i64 = shapes.biggest(xs);
";

const MAIN: &str = "import geo.shapes;
import stats;

fun weight(m: shapes.Mark): i64 = match m {
    .Dot => 1,
    _ => 5,
};

fun side(s: shapes.Shape): i64 = match s {
    q: shapes.Square => q.side,
    _ => 0,
};

fun main(console: Console) {
    let s = shapes.square(3);
    console.println(s.area() + shapes.SIDES);
    console.println(shapes.biggest([3, 9, 2]) + stats.top([4, 1]));
    console.println(weight(shapes.Mark.Cross(2)));
    console.println(side(s));
}
";

/// The program's four units: the main module, `stats`, `geo.shapes`, and
/// the prelude's.
const UNITS: usize = 4;

/// The program above in a fresh folder.
fn program() -> TempDir {
    let dir = TempDir::with(&[("main.la", MAIN.as_bytes()), ("stats.la", STATS.as_bytes())]);
    std::fs::create_dir_all(dir.0.join("geo")).expect("temp dir is writable");
    std::fs::write(dir.0.join("geo/shapes.la"), SHAPES).expect("temp dir is writable");
    dir
}

/// Builds `main.la` in `dir` at `-O0` to `out`, with the unit cache in
/// `dir/<cache>` and the check on unless `check` is false.
fn build(dir: &Path, (out, cache): (&str, &str), check: bool) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_lughac"));
    command
        .args(["build", "-O0", "-o", out, "main.la"])
        .current_dir(dir)
        .env("LUGHA_TIME", "1")
        .env("LUGHA_CACHE", dir.join(cache))
        .env_remove("LUGHA_JOBS");
    if check {
        command.env("LUGHA_UNITS_CHECK", "1");
    } else {
        command.env_remove("LUGHA_UNITS_CHECK");
    }
    let built = command.output().expect("lughac runs");
    assert!(built.status.success(), "{}", text(&built.stderr));
    built
}

/// What `dir/exe` prints.
fn run(dir: &Path, exe: &str) -> String {
    let ran = Command::new(dir.join(exe))
        .output()
        .expect("the program runs");
    assert!(ran.status.success(), "{}", text(&ran.stderr));
    text(&ran.stdout)
}

/// How many units a build's timing says were made.
fn made(built: &Output) -> usize {
    let stderr = text(&built.stderr);
    let line = (stderr.lines())
        .find_map(|l| l.strip_prefix("lughac: units"))
        .unwrap_or_else(|| panic!("no units line in:\n{stderr}"));
    let count = line.split_whitespace().next().expect("a count");
    count.parse().expect("a number")
}

/// Builds the program, makes `edits` (file, text, replacement), builds
/// again and returns how many units the second build made, after
/// checking that its program prints what one built from scratch does.
fn rebuilt_after(edits: &[(&str, &str, &str)]) -> usize {
    let dir = program();
    assert_eq!(made(&build(&dir.0, ("prog", "cache"), true)), UNITS);
    for (file, from, to) in edits {
        let path = dir.0.join(file);
        let old = std::fs::read_to_string(&path).expect("the file is there");
        assert!(old.contains(from), "{file} holds {from:?}");
        std::fs::write(&path, old.replacen(from, to, 1)).expect("temp dir is writable");
    }
    let again = made(&build(&dir.0, ("prog", "cache"), true));
    build(&dir.0, ("fresh", "fresh-cache"), true);
    assert_eq!(run(&dir.0, "prog"), run(&dir.0, "fresh"));
    again
}

#[test]
fn an_unchanged_rebuild_lowers_no_unit() {
    let dir = program();
    build(&dir.0, ("prog", "cache"), false);
    let again = build(&dir.0, ("prog", "cache"), false);
    assert_eq!(made(&again), 0);
    let stderr = text(&again.stderr);
    assert!(!stderr.contains("build LLVM IR"), "{stderr}");
    assert_eq!(run(&dir.0, "prog"), "13\n13\n5\n3\n");
}

#[test]
fn a_function_body_rebuilds_its_unit_alone() {
    let edit = ("stats.la", "shapes.biggest(xs)", "shapes.biggest(xs) + 1");
    assert_eq!(rebuilt_after(&[edit]), 1);
}

#[test]
fn a_comment_above_a_function_rebuilds_its_unit_for_the_panic_places() {
    let edit = ("stats.la", "public fun top", "// the top\npublic fun top");
    assert_eq!(rebuilt_after(&[edit]), 1);
}

#[test]
fn a_generics_body_rebuilds_each_unit_using_it() {
    // Copied into the main module's unit and `stats`; and `geo.shapes`
    // itself, as any edit to a file that moves its lines' ends does.
    let edit = ("geo/shapes.la", "x > best", "x >= best");
    assert_eq!(rebuilt_after(&[edit]), 3);
}

#[test]
fn a_constants_value_rebuilds_the_unit_that_sets_it() {
    let edit = ("geo/shapes.la", "SIDES: i64 = 4", "SIDES: i64 = 7");
    assert_eq!(rebuilt_after(&[edit]), 1);
}

#[test]
fn lines_moved_in_a_file_of_the_same_length_rebuild_what_reports_them() {
    // The same bytes, one space now a line break: `square` and `biggest`
    // are a line further down, in `geo.shapes`, `stats` and the main unit.
    let edit = (
        "geo/shapes.la",
        "public const SIDES: i64",
        "public const SIDES:\ni64",
    );
    assert_eq!(rebuilt_after(&[edit]), 3);
}

#[test]
fn a_structs_field_rebuilds_every_unit() {
    let edits = [
        ("geo/shapes.la", "{ side: i64 }", "{ side: i64, pad: i64 }"),
        (
            "geo/shapes.la",
            "Square { side };",
            "Square { side, pad: 0 };",
        ),
    ];
    assert_eq!(rebuilt_after(&edits), UNITS);
}

#[test]
fn an_enums_variant_rebuilds_every_unit() {
    let edit = ("geo/shapes.la", "Cross(i64) }", "Cross(i64), Ring }");
    assert_eq!(rebuilt_after(&[edit]), UNITS);
}

#[test]
fn a_new_interface_impl_rebuilds_every_unit() {
    let added = "public struct Tri { b: i64 }\n\nimpl Shape for Tri {\n    fun area(self): i64 = self.b;\n}\n\npublic const SIDES";
    let edit = ("geo/shapes.la", "public const SIDES", added);
    assert_eq!(rebuilt_after(&[edit]), UNITS);
}

#[test]
fn a_callees_signature_rebuilds_its_callers() {
    let edits = [
        (
            "stats.la",
            "top(xs: i64[]): i64 = shapes.biggest(xs)",
            "top(xs: i64[], k: i64): i64 = shapes.biggest(xs) + k",
        ),
        ("main.la", "stats.top([4, 1])", "stats.top([4, 1], 0)"),
    ];
    assert_eq!(rebuilt_after(&edits), 2);
}
