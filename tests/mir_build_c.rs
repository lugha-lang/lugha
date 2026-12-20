//! Plain C calls compiled from the experimental MIR (`--via=mir`) at
//! `-O0` and `-O2`: C's strings, integers and handles cross as in the
//! default build, with the same objects left live (none) and the same
//! exit when C ends the program.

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

/// `src` as `main.la`, from the MIR: prints `out` and exits 0 leaving
/// nothing live, as the default build does.
fn runs_as_compiled(src: &str, out: &str) {
    let dir = TempDir::with(&[("main.la", src.as_bytes())]);
    for [mir, default] in runs(&dir.0, "main.la") {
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
fn c_strings_integers_and_handles_cross_from_the_mir() {
    runs_as_compiled(OBJECTIVE, "6\n42\nSuccess\ntrue\ntrue true\n");
}

#[test]
fn a_handle_is_a_map_key_from_the_mir() {
    let src = "extern \"malloc\" fun c_malloc(n: u64): CPtr;\n\
               extern fun free(p: CPtr);\n\
               fun main(console: Console) {\n\
               let (p, q) = (c_malloc(8), c_malloc(8));\n\
               let mut names: Map<CPtr, string> = Map {};\n\
               names.insert(p, \"p\");\n\
               names.insert(q, \"q\");\n\
               names.insert(p, \"p again\");\n\
               console.println(\"{names.len} {names[p]} {names[q]}\");\n\
               free(p);\n\
               free(q);\n}\n";
    runs_as_compiled(src, "2 p again q\n");
}

#[test]
fn a_signal_from_c_ends_the_program_as_by_default() {
    let src = "extern fun raise(sig: i32): i32;\n\
               fun main(console: Console) {\n    raise(11);\n    console.println(\"not reached\");\n}\n";
    let dir = TempDir::with(&[("main.la", src.as_bytes())]);
    for [mir, default] in runs(&dir.0, "main.la") {
        assert_eq!((mir.0.as_str(), mir.2), ("", Some(139)), "{}", mir.1);
        assert_eq!((mir.0, mir.2), (default.0, default.2));
    }
}

const OBJECTIVE: &str = "extern fun strlen(s: string): c_size;
extern fun labs(x: c_long): c_long;
extern fun strerror(n: i32): string;
extern fun getenv(name: string): Option<string>;
extern \"malloc\" fun c_malloc(n: u64): CPtr;
extern fun free(p: CPtr);

fun main(console: Console) {
    console.println(strlen(\"héllo\"));
    console.println(labs(-42));
    console.println(strerror(0));
    console.println(getenv(\"NO_SUCH_VARIABLE\").is_none());
    let (p, q) = (c_malloc(16), c_malloc(16));
    console.println(\"{p == p} {p != q}\");
    free(p);
    free(q);
}
";
