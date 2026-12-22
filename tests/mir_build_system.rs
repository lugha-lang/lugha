//! The system's calls compiled from the experimental MIR (`--via=mir`),
//! run with objects counted and freed ones poisoned, at `-O0` and `-O2`:
//! `main`'s capabilities, a program started, files and folders in a
//! scratch folder, stdin read by line and as bytes, and a program's own
//! `Console` and the prelude's one-stream ones, called through their
//! tables as in the default build.

#[path = "common/cli.rs"]
mod cli;

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use cli::{TempDir, text};

/// Runs `file` (in `dir`) from the MIR at `-O0` and `-O2`, given `stdin`,
/// with objects counted and freed ones poisoned, on one worker as the
/// suite runs: what it printed, its stderr and code. `prepare` runs
/// before each, so each starts from the same folder.
fn counted_run(
    dir: &Path,
    file: &str,
    stdin: &[u8],
    prepare: impl Fn(),
) -> Vec<(String, String, Option<i32>)> {
    ["-O0", "-O2"]
        .iter()
        .map(|level| {
            prepare();
            let mut child = Command::new(env!("CARGO_BIN_EXE_lughac"))
                .args(["run", "--via=mir", level, file])
                .current_dir(dir)
                .env("LUGHA_WORKERS", "1")
                .env("LUGHA_RC_REPORT", "1")
                .env("LUGHA_RC_POISON", "1")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .expect("lughac starts");
            (child.stdin.take().expect("piped"))
                .write_all(stdin)
                .expect("stdin is written");
            let out = child.wait_with_output().expect("lughac finishes");
            (text(&out.stdout), text(&out.stderr), out.status.code())
        })
        .collect()
}

#[test]
fn a_clock_the_environment_a_program_and_randomness_from_the_mir() {
    let dir = TempDir::with(&[("objective.la", OBJECTIVE.as_bytes())]);
    for (out, err, code) in counted_run(&dir.0, "objective.la", b"", || {}) {
        // Windows has no `echo` program, only the shell's, and programs
        // start without a shell: the run fails, its error on stderr.
        let echoed = if cfg!(windows) { "" } else { "hi\n" };
        assert_eq!(
            out,
            format!("true\ntrue\n{echoed}16\ntrue\ntrue\n"),
            "{err}"
        );
        assert!(err.contains(" 0 live"), "{err}");
        assert_eq!(code, Some(0));
    }
}

#[test]
fn files_and_folders_from_the_mir() {
    let dir = TempDir::with(&[("files.la", FILES.as_bytes())]);
    let scratch = dir.0.join("box");
    let fresh = || {
        // A first run's folder, if any, so the next starts as it did.
        let _ = std::fs::remove_dir_all(&scratch);
    };
    for (out, err, code) in counted_run(&dir.0, "files.la", b"", fresh) {
        let want = "one\ntwo\n[\"a.txt\", \"b.txt\"]\nOk(3)\ntrue\ntrue\n$Dir { h: <$Resource> }\n";
        assert_eq!(out, want, "{err}");
        assert!(err.contains(" 0 live"), "{err}");
        assert_eq!(code, Some(0));
    }
}

#[test]
fn stdin_by_line_and_as_bytes_from_the_mir() {
    let dir = TempDir::with(&[("lines.la", LINES.as_bytes())]);
    let stdin = b"one\r\n\xff\ntwo\n\x00\xff";
    for (out, err, code) in counted_run(&dir.0, "lines.la", stdin, || {}) {
        let want = "[one]\nline 2 is not valid UTF-8\n[two]\n6 [0, 255]\nOk(None)\n";
        assert_eq!(out, want, "{err}");
        assert!(err.contains(" 0 live"), "{err}");
        assert_eq!(code, Some(0));
    }
}

#[test]
fn a_value_held_for_c_is_kept_and_read_from_the_mir() {
    let src = "fun main(console: Console) {\n    let h = Held.new([1, 2]);\n    console.println(h.value().debug());\n}\n";
    let dir = TempDir::with(&[("held.la", src.as_bytes())]);
    for (out, err, code) in counted_run(&dir.0, "held.la", b"", || {}) {
        assert_eq!((out.as_str(), code), ("[1, 2]\n", Some(0)), "{err}");
    }
}

#[test]
fn a_programs_own_console_and_one_streams_from_the_mir() {
    let dir = TempDir::with(&[("consoles.la", CONSOLES.as_bytes())]);
    let runs = counted_run(&dir.0, "consoles.la", b"typed\n", || {});
    let default = Command::new(env!("CARGO_BIN_EXE_lughac"))
        .args(["run", "consoles.la"])
        .current_dir(&dir.0)
        .stdin(Stdio::null())
        .output()
        .expect("lughac starts");
    for (out, err, code) in runs {
        let want = "[fake hello] [fake ok]\nout only\ngot typed\n";
        assert_eq!((out.as_str(), code), (want, Some(0)), "{err}");
        assert_eq!(out, text(&default.stdout).replace("got \n", "got typed\n"));
        assert!(err.contains("err only"), "{err}");
        assert!(!err.contains("hidden"), "{err}");
        assert!(err.contains(" 0 live"), "{err}");
    }
}

const CONSOLES: &str = "actor Lines {\n    all: string[],\n    fun add(mut self, line: string) { self.all.push(line); }\n    fun get(self): string[] = self.all;\n}\n\nstruct Fake { lines: Lines }\n\nimpl Console for Fake {\n    fun print(self, x: Display) { self.lines.add(x.show()); }\n    fun println(self, x: Display) { self.lines.add(\"[fake {x.show()}]\"); }\n    fun eprint(self, x: Display) {}\n    fun eprintln(self, x: Display) {}\n    fun read_line(self): Result<Option<string>, string> = Ok(Some(\"ok\"));\n    fun read_bytes(self): Result<u8[], string> = Ok([]);\n    fun flush(self) {}\n}\n\nfun greet(console: Console) {\n    console.println(\"hello\");\n    let line = console.read_line().unwrap().unwrap_or(\"\");\n    console.println(line);\n}\n\nfun main(console: Console, root: Scope) {\n    let lines = root.spawn(Lines { all: [] });\n    greet(Fake { lines: lines });\n    console.println(lines.get().join(\" \"));\n    lines.stop();\n    let out = console.stdout_only();\n    out.println(\"out only\");\n    out.eprintln(\"hidden\");\n    let err = console.stderr_only();\n    err.println(\"hidden\");\n    err.eprintln(\"err only\");\n    console.println(\"got {console.read_line().unwrap().unwrap_or(\"\")}\");\n}\n";

const OBJECTIVE: &str = "// The objective: a clock, the environment, a program run, randomness.\nimport std.random;\n\nfun main(console: Console, clock: Clock, env: Env, proc: Proc, entropy: Entropy): i32 {\n    let start = clock.monotonic_ms();\n    console.println(clock.now_ms() > 0);\n    console.println(env.get(\"HOME\").is_some());\n    match proc.run(\"echo\", [\"hi\"]) {\n        .Ok(out) => console.print(out.stdout),\n        .Err(e) => console.eprintln(e),\n    }\n    console.println(entropy.bytes(16).len);\n    let mut rng = random.from_entropy(entropy);\n    console.println(rng.below(6) < 6);\n    console.println(clock.monotonic_ms() >= start);\n    0\n}\n";

const FILES: &str = "fun main(console: Console, fs: Fs): i32 {\n    let d = fs.cwd();\n    match d.make_dir(\"box\") {\n        .Ok(_) => {}\n        .Err(e) => console.println(e),\n    }\n    let b = d.dir(\"box\").unwrap();\n    {\n        let f = b.create(\"a.txt\").unwrap();\n        defer f.close();\n        f.write_text(\"one\\n\").unwrap();\n        f.write_text(\"two\\n\").unwrap();\n    }\n    b.write_bytes(\"b.txt\", \"bee\".to_bytes()).unwrap();\n    console.print(b.read_file(\"a.txt\").unwrap());\n    let mut names = b.list(\".\").unwrap();\n    names.sort();\n    console.println(names.debug());\n    console.println(b.size(\"b.txt\").debug());\n    console.println(d.is_file(\"box/b.txt\"));\n    console.println(b.read_file(\"missing.txt\").is_err());\n    console.println(fs.cwd().debug());\n    0\n}\n";

const LINES: &str = "fun main(console: Console): i32 {\n    let mut total = 0;\n    for _ of [1, 2, 3] {\n        match console.read_line() {\n            .Ok(.Some(line)) => {\n                total += line.len;\n                console.println(\"[{line}]\");\n            }\n            .Ok(.None) => console.println(\"end\"),\n            .Err(e) => console.println(e),\n        }\n    }\n    let rest = console.read_bytes().unwrap();\n    console.println(\"{total} {rest.debug()}\");\n    console.println(console.read_line().debug());\n    0\n}\n";
