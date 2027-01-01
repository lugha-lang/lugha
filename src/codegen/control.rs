//! Blocks, `if`, `while`, `for` over ranges, `break` and `continue`.
//!
//! After any terminator (`br` for `break`/`continue`, `ret`) lowering
//! continues in a fresh block with no predecessors, so whatever follows still
//! produces valid IR. A branch that never finishes ends in `unreachable` and
//! adds no phi edge.

use inkwell::basic_block::BasicBlock;

use super::lower::{Lowerer, POSITIONED};

impl<'ctx> Lowerer<'ctx> {
    pub(super) fn append(&self, name: &str) -> BasicBlock<'ctx> {
        let function = self
            .function
            .expect("blocks are appended inside a function");
        self.context.append_basic_block(function, name)
    }

    pub(super) fn branch(&self, to: BasicBlock<'ctx>) {
        self.builder
            .build_unconditional_branch(to)
            .expect(POSITIONED);
    }
}

#[cfg(test)]
mod tests {
    use crate::codegen::test_util::ir;

    #[test]
    fn code_after_jumps_still_verifies() {
        // `ir` panics if the module fails verification.
        ir("fun main() { while true { break; let x = 1; } }");
        ir(
            "fun main(): i32 { let n: i32 = 3; let mut t: i32 = 0; for i in 0..n { if i == 1 { continue; } t += i; } t }",
        );
    }

    #[test]
    fn u8_ranges_compare_unsigned() {
        let ir = ir("fun main() { let n: u8 = 200; for i in 0..n { } }");
        assert!(ir.contains("icmp ult i8"), "{ir}");
    }
}
