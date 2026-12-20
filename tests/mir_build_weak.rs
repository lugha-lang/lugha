//! `Weak` references compiled from the experimental MIR (`--via=mir`) at
//! `-O0` and `-O2`: made, read and shown as the default build does, with
//! the same objects left live (none) and the same use-after-free checks.

#[path = "common/cli.rs"]
mod cli;

use std::path::Path;
use std::process::Command;

use cli::{TempDir, text};

/// Runs `file` (in `dir`) at `-O0` and `-O2`, counting and poisoning
/// freed objects, from the MIR and then by default: what each printed,
/// its stderr and code.
fn runs(dir: &Path, file: &str) -> Vec<[(String, String, Option<i32>); 2]> {
    let run = |via: &[&str], level: &str| {
        let out = Command::new(env!("CARGO_BIN_EXE_lughac"))
            .arg("run")
            .args(via)
            .args([level, file])
            .current_dir(dir)
            .env("LUGHA_WORKERS", "1")
            .env("LUGHA_RC_REPORT", "1")
            .env("LUGHA_RC_POISON", "1")
            .output()
            .expect("lughac starts");
        (text(&out.stdout), text(&out.stderr), out.status.code())
    };
    ["-O0", "-O2"]
        .iter()
        .map(|level| [run(&["--via=mir"], level), run(&[], level)])
        .collect()
}

/// `file` in `dir`, from the MIR: prints `out`, exits 0 and leaves
/// nothing live, as the default build does.
fn runs_as_compiled(dir: &Path, file: &str, out: &str) {
    for [mir, default] in runs(dir, file) {
        assert_eq!(mir.0, out, "{}", mir.1);
        assert_eq!(mir.2, Some(0));
        // The MIR may make fewer objects than the default build: what
        // matters is that both free every one.
        for stderr in [&mir.1, &default.1] {
            assert!(stderr.contains(" 0 live"), "{stderr}");
        }
        assert_eq!((mir.0, mir.2), (default.0, default.2));
    }
}

#[test]
fn a_weak_reference_is_made_read_and_shown_from_the_mir() {
    let dir = TempDir::with(&[("weak.la", OBJECTIVE.as_bytes())]);
    runs_as_compiled(&dir.0, "weak.la", "kept true\nWeak(…)\nfalse\n");
}

#[test]
fn a_tree_with_weak_parent_links_is_freed_from_the_mir() {
    let dir = Path::new("tests/programs/types/weak_refs");
    let out = std::fs::read_to_string(dir.join("tree.stdout")).expect("its output");
    runs_as_compiled(dir, "tree.la", &out);
}

#[test]
fn cycles_are_collected_in_a_program_without_tasks_from_the_mir() {
    let dir = Path::new("tests/programs/types/weak_refs");
    let out = std::fs::read_to_string(dir.join("collected.stdout")).expect("its output");
    runs_as_compiled(dir, "collected.la", &out);
}

const OBJECTIVE: &str = "fun main(console: Console) {
    let kept = Ref.new(\"kept\");
    let w = Weak.new(kept);
    match w.get() {
        .Some(b) => console.println(\"{b.get()} {b.is(kept)}\"),
        .None => console.println(\"gone\"),
    }
    console.println(w.debug());
    console.println(w.get().is_some());
}
";
