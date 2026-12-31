//! The offsets the lowering gives each operation that may panic: an
//! operator's, an index's `[`, a negation's, a repeat's and a method's
//! name, as compiled code names them.

use crate::mir::test_util::bodies;
use crate::mir::{Operand, Place, Projection, Rvalue, Statement};

const SRC: &str = "fun main(console: Console) {
    let mut xs = [[1]];
    let i = 0;
    xs[i][i] += 1;
    console.println(-xs[0][0]);
    console.println(\"ab\".slice(0, [0; 1].len));
    console.println(2.5.round<i64>());
}
";

/// The offsets the places in `place` carry.
fn in_place(place: &Place, out: &mut Vec<usize>) {
    for step in &place.projection {
        if let Projection::Index(_, at, _) = step {
            out.push(*at);
        }
    }
}

/// The offsets `rvalue` and the places it reads carry.
fn in_rvalue(rvalue: &Rvalue, out: &mut Vec<usize>) {
    let operand = |o: &Operand, out: &mut Vec<usize>| {
        if let Operand::Place(p) = o {
            in_place(p, out);
        }
    };
    match rvalue {
        Rvalue::Use(a) => operand(a, out),
        Rvalue::Binary(_, _, a, b, at) | Rvalue::Repeat(a, b, at) => {
            operand(a, out);
            operand(b, out);
            out.push(*at);
        }
        Rvalue::Unary(_, _, a, at) => {
            operand(a, out);
            out.push(*at);
        }
        Rvalue::Number(_, _, _, at) | Rvalue::Slice(_, _, _, at) => out.push(*at),
        _ => {}
    }
}

#[test]
fn each_operation_that_may_panic_carries_its_own_offset() {
    let program = bodies(SRC);
    let main = program.iter().find(|b| b.name == "main").expect("main");
    let mut offsets = Vec::new();
    for block in &main.blocks {
        for statement in &block.statements {
            if let Statement::Assign(place, rvalue) = statement {
                in_place(place, &mut offsets);
                in_rvalue(rvalue, &mut offsets);
            }
        }
    }
    let line = |n: usize| SRC.lines().take(n - 1).map(|l| l.len() + 1).sum::<usize>();
    let col = |n: usize, text: &str, nth: usize| {
        let row = SRC.lines().nth(n - 1).expect("the line");
        let at = row.match_indices(text).nth(nth).expect(text).0;
        line(n) + at
    };
    for (at, what) in [
        (col(4, "[", 0), "the first `[` of `xs[i][i]`"),
        (col(4, "[", 1), "the second `[` of `xs[i][i]`"),
        (col(4, "+=", 0), "`+=`"),
        (col(5, "-", 0), "the negation"),
        (col(5, "[", 1), "the second `[` of `xs[0][0]`"),
        (col(6, "slice", 0), "`slice`"),
        (col(6, "[0; 1]", 0), "the repeat"),
        (col(7, "round", 0), "`round`"),
    ] {
        assert!(offsets.contains(&at), "{what} at {at} in {offsets:?}");
    }
}
