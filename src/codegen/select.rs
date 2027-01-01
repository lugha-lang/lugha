//! `select` in codegen: it fills a table of `LughaCase { chan, kind, data,
//! ok }` on the stack, one per `recv`/`send` arm, and
//! `lugha_rt_task_select` says which arm to run: its case index, -1 for
//! `default`, -2 for `after`.

use inkwell::IntPredicate;
use inkwell::types::{BasicTypeEnum, StructType};
use inkwell::values::{BasicValueEnum, IntValue, PointerValue};

use super::lower::{Lowerer, POSITIONED};
use crate::check::Type;

/// The case table on the stack and its type.
pub(super) type Table<'ctx> = (PointerValue<'ctx>, StructType<'ctx>);

impl<'ctx> Lowerer<'ctx> {
    /// The `switch` on the runtime's answer, and each arm's body.
    /// The runtime's choice among the `waits` cases of `table`, waiting at
    /// most `timeout` milliseconds (`-1`: no `after`), or none with a
    /// `default`: a case's index, `-1` for `default`, `-2` for `after`.
    pub(super) fn select_call(
        &mut self,
        table: PointerValue<'ctx>,
        (waits, timeout, has_default): (usize, IntValue<'ctx>, bool),
        at: usize,
    ) -> IntValue<'ctx> {
        let i64_type = self.context.i64_type();
        let first = self
            .builder
            .build_pointer_cast(table, self.context.ptr_type(Default::default()), "cases")
            .expect(POSITIONED);
        let mut values: Vec<BasicValueEnum<'ctx>> = vec![
            first.into(),
            i64_type.const_int(waits as u64, false).into(),
            timeout.into(),
            self.context
                .i32_type()
                .const_int(u64::from(has_default), false)
                .into(),
        ];
        values.extend(self.location(at));
        self.call_runtime("lugha_rt_task_select", &values, true)
            .into_int_value()
    }

    /// Case `index` of `table`: `chan`, `kind` (0 to receive, 1 to send)
    /// and the element slot `data`, not yet done.
    pub(super) fn fill_case(
        &mut self,
        table: Table<'ctx>,
        index: usize,
        (chan, kind, data): (BasicValueEnum<'ctx>, u64, PointerValue<'ctx>),
    ) {
        let i64_type = self.context.i64_type();
        let case_type = self.case_type();
        let at = self.case_at(table, index);
        let fields: [BasicValueEnum<'ctx>; 4] = [
            chan,
            i64_type.const_int(kind, false).into(),
            data.into(),
            self.context.i32_type().const_zero().into(),
        ];
        for (i, value) in (0u32..).zip(fields) {
            let field = self
                .builder
                .build_struct_gep(case_type, at, i, "case.field")
                .expect("a case has four fields");
            self.builder.build_store(field, value).expect(POSITIONED);
        }
    }

    /// A sending case's value at `data`, released unless the case
    /// `answer` is the one `chosen`: the runtime took it only then.
    pub(super) fn release_unsent(
        &mut self,
        chosen: IntValue<'ctx>,
        answer: i64,
        data: PointerValue<'ctx>,
        element: &Type,
    ) {
        let i64_type = self.context.i64_type();
        let (unsent, next) = (self.append("select.unsent"), self.append("select.next"));
        let here = i64_type.const_int(answer as u64, true);
        let other = self
            .builder
            .build_int_compare(IntPredicate::NE, chosen, here, "unsent")
            .expect(POSITIONED);
        self.builder
            .build_conditional_branch(other, unsent, next)
            .expect(POSITIONED);
        self.builder.position_at_end(unsent);
        let value = self.load_element(data, element);
        self.rc_release(value, element);
        self.branch(next);
        self.builder.position_at_end(next);
    }

    /// Whether case `index` received a value rather than a close.
    pub(super) fn case_ok(&mut self, table: Table<'ctx>, index: i64) -> IntValue<'ctx> {
        let at = self.case_at(table, usize::try_from(index).expect("a case index"));
        let field = self
            .builder
            .build_struct_gep(self.case_type(), at, 3, "case.ok")
            .expect("a case has four fields");
        let ok = self
            .builder
            .build_load(self.context.i32_type(), field, "ok")
            .expect(POSITIONED);
        self.nonzero(ok)
    }

    pub(super) fn case_at(
        &self,
        (table, table_type): Table<'ctx>,
        index: usize,
    ) -> PointerValue<'ctx> {
        let index = u32::try_from(index).expect("arms fit in u32");
        self.builder
            .build_struct_gep(table_type, table, index, "case")
            .expect("a table has a case per arm")
    }

    /// The case table: a struct of `count` cases (at least one).
    pub(super) fn case_table_type(&self, count: usize) -> StructType<'ctx> {
        let case: BasicTypeEnum = self.case_type().into();
        self.context.struct_type(&vec![case; count.max(1)], false)
    }

    /// `{ ptr chan, i64 kind, ptr data, i32 ok }`, C's `LughaCase`.
    pub(super) fn case_type(&self) -> StructType<'ctx> {
        let ptr = self.context.ptr_type(Default::default());
        let fields = [
            ptr.into(),
            self.context.i64_type().into(),
            ptr.into(),
            self.context.i32_type().into(),
        ];
        self.context.struct_type(&fields, false)
    }
}
