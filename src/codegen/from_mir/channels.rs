//! Channels and `select` from the MIR, through codegen's own helpers: a
//! value crosses a channel in element layout, in a slot of the frame,
//! which the runtime copies byte for byte; `select` fills codegen's case
//! table. The MIR's operations borrow what they are given, so a value the
//! channel keeps is held first, and marked shared as it goes to another
//! task.

use inkwell::values::{BasicValueEnum, PointerValue};

use super::body::Emitter;
use crate::check::Type;
use crate::codegen::lower::POSITIONED;
use crate::codegen::rc::RcOp;
use crate::mir::{Arm, Op, Operand};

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
