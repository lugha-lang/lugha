//! Copies that borrow from an unchanged source: no `retain`, no `release`,
//! and a source never kept longer than it would have been.

use crate::mir::test_util::{bodies, ran};
use crate::mir::{Counts, Input, Program, print, run, verify};

/// `src` lowered, every body verified.
fn checked(src: &str) -> Program {
    let program = bodies(src);
    for body in program.iter() {
        assert_eq!(verify(body), Ok(()), "{}\n{}", body.name, print(&program));
    }
    program
}

/// Body `name` of `printed`, up to the next blank line.
fn body_of<'a>(printed: &'a str, name: &str) -> &'a str {
    let at = printed
        .find(&format!("fun {name}("))
        .unwrap_or_else(|| panic!("{name} in\n{printed}"));
    let rest = &printed[at..];
    &rest[..rest.find("\n\n").unwrap_or(rest.len())]
}

const LONGEST: &str = "struct Line { words: string[] }\n\
    fun longest(l: Line): string {\n\
        let mut best = \"\";\n\
        for i in 0..l.words.len {\n\
            let w = l.words[i];\n\
            if w.len > best.len { best = w; }\n\
        }\n\
        best\n\
    }\n";

#[test]
fn an_element_read_from_an_unchanged_parameter_borrows() {
    let src = format!(
        "{LONGEST}fun main(console: Console) {{\n\
            let l = Line {{ words: [\"a\" + \"\", \"abc\" + \"\", \"ab\" + \"\"] }};\n\
            console.println(longest(l));\n\
        }}\n"
    );
    let printed = print(&checked(&src));
    let longest = body_of(&printed, "longest");
    assert!(longest.contains("let _8: string  // w"), "{longest}");
    assert!(!longest.contains("retain _1.words"), "{longest}");
    assert!(!longest.contains("release _8"), "{longest}");
    // Only keeping the word retains it.
    assert!(longest.contains("retain _8; _2 = _8"), "{longest}");
    assert_eq!(ran(&src), ("abc\n".into(), 0));
}

#[test]
fn a_copy_whose_source_changes_while_it_is_read_holds_its_own() {
    for change in [
        "xs[0] = \"new\" + \"\";",
        "xs.push(\"more\" + \"\");",
        "xs = [\"other\" + \"\"];",
        "grow(mut xs);",
        "console.println(xs.pop().debug());",
        "xs.clear();",
    ] {
        let src = format!(
            "fun grow(mut xs: string[]) {{ xs[0] = \"grown\" + \"\"; }}\n\
            fun main(console: Console) {{\n\
                let mut xs = [\"abc\" + \"\", \"de\" + \"\"];\n\
                let w = xs[0];\n\
                {change}\n\
                console.println(\"{{w}} {{xs.len}}\");\n\
            }}\n"
        );
        let printed = print(&checked(&src));
        assert!(
            body_of(&printed, "main").contains("retain _"),
            "{change}\n{printed}"
        );
        let (out, code) = ran(&src);
        assert!(out.contains("abc "), "{change}: {out}");
        assert_eq!(code, 0, "{change}");
    }
}

#[test]
fn a_copy_written_later_or_lent_holds_its_own() {
    for change in ["w = w + \"!\";", "shout(mut w);"] {
        let src = format!(
            "struct Line {{ words: string[] }}\n\
            fun shout(mut s: string) {{ s = s + \"!\"; }}\n\
            fun first(l: Line): string {{\n\
                let mut w = l.words[0];\n\
                {change}\n\
                w\n\
            }}\n\
            fun main(console: Console) {{\n\
                console.println(first(Line {{ words: [\"hi\" + \"\"] }}));\n\
            }}\n"
        );
        let printed = print(&checked(&src));
        assert!(
            body_of(&printed, "first.$own").contains("retain _1.words"),
            "{change}\n{printed}"
        );
        let (out, code) = ran(&src);
        assert!(out.starts_with("hi"), "{change}: {out}");
        assert_eq!(code, 0, "{change}");
    }
}

#[test]
fn a_copy_from_the_closure_s_own_captures_borrows() {
    let src = "fun main(console: Console) {\n\
            let name = \"ada\" + \"\";\n\
            let greet = fun() {\n\
                let n = name;\n\
                console.println(\"hi {n}\");\n\
            };\n\
            greet();\n\
            greet();\n\
        }\n";
    let printed = print(&checked(src));
    // The caller holds the environment for the whole call, and nothing
    // writes a capture.
    let closure = body_of(&printed, "main.0");
    assert!(!closure.contains("retain _"), "{closure}");
    assert_eq!(ran(src), ("hi ada\nhi ada\n".into(), 0));
}

#[test]
fn a_source_changed_only_after_the_copy_is_done_lends_it() {
    let src = "fun main(console: Console) {\n\
            let mut xs = [\"abc\" + \"\", \"de\" + \"\"];\n\
            let w = xs[0];\n\
            let n = w.len;\n\
            xs[0] = \"new\" + \"\";\n\
            console.println(\"{n} {xs.debug()}\");\n\
        }\n";
    let printed = print(&checked(src));
    let main = body_of(&printed, "main");
    assert!(!main.contains("retain"), "{main}");
    assert_eq!(ran(src), ("3 [\"new\", \"de\"]\n".into(), 0));
}

#[test]
fn a_copy_never_keeps_its_source_alive_longer() {
    // The tuple holds the receiving end: kept while `held` is read, the
    // channel would not be closed.
    let src = "fun main(console: Console) {\n\
            let (held, _) = Chan<string>.new(1);\n\
            held.send(\"dropped\" + \"\");\n\
            console.println(held.try_send(\"kept\" + \"\").debug());\n\
        }\n";
    checked(src);
    assert_eq!(ran(src), ("Closed(\"kept\")\n".into(), 0));
}

#[test]
fn the_run_counts_only_the_words_kept() {
    // `w` is read three times and kept twice: only keeping retains, and
    // the answer's `show` gives it back as itself, a third. What is
    // released is the word `best` lets go of, the words, the answer and
    // the `Display` box printing it: a constant string is no object.
    let src = format!(
        "{LONGEST}fun main(console: Console) {{\n\
            let l = Line {{ words: [\"a\" + \"\", \"abc\" + \"\", \"ab\" + \"\"] }};\n\
            console.println(longest(l));\n\
        }}\n"
    );
    let program = checked(&src);
    let tally = std::rc::Rc::new(std::cell::Cell::new(Counts::default()));
    let input = Input {
        tally: Some(tally.clone()),
        ..Input::default()
    };
    let mut out = Vec::new();
    assert_eq!(run(&program, &mut out, input), Ok(0));
    assert_eq!(out, b"abc\n");
    assert_eq!(
        tally.get(),
        Counts {
            retains: 3,
            releases: 4
        }
    );
}
