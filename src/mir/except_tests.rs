//! `release … except`: a part's `retain` fused with the release of the
//! value it is in, counting nothing for a cell held by nothing else.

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

/// What `src` prints, its exit code and the counts of its run.
fn counted(src: &str) -> (String, i32, Counts) {
    let program = checked(src);
    let tally = std::rc::Rc::new(std::cell::Cell::new(Counts::default()));
    let input = Input {
        tally: Some(tally.clone()),
        ..Input::default()
    };
    let mut out = Vec::new();
    let code = run(&program, &mut out, input).unwrap_or_else(|e| panic!("{e:?}"));
    (String::from_utf8(out).expect("UTF-8"), code, tally.get())
}

const LIST: &str = "enum List { Nil, Cons(i64, List) }\n\
    fun build(n: i64): List {\n\
        let mut l = List.Nil;\n\
        for i in 0..n { l = List.Cons(i, l); }\n\
        l\n\
    }\n";

#[test]
fn walking_a_list_held_by_nothing_else_counts_no_retain() {
    let src = format!(
        "{LIST}fun main(console: Console) {{\n\
            let mut cur = build(100);\n\
            let mut total = 0;\n\
            let mut more = true;\n\
            while more {{\n\
                match cur {{\n\
                    .Cons(x, rest) => {{ total += x; cur = rest; }}\n\
                    .Nil => {{ more = false; }}\n\
                }}\n\
            }}\n\
            console.println(total);\n\
        }}\n"
    );
    let printed = print(&checked(&src));
    assert!(printed.contains("except _"), "{printed}");
    let retains_a_tail = (printed.split([';', ':', '\n']))
        .any(|s| s.trim().starts_with("retain") && s.contains(".Cons."));
    assert!(!retains_a_tail, "{printed}");
    let (out, code, counts) = counted(&src);
    assert_eq!((out.as_str(), code), ("4950\n", 0));
    // Every cell is freed once; nothing is retained.
    assert_eq!(counts.retains, 0);
    assert!(counts.releases >= 100, "{counts:?}");
}

#[test]
fn walking_a_list_held_elsewhere_retains_each_tail() {
    let src = format!(
        "{LIST}fun sum(list: List): i64 {{\n\
            let mut total = 0;\n\
            let mut rest = list;\n\
            while let .Cons(head, next) = rest {{\n\
                total += head;\n\
                rest = next;\n\
            }}\n\
            total\n\
        }}\n\
        fun main(console: Console) {{\n\
            let list = build(100);\n\
            console.println(sum(list));\n\
            console.println(sum(list));\n\
        }}\n"
    );
    let (out, code, counts) = counted(&src);
    assert_eq!((out.as_str(), code), ("4950\n4950\n", 0));
    // `main` still holds the list through the first walk, which retains
    // the 99 tails after the first cell and the first; the second walk is
    // handed the list, held by nothing else, and retains nothing.
    assert_eq!(counts.retains, 100, "{counts:?}");
}

#[test]
fn a_result_payload_taken_out_counts_no_retain() {
    let src = "fun parse(s: string): Result<string, string> {\n\
            if s.len > 2 { Ok(s + \"!\") } else { Err(s + \"?\") }\n\
        }\n\
        fun main(console: Console) {\n\
            match parse(\"abc\") {\n\
                .Ok(v) => console.println(v),\n\
                .Err(e) => console.println(e),\n\
            }\n\
            let r = parse(\"x\");\n\
            if let .Err(e) = r { console.println(e); }\n\
        }\n";
    let printed = print(&checked(src));
    assert!(!printed.contains("retain"), "{printed}");
    assert_eq!(ran(src), ("abc!\nx?\n".into(), 0));
}

#[test]
fn an_index_a_call_or_an_element_between_stops_the_fusion() {
    let src = "struct Row { cells: string[], name: string }\n\
        fun main(console: Console) {\n\
            let rows = [Row { cells: [\"a\" + \"\"], name: \"r\" + \"\" }];\n\
            let i = 0;\n\
            let c = rows[i].cells[i];\n\
            console.println(c);\n\
            console.println(rows[i].name);\n\
        }\n";
    let printed = print(&checked(src));
    assert!(!printed.contains("except"), "{printed}");
    assert_eq!(ran(src), ("a\nr\n".into(), 0));
}

#[test]
fn a_shared_cell_keeps_its_part_and_frees_nothing_early() {
    let src = format!(
        "{LIST}fun main(console: Console) {{\n\
            let keep = build(3);\n\
            let mut cur = keep;\n\
            let mut seen = 0;\n\
            while let .Cons(_, rest) = cur {{ seen += 1; cur = rest; }}\n\
            console.println(\"{{seen}} {{keep.debug()}}\");\n\
        }}\n"
    );
    assert_eq!(ran(&src), ("3 Cons(2, Cons(1, Cons(0, Nil)))\n".into(), 0));
}
