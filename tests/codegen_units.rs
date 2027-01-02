//! A debug build compiles its code in units, one per module, on several
//! threads, and reuses a unit's object while its code is unchanged: what
//! crosses modules (type patterns, interface values, constants, generic
//! instances, tasks) works as in one module, and `-O2` stays whole.

#[path = "common/cli.rs"]
mod cli;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use cli::{TempDir, text};

const SHAPES: &str = "public interface Shape {
    fun area(self): i64;
}

public struct Square { side: i64 }

impl Shape for Square {
    fun area(self): i64 = self.side * self.side;
}

public struct Circle { r: i64 }

impl Shape for Circle {
    fun area(self): i64 = 3 * self.r * self.r;
}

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

fun describe(s: shapes.Shape): string = match s {
    q: shapes.Square => \"a square of side {q.side}\",
    _: shapes.Circle => \"a circle\",
    _ => \"something else\",
};

fun main(console: Console, root: Scope) {
    let s = shapes.square(3);
    console.println(describe(s));
    console.println(describe(shapes.Circle { r: 1 }));
    console.println(s.area() + shapes.SIDES);
    console.println(shapes.biggest([3, 9, 2]) + stats.top([4, 1]));
    let task = root.spawn(stats.top([7, 8]));
    console.println(task.join().unwrap());
}
";

const PRINTS: &str = "a square of side 3\na circle\n13\n13\n8\n";

/// The program above in a fresh folder.
fn program() -> TempDir {
    let dir = TempDir::with(&[("main.la", MAIN.as_bytes()), ("stats.la", STATS.as_bytes())]);
    with_shapes(&dir);
    dir
}

/// Writes `geo/shapes.la` into `dir`.
fn with_shapes(dir: &TempDir) {
    std::fs::create_dir_all(dir.0.join("geo")).expect("temp dir is writable");
    std::fs::write(dir.0.join("geo/shapes.la"), SHAPES).expect("temp dir is writable");
}

/// `lughac <args>` in `dir`, timing on, with `env` set. The cache is the
/// usual one, whose C objects every test shares (compiling the runtime
/// afresh takes minutes on some runners); each build's units have their
/// own folder in it, named by its output's path.
fn lughac(dir: &Path, args: &[&str], env: &[(&str, &str)]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_lughac"));
    command
        .args(args)
        .current_dir(dir)
        .env("LUGHA_TIME", "1")
        // Every reused unit checked against what its code makes now.
        .env("LUGHA_UNITS_CHECK", "1")
        .env_remove("LUGHA_JOBS");
    for (name, value) in env {
        command.env(name, value);
    }
    command.output().expect("lughac runs")
}

/// Builds `main.la` in `dir` to `prog` and runs it, returning what the
/// build's timing says of units.
fn build_and_run(dir: &Path, level: &str, env: &[(&str, &str)]) -> String {
    let built = lughac(dir, &["build", level, "-o", "prog", "main.la"], env);
    assert!(built.status.success(), "{}", text(&built.stderr));
    let ran = Command::new(dir.join("prog"))
        .output()
        .expect("the program runs");
    assert!(ran.status.success(), "{}", text(&ran.stderr));
    assert_eq!(text(&ran.stdout), PRINTS);
    units(&text(&built.stderr))
}

/// The timing report's units line, `N made, M reused`, or `""` without one.
fn units(stderr: &str) -> String {
    (stderr.lines())
        .find_map(|l| l.strip_prefix("lughac: units"))
        .map_or(String::new(), |l| l.trim().to_string())
}

/// Every object file kept under `dir`, at any depth.
fn objects(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return found;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            found.extend(objects(&path));
        } else if path.extension().is_some_and(|e| e == "o") {
            found.push(path);
        }
    }
    found
}

#[test]
fn what_crosses_modules_works_in_units_as_in_one_module() {
    let dir = program();
    // The main module, `stats`, `geo.shapes` and the prelude.
    assert_eq!(build_and_run(&dir.0, "-O0", &[]), "4 made, 0 reused");
    // Whole at -O2: no units.
    assert_eq!(build_and_run(&dir.0, "-O2", &[]), "");
}

#[test]
fn a_second_build_reuses_every_unit_and_an_edit_rebuilds_one() {
    let dir = program();
    assert_eq!(build_and_run(&dir.0, "-O0", &[]), "4 made, 0 reused");
    assert_eq!(build_and_run(&dir.0, "-O0", &[]), "0 made, 4 reused");
    // A comment changes no code, but its file's lines: the places its
    // unit reports are rebuilt, and nothing else.
    let stats = format!("{STATS}// a note\n");
    std::fs::write(dir.0.join("stats.la"), stats).unwrap();
    assert_eq!(build_and_run(&dir.0, "-O0", &[]), "1 made, 3 reused");
    let changed = STATS.replace("shapes.biggest(xs)", "shapes.biggest(xs) + 0");
    std::fs::write(dir.0.join("stats.la"), changed).unwrap();
    assert_eq!(build_and_run(&dir.0, "-O0", &[]), "1 made, 3 reused");
}

/// The program above as package `shop`, whose units are kept in its
/// `target/debug/units/`.
fn package() -> TempDir {
    let dir = program();
    std::fs::write(dir.0.join("lugha.toml"), "[package]\nname = \"shop\"\n").unwrap();
    std::fs::create_dir_all(dir.0.join(".git")).unwrap();
    dir
}

/// Builds package `dir`'s `main.la` and runs it, returning what the
/// build's timing says of units.
fn build_package(dir: &Path) -> String {
    let built = lughac(dir, &["build", "main.la"], &[]);
    assert!(built.status.success(), "{}", text(&built.stderr));
    let ran = Command::new(dir.join("target").join("debug").join("main"))
        .output()
        .expect("the program runs");
    assert_eq!(text(&ran.stdout), PRINTS);
    units(&text(&built.stderr))
}

#[test]
fn a_cut_short_object_is_made_again_not_linked() {
    let dir = package();
    build_package(&dir.0);
    let kept = objects(&dir.0.join("target").join("debug").join("units"));
    assert_eq!(kept.len(), 4, "one object per unit");
    for object in kept {
        std::fs::write(object, b"not an object").unwrap();
    }
    // An edit, so the package isn't already up to date: its own unit is
    // made for the edit, the other three for their broken objects.
    std::fs::write(dir.0.join("main.la"), format!("{MAIN}// a note\n")).unwrap();
    assert_eq!(build_package(&dir.0), "4 made, 0 reused");
}

#[test]
fn a_cache_that_cant_be_written_still_builds() {
    let dir = package();
    // A file where the units' folder would be.
    std::fs::create_dir_all(dir.0.join("target").join("debug")).unwrap();
    std::fs::write(dir.0.join("target").join("debug").join("units"), b"").unwrap();
    assert_eq!(build_package(&dir.0), "4 made, 0 reused");
}

#[test]
fn any_number_of_jobs_builds_the_same_program() {
    for jobs in ["1", "3", "0", "x"] {
        let dir = program();
        let built = build_and_run(&dir.0, "-O0", &[("LUGHA_JOBS", jobs)]);
        assert_eq!(built, "4 made, 0 reused", "LUGHA_JOBS={jobs}");
    }
}

#[test]
fn a_packages_units_are_kept_in_its_target_folder() {
    let dir = package();
    assert_eq!(build_package(&dir.0), "4 made, 0 reused");
    let kept = objects(&dir.0.join("target").join("debug").join("units"));
    assert_eq!(kept.len(), 4);
    std::fs::write(dir.0.join("stats.la"), format!("{STATS}// a note\n")).unwrap();
    assert_eq!(build_package(&dir.0), "1 made, 3 reused");
}

#[cfg(target_os = "linux")]
#[test]
fn a_shared_library_is_built_whole_and_exports_only_its_c_entries() {
    let lib = "import geo.shapes;\n\nextern fun area_of(side: i64): i64 {\n    shapes.square(side).area()\n}\n";
    let dir = TempDir::with(&[("lib.la", lib.as_bytes())]);
    with_shapes(&dir);
    let built = lughac(&dir.0, &["build", "--shared", "lib.la"], &[]);
    assert!(built.status.success(), "{}", text(&built.stderr));
    assert_eq!(units(&text(&built.stderr)), "", "built whole");
    let Ok(nm) = Command::new("nm")
        .args(["-D", "--defined-only", "liblib.so"])
        .current_dir(&dir.0)
        .output()
    else {
        return; // No `nm` here: the build itself is what's checked.
    };
    let symbols = text(&nm.stdout);
    assert!(symbols.contains("area_of"), "{symbols}");
    assert!(!symbols.contains("lugha_fn_"), "{symbols}");
}
