//! Channels in codegen. A `Sender<T>` (or `RingSender<T>`) is a pointer to
//! the runtime's channel; a `Receiver<T>` is a pointer to its receiving
//! end, whose one field is the channel, so receiving loads the channel
//! first. Values cross it as `T` in element layout, copied here (a copy
//! site) and moved byte for byte by the runtime. `select` is
//! `codegen::select`.

use inkwell::IntPredicate;
use inkwell::types::BasicTypeEnum;
use inkwell::values::{BasicValueEnum, IntValue, PointerValue, ValueKind};

use super::body::Emitter;
use super::lower::{Lowerer, POSITIONED};
use super::rc::RcOp;
use super::value::llvm_type;
use crate::check::Type;
use crate::mir::{Arm, Op, Operand};

impl<'ctx> Lowerer<'ctx> {
    /// A channel of `element`, a ring's when `ring`, of capacity `cap`
    /// (unbounded without one), made at source offset `at`: the pair
    /// `pair`, the channel and its receiving end.
    pub(super) fn chan_new_with(
        &mut self,
        pair: &Type,
        element: &Type,
        (ring, cap): (bool, Option<BasicValueEnum<'ctx>>),
        at: usize,
    ) -> BasicValueEnum<'ctx> {
        let element = element.clone();
        let i64_type = self.context.i64_type();
        let size = i64_type.const_int(self.element_size(&element).max(1), false);
        let (function, mut values) = match cap {
            Some(cap) if ring => ("lugha_rt_ring_new", vec![cap, size.into()]),
            Some(cap) => ("lugha_rt_chan_new", vec![cap, size.into()]),
            None => ("lugha_rt_chan_unbounded", vec![size.into()]),
        };
        values.extend(self.location(at));
        let chan = self.call_runtime(function, &values, true);
        // The channel releases what it buffers.
        let ptr = self.context.ptr_type(Default::default());
        let visit = match self.rc_box_drop(&element) {
            Some(f) => f.as_global_value().as_pointer_value(),
            None => ptr.const_null(),
        };
        self.call_runtime("lugha_rt_rc_chan_setup", &[chan, visit.into()], false);
        // The receiving end holds the channel too.
        let end = self.call_runtime("lugha_rt_chan_end", &[chan], true);
        let shell = llvm_type(self.context, pair).into_struct_type().get_undef();
        let pair = self
            .builder
            .build_insert_value(shell, chan, 0, "ends")
            .expect("a pair has 2 fields");
        let pair = self
            .builder
            .build_insert_value(pair, end, 1, "ends")
            .expect("a pair has 2 fields");
        pair.into_struct_value().into()
    }

    /// The channel behind the receiving end `end`, its one field.
    pub(super) fn receiving_chan(&self, end: BasicValueEnum<'ctx>) -> BasicValueEnum<'ctx> {
        let ptr = self.context.ptr_type(Default::default());
        self.builder
            .build_load(ptr, end.into_pointer_value(), "chan")
            .expect(POSITIONED)
    }

    /// `recv` on the channel `chan` carrying `element`, at source offset
    /// `at`: `Some` value, or `None` once it is closed and empty.
    pub(super) fn chan_receive(
        &mut self,
        chan: BasicValueEnum<'ctx>,
        element: &Type,
        at: usize,
    ) -> BasicValueEnum<'ctx> {
        let data = self.element_slot(element);
        let mut values = vec![chan, data.into()];
        values.extend(self.location(at));
        let flag = self.call_runtime("lugha_rt_chan_recv", &values, true);
        let got = self.nonzero(flag);
        self.received(got, data, element)
    }

    /// The runtime's answer `how` (0, 1 or 2) as the value of that rank.
    pub(super) fn three_way(
        &mut self,
        how: BasicValueEnum<'ctx>,
        zero: BasicValueEnum<'ctx>,
        one: BasicValueEnum<'ctx>,
        two: BasicValueEnum<'ctx>,
    ) -> BasicValueEnum<'ctx> {
        let how = how.into_int_value();
        let is = |this: &mut Self, n: u64| {
            this.builder
                .build_int_compare(
                    IntPredicate::EQ,
                    how,
                    how.get_type().const_int(n, false),
                    "is",
                )
                .expect(POSITIONED)
        };
        let is_one = is(self, 1);
        let is_zero = is(self, 0);
        let rest = self.choose(is_one, one, two);
        self.choose(is_zero, zero, rest)
    }

    /// `Some(value at data)` when `got`, else `None`.
    pub(super) fn received(
        &mut self,
        got: IntValue<'ctx>,
        data: PointerValue<'ctx>,
        element: &Type,
    ) -> BasicValueEnum<'ctx> {
        let option = Type::Option(Box::new(element.clone()));
        let value = self.load_element(data, element);
        let some = self.construct_values(&option, "Some", vec![value]);
        let none = self.construct_values(&option, "None", Vec::new());
        self.choose(got, some, none)
    }

    /// A stack slot for one `element` in element layout.
    pub(super) fn element_slot(&self, element: &Type) -> PointerValue<'ctx> {
        self.raw_alloca(self.storage_type(element), "elem")
    }

    /// An alloca of `ty` at the top of the entry block.
    pub(super) fn raw_alloca(&self, ty: BasicTypeEnum<'ctx>, name: &str) -> PointerValue<'ctx> {
        let function = self.function.expect("inside a function");
        let entry = function
            .get_first_basic_block()
            .expect("functions start with an entry block");
        let builder = self.context.create_builder();
        match entry.get_first_instruction() {
            Some(first) => builder.position_before(&first),
            None => builder.position_at_end(entry),
        }
        builder.build_alloca(ty, name).expect(POSITIONED)
    }

    pub(super) fn nonzero(&self, flag: BasicValueEnum<'ctx>) -> IntValue<'ctx> {
        let flag = flag.into_int_value();
        self.builder
            .build_int_compare(IntPredicate::NE, flag, flag.get_type().const_zero(), "got")
            .expect(POSITIONED)
    }

    /// `file, line, col` of source offset `at`, for the runtime's panics.
    pub(super) fn location(&mut self, at: usize) -> [BasicValueEnum<'ctx>; 3] {
        let file = self.file_name(at);
        let (line, col) = self.source.line_col(at);
        let i64_type = self.context.i64_type();
        [
            file.into(),
            i64_type.const_int(line as u64, false).into(),
            i64_type.const_int(col as u64, false).into(),
        ]
    }

    /// Calls the runtime function `name` with `values`, declared from them;
    /// its result when `returns` (a pointer for a channel or its end, else an
    /// integer of the C function's width).
    pub(super) fn call_runtime(
        &mut self,
        name: &str,
        values: &[BasicValueEnum<'ctx>],
        returns: bool,
    ) -> BasicValueEnum<'ctx> {
        let function = match self.module.get_function(name) {
            Some(function) => function,
            None => {
                let params: Vec<_> = values.iter().map(|v| v.get_type().into()).collect();
                let fn_type = match (returns, name) {
                    (false, _) => self.context.void_type().fn_type(&params, false),
                    (
                        true,
                        "lugha_rt_chan_new"
                        | "lugha_rt_chan_unbounded"
                        | "lugha_rt_ring_new"
                        | "lugha_rt_chan_end"
                        | "lugha_rt_rc_cell_alloc",
                    ) => self
                        .context
                        .ptr_type(Default::default())
                        .fn_type(&params, false),
                    (true, "lugha_rt_task_select") => {
                        self.context.i64_type().fn_type(&params, false)
                    }
                    (true, _) => self.context.i32_type().fn_type(&params, false),
                };
                self.module.add_function(name, fn_type, None)
            }
        };
        let args: Vec<_> = values.iter().map(|v| (*v).into()).collect();
        let site = self
            .builder
            .build_call(function, &args, "rt")
            .expect(POSITIONED);
        match site.try_as_basic_value() {
            ValueKind::Basic(value) => value,
            // A void call's value is never used.
            ValueKind::Instruction(_) => self.context.i32_type().const_zero().into(),
        }
    }
}

// Channels and `select` from the MIR, through codegen's own helpers: a
// value crosses a channel in element layout, in a slot of the frame,
// which the runtime copies byte for byte; `select` fills codegen's case
// table. The MIR's operations borrow what they are given, so a value the
// channel keeps is held first, and marked shared as it goes to another
// task.

impl<'ctx> Emitter<'_, 'ctx> {
    /// A channel's operation, or `select`, on `args`, written at source
    /// offset `at`, giving its value (if any) of type `dest`.
    pub(super) fn chan_op(
        &mut self,
        op: &Op,
        args: &[Operand],
        dest: &Type,
        at: usize,
    ) -> Option<BasicValueEnum<'ctx>> {
        match op {
            Op::ChanNew | Op::ChanUnbounded | Op::RingNew => {
                let Some([Type::Chan(_, element), _]) = crate::check::tuple_elements(dest) else {
                    unreachable!("a new channel gives its two ends")
                };
                let element = (**element).clone();
                let cap = args.first().map(|cap| self.operand(cap));
                let ring = *op == Op::RingNew;
                Some(self.l.chan_new_with(dest, &element, (ring, cap), at))
            }
            Op::Send => {
                let (chan, data, _) = self.sent(&args[0], &args[1]);
                let mut values = vec![chan, data.into()];
                values.extend(self.l.location(at));
                self.l.call_runtime("lugha_rt_chan_send", &values, false);
                None
            }
            Op::TrySend { ring } => {
                let (chan, data, element) = self.sent(&args[0], &args[1]);
                // A ring's writing end never locks, allocates or waits.
                let function = match ring {
                    true => "lugha_rt_ring_try_send",
                    false => "lugha_rt_chan_try_send",
                };
                let how = self.l.call_runtime(function, &[chan, data.into()], true);
                // Not sent: the value is still the slot's, and comes back.
                let value = self.l.load_element(data, &element);
                let full = self.l.construct_values(dest, "Full", vec![value]);
                let closed = self.l.construct_values(dest, "Closed", vec![value]);
                let sent = self.l.construct_values(dest, "Sent", Vec::new());
                Some(self.l.three_way(how, sent, full, closed))
            }
            Op::Recv => {
                let (chan, element) = self.receiving(&args[0]);
                Some(self.l.chan_receive(chan, &element, at))
            }
            Op::TryRecv => {
                let (chan, element) = self.receiving(&args[0]);
                let data = self.l.element_slot(&element);
                let how =
                    (self.l).call_runtime("lugha_rt_chan_try_recv", &[chan, data.into()], true);
                let value = self.l.load_element(data, &element);
                let ready = self.l.construct_values(dest, "Ready", vec![value]);
                let empty = self.l.construct_values(dest, "Empty", Vec::new());
                let closed = self.l.construct_values(dest, "Closed", Vec::new());
                Some(self.l.three_way(how, empty, ready, closed))
            }
            Op::Close => {
                let mut values = vec![self.operand(&args[0])];
                values.extend(self.l.location(at));
                self.l.call_runtime("lugha_rt_chan_close", &values, false);
                None
            }
            Op::Select {
                arms,
                after,
                default,
            } => Some(self.select(arms, (*after, *default), args, at)),
            Op::Received { arm } => Some(self.received(*arm, dest)),
            _ => unreachable!("only channels' operations come here"),
        }
    }

    /// The channel `end` sends on, and a slot holding `value` (held, and
    /// marked shared) in element layout, and its type.
    fn sent(
        &mut self,
        end: &Operand,
        value: &Operand,
    ) -> (BasicValueEnum<'ctx>, PointerValue<'ctx>, Type) {
        let element = self.element(end);
        let chan = self.operand(end);
        let value = self.operand(value);
        self.l.rc_value(value, &element, RcOp::Retain);
        self.l.rc_mark(value, &element);
        let data = self.l.element_slot(&element);
        self.l.store_element(data, &element, value);
        (chan, data, element)
    }

    /// The channel behind the receiving end `end`, and what it carries.
    fn receiving(&mut self, end: &Operand) -> (BasicValueEnum<'ctx>, Type) {
        let element = self.element(end);
        let end = self.operand(end);
        (self.l.receiving_chan(end), element)
    }

    /// What the channel end `end` carries.
    fn element(&mut self, end: &Operand) -> Type {
        match self.operand_type(end) {
            Type::Chan(_, element) => *element,
            other => unreachable!("a channel's operation on a {other}"),
        }
    }

    /// `select`: a case per channel arm, in `args` as `arms` order them
    /// (a send's value after its channel), then `after`'s milliseconds.
    /// The case table's address is kept for the arms' `received`.
    fn select(
        &mut self,
        arms: &[Arm],
        (after, default): (bool, bool),
        args: &[Operand],
        at: usize,
    ) -> BasicValueEnum<'ctx> {
        let table_type = self.l.case_table_type(arms.len());
        let table = self.l.raw_alloca(table_type.into(), "cases");
        let mut next = args.iter();
        let mut sends = Vec::new();
        for (index, arm) in arms.iter().enumerate() {
            let end = next.next().expect("a channel per arm");
            let case = match arm {
                Arm::Recv => {
                    let (chan, element) = self.receiving(end);
                    (chan, 0, self.l.element_slot(&element))
                }
                Arm::Send => {
                    let value = next.next().expect("a send arm's value");
                    let (chan, data, element) = self.sent(end, value);
                    sends.push((index, data, element));
                    (chan, 1, data)
                }
            };
            self.l.fill_case((table, table_type), index, case);
        }
        let i64_type = self.l.context.i64_type();
        let timeout = match after {
            true => self
                .operand(next.next().expect("`after`'s milliseconds"))
                .into_int_value(),
            false => i64_type.const_int(-1i64 as u64, true),
        };
        let chosen = self
            .l
            .select_call(table, (arms.len(), timeout, default), at);
        for (index, data, element) in sends {
            let index = i64::try_from(index).expect("arms fit in i64");
            self.l.release_unsent(chosen, index, data, &element);
        }
        let selection = self.selection();
        (self.l.builder)
            .build_store(selection, table)
            .expect(POSITIONED);
        chosen.into()
    }

    /// What the channel arm `arm` of the `select` that just ran received:
    /// `Some(value)`, or `None` when its channel was closed.
    fn received(&mut self, arm: usize, dest: &Type) -> BasicValueEnum<'ctx> {
        let Type::Option(element) = dest else {
            unreachable!("a receiving arm gets an `Option`")
        };
        let ptr = self.l.context.ptr_type(Default::default());
        let selection = self.selection();
        let table = (self.l.builder)
            .build_load(ptr, selection, "cases")
            .expect(POSITIONED)
            .into_pointer_value();
        let table = (table, self.l.case_table_type(arm + 1));
        let index = i64::try_from(arm).expect("arms fit in i64");
        let ok = self.l.case_ok(table, index);
        let case = self.l.case_at(table, arm);
        let data = (self.l.builder)
            .build_struct_gep(self.l.case_type(), case, 2, "case.data")
            .expect("a case has four fields");
        let data = (self.l.builder)
            .build_load(ptr, data, "data")
            .expect(POSITIONED)
            .into_pointer_value();
        self.l.received(ok, data, element)
    }

    /// The function's slot for the case table of the `select` that ran
    /// last: an arm's `received` comes before any `select` in its body.
    fn selection(&mut self) -> PointerValue<'ctx> {
        if let Some(slot) = self.selection {
            return slot;
        }
        let ptr = self.l.context.ptr_type(Default::default());
        let slot = self.l.raw_alloca(ptr.into(), "select.cases");
        self.selection = Some(slot);
        slot
    }

    /// Whether `a` and `b` are the same channel end, actor or `Ref`.
    pub(super) fn same(&mut self, a: &Operand, b: &Operand) -> BasicValueEnum<'ctx> {
        let (a, b) = (self.operand(a), self.operand(b));
        (self.l.builder)
            .build_int_compare(
                inkwell::IntPredicate::EQ,
                a.into_pointer_value(),
                b.into_pointer_value(),
                "same",
            )
            .expect(POSITIONED)
            .into()
    }
}

/// Whether `op` is a channel's, or `select`'s.
pub(super) fn is_chan_op(op: &Op) -> bool {
    matches!(
        op,
        Op::ChanNew
            | Op::ChanUnbounded
            | Op::RingNew
            | Op::Send
            | Op::TrySend { .. }
            | Op::Recv
            | Op::TryRecv
            | Op::Close
            | Op::Select { .. }
            | Op::Received { .. }
    )
}

#[cfg(test)]
mod tests {
    use crate::codegen::test_util::ir;

    #[test]
    fn a_new_channel_hands_out_its_receiving_end() {
        let ir = ir("fun main() { let (tx, rx) = Chan<i64>.new(1); tx.send(1); }");
        assert!(ir.contains("call ptr @lugha_rt_chan_end(ptr"), "{ir}");
        let ring =
            super::tests::ir("fun main() { let (tx, rx) = Ring<i64>.new(1); tx.try_send(1); }");
        assert!(ring.contains("call ptr @lugha_rt_chan_end(ptr"), "{ring}");
    }

    #[test]
    fn a_receive_loads_the_channel_from_the_end() {
        let ir = ir("fun main() {
                let (tx, rx) = Chan<i64>.new(1);
                tx.send(1);
                let v = rx.recv();
                let w = rx.try_recv();
                for x of rx { }
                select { y = rx.recv() => {}, default => {} }
            }");
        // Each receive's channel is loaded from the end, itself loaded from
        // the variable: two loads, not one.
        let def = |name: &str| {
            ir.lines()
                .find(|l| l.trim_start().starts_with(&format!("{name} = ")))
                .unwrap_or_else(|| panic!("{name} is defined: {ir}"))
                .to_string()
        };
        let loaded_from = |line: &str| {
            let (_, rest) = line.split_once("= load ptr, ptr ")?;
            rest.split(',').next().map(str::to_string)
        };
        let receives: Vec<_> = ir
            .lines()
            .filter(|l| {
                l.contains("call i32 @lugha_rt_chan_recv(")
                    || l.contains("call i32 @lugha_rt_chan_try_recv(")
            })
            .collect();
        assert_eq!(receives.len(), 3, "{ir}");
        for call in receives {
            let (_, args) = call.split_once("(ptr ").expect("a call with arguments");
            let chan = args.split(',').next().expect("a first argument");
            let end = loaded_from(&def(chan)).unwrap_or_else(|| panic!("{call}: {ir}"));
            assert!(loaded_from(&def(&end)).is_some(), "{call}: {ir}");
        }
        assert!(ir.contains("@lugha_rt_task_select("), "{ir}");
    }
}
