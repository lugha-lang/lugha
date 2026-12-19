//! The places the MIR's own panics name, compiled from the experimental
//! MIR (`--via=mir`) at `-O0` and `-O2`: the same reports the default
//! build gives.

#[path = "common/cli.rs"]
mod cli;

use std::path::Path;
use std::process::Command;

use cli::{TempDir, text};

/// Runs `file` (in `dir`) at `-O0` and `-O2`, from the MIR and then by
/// default: what each printed, its stderr and code.
fn runs(dir: &Path, file: &str) -> Vec<[(String, String, Option<i32>); 2]> {
    let run = |via: &[&str], level: &str| {
        let out = Command::new(env!("CARGO_BIN_EXE_lughac"))
            .arg("run")
            .args(via)
            .args([level, file])
            .current_dir(dir)
            .env("LUGHA_WORKERS", "1")
            .output()
            .expect("lughac starts");
        (text(&out.stdout), text(&out.stderr), out.status.code())
    };
    ["-O0", "-O2"]
        .iter()
        .map(|level| [run(&["--via=mir"], level), run(&[], level)])
        .collect()
}

#[test]
fn a_negative_narrow_index_names_its_place_from_the_mir() {
    let dir = TempDir::with(&[("places.la", OBJECTIVE.as_bytes())]);
    for [mir, default] in runs(&dir.0, "places.la") {
        assert_eq!(mir.0, "3\n");
        let want =
            "panic: index out of bounds: the length is 3 but the index is -1 at places.la:5:23";
        assert!(mir.1.contains(want), "{}", mir.1);
        assert_eq!(mir, default);
    }
}

#[test]
fn each_operation_that_panics_names_its_own_place_from_the_mir() {
    for (n, want) in [
        ("9223372036854775807", "overflow at ops.la:3:15"),
        ("0", "division by zero at ops.la:4:15"),
        ("-9223372036854775807 - 1", "overflow at ops.la:5:13"),
        ("-1", "negative array length at ops.la:6:13"),
        (
            "1",
            "out of bounds: from 0 to 2 of a string of length 1 at ops.la:7:17",
        ),
    ] {
        let src = OPERATIONS.replace("{N}", n);
        let dir = TempDir::with(&[("ops.la", src.as_bytes())]);
        for [mir, default] in runs(&dir.0, "ops.la") {
            assert!(mir.1.contains(want), "{n}: {}", mir.1);
            assert_eq!(mir, default, "{n}");
        }
    }
}

#[test]
fn two_indexes_in_a_write_and_an_argument_name_their_own_places_from_the_mir() {
    for (i, j, want) in [
        (
            "2",
            "0",
            "the length is 2 but the index is 2 at grid.la:7:9",
        ),
        (
            "1",
            "1",
            "the length is 1 but the index is 1 at grid.la:7:12",
        ),
        ("0", "0", "integer overflow at grid.la:8:39"),
    ] {
        let src = GRID.replace("{I}", i).replace("{J}", j);
        let dir = TempDir::with(&[("grid.la", src.as_bytes())]);
        for [mir, default] in runs(&dir.0, "grid.la") {
            assert!(mir.1.contains(want), "{i} {j}: {}", mir.1);
            assert_eq!(mir, default, "{i} {j}");
        }
    }
}

const OBJECTIVE: &str = "fun main(console: Console) {
    let xs = [1, 2, 3];
    let i: i32 = -1;
    console.println(xs[1] + 1);
    console.println(xs[i]);
}
";

/// Each line panics for one `n`: `+` at its largest, `/` by zero, `-` of
/// the smallest, a negative repeat, and a slice past the end.
const OPERATIONS: &str = "fun main(console: Console) {
    let n: i64 = {N};
    let a = n + 1;
    let b = 1 / n;
    let c = -n;
    let d = [0; n];
    let e = \"x\".slice(0, n + 1);
    console.println(\"{a} {b} {c} {d.len} {e}\");
}
";

/// A `+=` through two indexes, either out of bounds for some `i` and `j`,
/// then an overflow in a call's argument.
const GRID: &str = "fun sum(a: i64, b: i64): i64 = a + b;

fun main(console: Console) {
    let mut grid = [[1, 2], [3]];
    let i = {I};
    let j = {J};
    grid[i][j] += 1;
    console.println(sum(1, grid[0][0] + 9223372036854775806));
}
";
