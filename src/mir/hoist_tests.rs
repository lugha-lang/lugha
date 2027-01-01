use super::hoists;
use crate::mir::test_util::bodies;
use crate::mir::{Block, Body, Const, Operand, Place, Terminator, Ty};

/// `fun main`'s body in `src`, lowered.
fn main_of(src: &str) -> Body {
    let program = bodies(src);
    (program.bodies.iter().find(|b| b.name == "main"))
        .expect("a main")
        .clone()
}

/// The arrays `main`'s loops own once, as the names they were written
/// with: only locals, whose types the body says.
fn hoisted(body: &Body) -> Vec<String> {
    let is_array = |p: &Place| {
        p.projection.is_empty() && matches!(body.locals[p.local.0 as usize].ty, Ty::Array(_))
    };
    (hoists(body, is_array).iter())
        .map(|h| {
            let decl = &body.locals[h.place.local.0 as usize];
            decl.name.clone().unwrap_or_default()
        })
        .collect()
}

/// `main` running `body` in a loop over `xs`, with helpers it may call.
fn looping(body: &str) -> String {
    format!(
        "struct B {{ x: i64 }}\n\
         fun keep(xs: i64[]): i64 = xs.len;\n\
         fun bump(mut n: i64) {{ n += 1; }}\n\
         fun main(console: Console) {{\n\
         let mut xs = [1, 2, 3];\n\
         let mut bs = [B {{ x: 1 }}];\n\
         for i in 0..3 {{ {body} }}\n\
         console.println(xs[0] + bs[0].x);\n}}\n"
    )
}

#[test]
fn an_array_written_through_in_a_loop_is_owned_once_before_it() {
    let body = main_of(&looping("xs[i] = i; bs[0].x += xs[i];"));
    assert_eq!(hoisted(&body), ["xs", "bs"]);
    let h = &hoists(&body, |p| p.projection.is_empty())[0];
    // Entered by a `goto` to the loop's head, from outside it.
    let Terminator::Goto(head) = body.blocks[h.before.0 as usize].terminator else {
        panic!("{:?}", body.blocks[h.before.0 as usize].terminator)
    };
    assert!(h.blocks.contains(&head) && !h.blocks.contains(&h.before));
}

#[test]
fn an_element_lent_its_length_and_a_push_or_pop_keep_it_owned() {
    let body = main_of(&looping(
        "xs[i] = xs.len; bump(mut xs[0]); xs.push(4); let _ = xs.pop();",
    ));
    assert_eq!(hoisted(&body), ["xs"]);
}

#[test]
fn an_array_shared_in_the_loop_is_tested_at_each_write() {
    for sharing in [
        "xs[i] = i; let c = xs; xs[0] = c[1];",
        "xs[i] = keep(xs);",
        "xs[i] = i; xs = [i];",
        "xs[i] = i; let f = fun(): i64 = xs[0]; xs[1] = f();",
    ] {
        let body = main_of(&looping(sharing));
        assert_eq!(hoisted(&body), Vec::<String>::new(), "{sharing}");
    }
}

#[test]
fn a_loop_entered_from_two_blocks_owns_nothing() {
    let mut body = main_of(&looping("xs[i] = i;"));
    let h = hoists(&body, |p| p.projection.is_empty())[0].clone();
    let Terminator::Goto(head) = body.blocks[h.before.0 as usize].terminator else {
        panic!("entered by a goto")
    };
    // A second way in, beside the first.
    let side = crate::mir::BlockId(body.blocks.len() as u32);
    body.blocks.push(Block {
        statements: Vec::new(),
        terminator: Terminator::Goto(head),
        unwind: None,
    });
    body.blocks[h.before.0 as usize].terminator = Terminator::Branch {
        cond: Operand::Const(Const::Bool(true)),
        then: head,
        else_: side,
    };
    assert_eq!(hoisted(&body), Vec::<String>::new());
}

/// `main` writing rows of `grid` in a loop over `j` inside one over `i`,
/// running `body` in the inner loop.
fn rows(body: &str) -> String {
    format!(
        "fun main(console: Console) {{\n\
         let mut grid = [[0; 3]; 3];\n\
         for i in 0..3 {{ for j in 0..3 {{ {body} }} }}\n\
         console.println(grid[0][0]);\n}}\n"
    )
}

/// How many arrays `main`'s loops own once that sit inside another array.
fn rows_hoisted(body: &Body) -> usize {
    let is_array = |p: &Place| {
        let mut ty = &body.locals[p.local.0 as usize].ty;
        for step in &p.projection {
            match (step, ty) {
                (crate::mir::Projection::Index(..), Ty::Array(element)) => ty = element,
                _ => return false,
            }
        }
        matches!(ty, Ty::Array(_))
    };
    (hoists(body, is_array).iter())
        .filter(|h| !h.place.projection.is_empty())
        .count()
}

#[test]
fn a_row_written_at_an_index_the_loop_keeps_is_owned_once_before_it() {
    let body = main_of(&rows("grid[i][j] += i + j;"));
    assert_eq!(rows_hoisted(&body), 1);
}

#[test]
fn a_row_at_a_changing_index_or_copied_through_another_is_tested_at_each_write() {
    for sharing in [
        // The row changes with each step of the loop.
        "grid[j][i] = j;",
        // Another index may name the same row, copied whole.
        "grid[i][j] = j; let r = grid[j]; grid[i][0] = r[0];",
        // The rows' array itself shared.
        "grid[i][j] = j; let g = grid; grid[i][0] = g[0][0];",
    ] {
        let body = main_of(&rows(sharing));
        assert_eq!(rows_hoisted(&body), 0, "{sharing}");
    }
}
