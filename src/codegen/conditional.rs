//! Conditional patterns in codegen: `if let`,
//! `while let` and `let … else` test one pattern with the arm chain's
//! `test`, jumping to the else branch, the loop's exit or the `else` block.
