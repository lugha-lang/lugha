//! A program's arguments and standard input in the interpreter.

use crate::mir::test_util::bodies;
use crate::mir::{Input, print, run};

/// What `src` prints and exits with, given `args` (after its own path)
/// and `stdin`.
fn given(src: &str, args: &[&str], stdin: &[u8]) -> (String, i32) {
    let input = Input {
        args: std::iter::once("prog")
            .chain(args.iter().copied())
            .map(String::from)
            .collect(),
        stdin: stdin.to_vec(),
        tally: None,
    };
    let mut out = Vec::new();
    let code = run(&bodies(src), &mut out, input).expect("the program runs");
    (String::from_utf8(out).expect("UTF-8 output"), code)
}

#[test]
fn main_takes_its_arguments_its_own_path_first() {
    let src = "fun main(args: string[], console: Console) {\n\
            console.println(args.len);\n\
            console.println(args[0]);\n\
            console.println(args[2]);\n\
        }\n";
    assert_eq!(given(src, &["a", "b c"], b""), ("3\nprog\nb c\n".into(), 0));
}

#[test]
fn lines_drop_their_ends_and_a_bad_one_is_an_error_numbered_in_turn() {
    let src = "fun main(console: Console) {\n\
            loop {\n\
                match console.read_line() {\n\
                    .Ok(.Some(line)) => console.println(\"[{line}]\"),\n\
                    .Ok(.None) => { console.println(\"end\"); return; }\n\
                    .Err(e) => console.println(e),\n\
                }\n\
            }\n\
        }\n";
    let stdin = b"one\r\n\xff\ntwo\n\nlast";
    let printed = "[one]\nline 2 is not valid UTF-8\n[two]\n[]\n[last]\nend\n";
    assert_eq!(given(src, &[], stdin), (printed.into(), 0));
}

#[test]
fn bytes_are_what_is_left_after_the_lines_read() {
    let src = "fun main(console: Console) {\n\
            let first = console.read_line().unwrap().unwrap();\n\
            let rest = console.read_bytes().unwrap();\n\
            console.println(\"{first} {rest.debug()}\");\n\
            console.println(console.read_bytes().unwrap().len);\n\
        }\n";
    assert_eq!(
        given(src, &[], b"hi\n\x00\xff"),
        ("hi [0, 255]\n0\n".into(), 0)
    );
}

#[test]
fn reads_print_as_runtime_calls() {
    let src = "fun main(console: Console) {\n\
            let l = console.read_line();\n\
            let b = console.read_bytes();\n\
            console.println(l.is_ok() && b.is_ok());\n\
        }\n";
    let printed = print(&bodies(src));
    for pin in ["rt.read_line()", "rt.read_bytes()"] {
        assert!(printed.contains(pin), "{pin:?} in\n{printed}");
    }
}

#[test]
fn flush_writes_nothing_more_as_printing_goes_out_at_once() {
    let src = "fun main(console: Console) {\n    console.print(\"a\");\n    console.flush();\n    console.println(\"b\");\n}\n";
    assert_eq!(crate::mir::test_util::ran(src), ("ab\n".into(), 0));
}

/// A built program keeps standard output in a buffer when it is not a
/// terminal, so the runtime is asked to write it out.
#[test]
fn flush_prints_as_a_runtime_call() {
    let src = "fun main(console: Console) {\n    console.print(\"a\");\n    console.flush();\n}\n";
    let printed = print(&bodies(src));
    assert!(printed.contains("rt.flush()"), "in\n{printed}");
}

#[test]
fn a_programs_own_console_is_called_through_its_table() {
    let src = "struct Quiet { n: i64 }\n\
               impl Console for Quiet {\n\
               fun print(self, x: Display) {}\n\
               fun println(self, x: Display) {}\n\
               fun eprint(self, x: Display) {}\n\
               fun eprintln(self, x: Display) {}\n\
               fun read_line(self): Result<Option<string>, string> = Ok(None);\n\
               fun read_bytes(self): Result<u8[], string> = Ok([]);\n\
               fun flush(self) {}\n}\n\
               fun greet(console: Console) { console.println(\"hi\"); }\n\
               fun main(console: Console) { greet(Quiet { n: 1 }); greet(console); }\n";
    assert_eq!(crate::mir::test_util::ran(src), ("hi\n".into(), 0));
}

#[test]
fn a_one_stream_console_writes_its_own_stream_only() {
    let src = "fun main(console: Console) {\n\
               let out = console.stdout_only();\n\
               out.println(\"out\");\n\
               let err = console.stderr_only();\n\
               err.println(\"hidden\");\n\
               console.println(err.read_line().debug());\n}\n";
    assert_eq!(
        crate::mir::test_util::ran(src),
        ("out\nOk(None)\n".into(), 0)
    );
}
