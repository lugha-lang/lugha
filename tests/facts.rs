//! `lughac facts`: what each function takes, does and reaches, in words and
//! as JSON, and its exit codes.

#[path = "common/cli.rs"]
mod cli;

use cli::{TempDir, lughac, text};

/// A program reading a file through a function it calls.
const PROGRAM: &[u8] = b"fun load(dir: Dir, path: string): string {
    dir.read_file(path).unwrap_or(\"\")
}

fun average(xs: i64[]): i64 {
    let mut sum = 0;
    for i in 0..xs.len { sum += xs[i]; }
    sum / xs.len
}

fun main(console: Console, fs: Fs) {
    let text = load(fs.cwd(), \"scores.txt\");
    console.println(\"{text.len} {average([1, 2])}\");
}
";

#[test]
fn each_function_is_told_in_words() {
    let dir = TempDir::with(&[("prog.la", PROGRAM)]);
    let out = lughac(&dir.0, &["facts", "prog.la"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let expected = "\
load   prog.la:1   fun load(dir: Dir, path: string): string
  takes    Dir
  does     uses Dir (read_file, line 2)

average   prog.la:5   fun average(xs: i64[]): i64
  pure

main   prog.la:11   fun main(console: Console, fs: Fs)
  takes    Console, Fs
  does     uses Fs (cwd, line 12)
           uses Console (println, line 13)
  reaches  uses Dir: main calls load, which uses Dir
";
    assert_eq!(text(&out.stdout), expected);
}

#[test]
fn json_is_one_document_with_its_version() {
    let dir = TempDir::with(&[("prog.la", PROGRAM)]);
    let out = lughac(&dir.0, &["facts", "prog.la", "--json"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let expected = concat!(
        "{\"facts\":1,\"functions\":[",
        "{\"name\":\"load\",\"kind\":\"fun\",\"file\":\"prog.la\",\"line\":1,\"column\":5,",
        "\"signature\":\"fun load(dir: Dir, path: string): string\",\"takes\":[\"Dir\"],",
        "\"does\":[{\"what\":\"uses Dir\",\"by\":\"read_file\",\"line\":2}],\"reaches\":[]},",
        "{\"name\":\"average\",\"kind\":\"fun\",\"file\":\"prog.la\",\"line\":5,\"column\":5,",
        "\"signature\":\"fun average(xs: i64[]): i64\",\"takes\":[],\"does\":[],\"reaches\":[]},",
        "{\"name\":\"main\",\"kind\":\"main\",\"file\":\"prog.la\",\"line\":11,\"column\":5,",
        "\"signature\":\"fun main(console: Console, fs: Fs)\",\"takes\":[\"Console\",\"Fs\"],",
        "\"does\":[{\"what\":\"uses Fs\",\"by\":\"cwd\",\"line\":12},",
        "{\"what\":\"uses Console\",\"by\":\"println\",\"line\":13}],",
        "\"reaches\":[{\"what\":\"uses Dir\",\"path\":[\"main\",\"load\"]}]}",
        "]}\n"
    );
    assert_eq!(text(&out.stdout), expected);
}

#[test]
fn a_file_without_main_is_a_library_named_as_it_writes_its_items() {
    let lib = b"fun shout() { let (tx, rx) = Chan<i64>.new(4); }\nfun loud() { shout(); }\n";
    let dir = TempDir::with(&[("lib.la", lib)]);
    let out = lughac(&dir.0, &["facts", "lib.la"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let stdout = text(&out.stdout);
    assert!(
        stdout.contains("loud   lib.la:2   fun loud()\n  reaches  makes a channel: loud calls shout, which makes a channel\n"),
        "{stdout}"
    );
}

#[test]
fn a_packages_functions_are_told_and_std_is_not() {
    let main = b"import util;\nimport std.math;\n\nfun main() {\n    let x = util.twice(2);\n    let y = math.sqrt(2.0);\n}\n";
    let dir = TempDir::with(&[
        ("main.la", main),
        (
            "lugha.toml",
            b"[packages]\nutil = { path = \"deps/util\" }\n",
        ),
    ]);
    std::fs::create_dir_all(dir.0.join("deps/util/src")).expect("temp dir is writable");
    let manifest = "[package]\nname = \"util\"\nversion = \"1.0.0\"\nsource = \"src\"\n";
    std::fs::write(dir.0.join("deps/util/lugha.toml"), manifest).expect("temp dir is writable");
    let lib = "public fun twice(n: i64): i64 = n * 2;\n";
    std::fs::write(dir.0.join("deps/util/src/lib.la"), lib).expect("temp dir is writable");
    let out = lughac(&dir.0, &["facts", "main.la", "--json"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let stdout = text(&out.stdout);
    assert!(
        stdout.contains("{\"name\":\"util.twice\",\"kind\":\"fun\""),
        "{stdout}"
    );
    assert!(!stdout.contains("sqrt"), "{stdout}");
}

#[test]
fn a_program_with_errors_is_exit_1_with_no_facts() {
    let dir = TempDir::with(&[("bad.la", b"fun main() { let x: i64 = \"a\"; }\n")]);
    let out = lughac(&dir.0, &["facts", "bad.la"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(text(&out.stderr).contains("E0403"), "{}", text(&out.stderr));
    assert!(out.stdout.is_empty(), "{}", text(&out.stdout));
}

#[test]
fn a_missing_file_is_exit_2() {
    let dir = TempDir::with(&[]);
    let out = lughac(&dir.0, &["facts", "nope.la"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(out.stdout.is_empty());
}
