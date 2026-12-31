//! Lowering data: struct, tuple and array literals, enum constructors,
//! fields, indexing, `.len`, and the places assignments write to.

use super::lower::{Lowerer, unsupported};
use super::lower_expr::Value;
use super::{Aggregate, IntTy, Operand, Place, Projection, Rvalue, Ty, Unsupported};
use crate::ast::{Expr, ExprKind, Ident, StructLiteral};
use crate::check::Type;

/// An index's type: `i64`.
const I64: IntTy = IntTy {
    bits: 64,
    signed: true,
};

impl Lowerer<'_> {
    /// Whether payload `slot` of enum or `Option` type `owner` leads back
    /// to `owner`, and so lives in a counted box, as compiled code keeps it.
    pub(super) fn boxed(&self, owner: &Type, slot: &Type) -> bool {
        crate::check::indirect_slot(owner, slot, &self.checked.structs, &self.checked.enums)
    }

    /// About how many bytes a value of `ty` takes in a frame.
    pub(super) fn bytes(&self, ty: &Ty) -> u64 {
        match ty {
            Ty::Struct(name) => self.checked.structs.get(name).map_or(8, |fields| {
                fields.iter().map(|(_, t)| checked_bytes(t, 0)).sum()
            }),
            Ty::Int(int) => u64::from(int.bits / 8),
            Ty::Char => 4,
            Ty::Float(super::FloatTy::F32) => 4,
            Ty::Float(super::FloatTy::F64) => 8,
            Ty::Bool => 1,
            Ty::Unit => 0,
            Ty::Str => 16,
            Ty::Array(_)
            | Ty::Env(_)
            | Ty::Task(_)
            | Ty::Actor(_)
            | Ty::Sender(_)
            | Ty::Receiver(_)
            | Ty::Ref(_)
            | Ty::Weak(_)
            | Ty::Resource
            | Ty::Handle(_)
            | Ty::Scope => 8,
            Ty::View(..) => 16,
            Ty::Enum(_) | Ty::Interface(_) => 16,
            Ty::Option(inner) => 8 + self.bytes(inner),
            // A code pointer and an environment.
            Ty::Fun(..) => 16,
        }
    }

    /// `T { f: v, … }` or `T { f: v, ..base }`: the written fields in
    /// order, then `base`, as compiled code evaluates them.
    pub fn struct_literal(&mut self, expr: &Expr, lit: &StructLiteral) -> Value {
        // `Map { "a": 1 }` and `Set { a, b }`: the `from_entries` or
        // `from_items` call the checker chose, which the parser wrote.
        if let Some(collection) = lit.collection.as_deref()
            && let Some(call) = [&collection.entries, &collection.items]
                .into_iter()
                .flatten()
                .find(|call| self.checked.collections.contains(&call.id))
        {
            return self.expr(call);
        }
        let ty = &self.checked_ty(expr);
        let fields = self.fields(ty, expr.span)?;
        // A union's literal writes its one field.
        if let ([(field, value)], None, Some((mark, _))) =
            (&lit.fields[..], &lit.base, fields.first())
            && mark == crate::check::UNION_MARK
        {
            return self.union_literal(expr, field, value);
        }
        let mut later: Vec<&Expr> = lit.fields.iter().map(|(_, e)| e).collect();
        later.extend(lit.base.as_deref());
        let mut written = Vec::new();
        for (i, (name, value)) in lit.fields.iter().enumerate() {
            let index = field_index(&fields, &name.name, name)?;
            let Some(op) = self.expr(value)? else {
                return Ok(None);
            };
            let op_ty = self.convert_value(&fields[index as usize].1, value.span)?;
            written.push((
                index,
                name.name.clone(),
                self.settle(op, &later[i + 1..], op_ty),
            ));
        }
        let mir_ty = self.value_ty(expr)?;
        if let Some(base) = &lit.base {
            let Some(start) = self.expr(base)? else {
                return Ok(None);
            };
            let result = self.local(mir_ty, None);
            self.assign_local(result, Rvalue::Use(start));
            for (index, name, op) in written {
                let place = Place::local(result).project(Projection::Field { index, name });
                self.assign(place, Rvalue::Use(op));
            }
            return Ok(Some(Operand::local(result)));
        }
        // A union's literal, or an empty collection's (`Map {}`).
        if written.len() != fields.len() {
            return Err(unsupported(
                &format!("a `{ty}` literal leaving out fields"),
                expr.span,
            ));
        }
        written.sort_by_key(|(index, _, _)| *index);
        let aggregate = Aggregate::Struct {
            name: ty.to_string(),
            fields: fields.iter().map(|(n, _)| n.clone()).collect(),
        };
        let ops = written.into_iter().map(|(_, _, op)| op).collect();
        Ok(Some(self.temp(mir_ty, Rvalue::Aggregate(aggregate, ops))))
    }

    /// `(a, b, …)`: a tuple is a struct whose fields are `0`, `1`, ….
    pub fn tuple(&mut self, expr: &Expr, items: &[Expr]) -> Value {
        // `()` is the unit value, not a tuple.
        if items.is_empty() {
            return Ok(Some(super::lower::unit()));
        }
        let ty = &self.checked_ty(expr);
        let fields = self.fields(ty, expr.span)?;
        let Some(ops) = self.operands(items)? else {
            return Ok(None);
        };
        let aggregate = Aggregate::Struct {
            name: ty.to_string(),
            fields: fields.iter().map(|(n, _)| n.clone()).collect(),
        };
        let mir_ty = self.value_ty(expr)?;
        Ok(Some(self.temp(mir_ty, Rvalue::Aggregate(aggregate, ops))))
    }

    /// `[a, b, …]`.
    pub fn array(&mut self, expr: &Expr, items: &[Expr]) -> Value {
        let Some(ops) = self.operands(items)? else {
            return Ok(None);
        };
        let ty = self.value_ty(expr)?;
        Ok(Some(
            self.temp(ty, Rvalue::Aggregate(Aggregate::Array, ops)),
        ))
    }

    /// `[value; count]`: `value`, then `count`.
    pub fn repeat(&mut self, expr: &Expr, value: &Expr, count: &Expr) -> Value {
        let Some(ops) = self.operands(&[value.clone(), count.clone()])? else {
            return Ok(None);
        };
        let [value, count] = <[Operand; 2]>::try_from(ops).expect("two operands for two parts");
        let ty = self.value_ty(expr)?;
        Ok(Some(
            self.temp(ty, Rvalue::Repeat(value, count, expr.span.start)),
        ))
    }

    /// Each of `exprs` in order, a value read early kept from what a later
    /// one changes; `None` when control left on the way.
    pub fn operands(&mut self, exprs: &[Expr]) -> Result<Option<Vec<Operand>>, Unsupported> {
        let mut ops = Vec::new();
        for (i, e) in exprs.iter().enumerate() {
            let Some(op) = self.expr(e)? else {
                return Ok(None);
            };
            let ty = self.value_ty(e)?;
            let later: Vec<&Expr> = exprs[i + 1..].iter().collect();
            ops.push(self.settle(op, &later, ty));
        }
        Ok(Some(ops))
    }

    /// The variant a call's callee builds, `E.V(…)` or `Some(…)`, if it
    /// builds one.
    pub fn constructed_variant(&self, callee: &Expr) -> Option<String> {
        match &callee.kind {
            ExprKind::Name(name)
                if matches!(name.as_str(), "Some" | "Ok" | "Err")
                    && !self.funs.contains_key(name.as_str())
                    && self.named(name).is_none() =>
            {
                Some(name.clone())
            }
            ExprKind::Field(base, variant) if self.checked_ty(base) == Type::Unit => {
                Some(variant.name.clone())
            }
            _ => None,
        }
    }

    /// Variant `variant` of `expr`'s enum type, its payloads `args`.
    pub fn construct(&mut self, expr: &Expr, variant: &str, args: &[Expr]) -> Value {
        let ty = &self.checked_ty(expr);
        let variants = self.variants(ty, expr.span)?;
        let Some(index) = variants.iter().position(|(v, _)| v == variant) else {
            return Err(unsupported("a variant used as a function", expr.span));
        };
        let Some(ops) = self.operands(args)? else {
            return Ok(None);
        };
        let boxed = variants[index]
            .1
            .iter()
            .map(|slot| self.boxed(ty, slot))
            .collect();
        let aggregate = Aggregate::Variant {
            name: ty.to_string(),
            variant: variant.to_string(),
            index: index as u32,
            boxed,
        };
        let mir_ty = self.value_ty(expr)?;
        Ok(Some(self.temp(mir_ty, Rvalue::Aggregate(aggregate, ops))))
    }

    /// `base.field`: a struct's field, an array's `.len`, or `E.V`.
    pub fn field(&mut self, expr: &Expr, base: &Expr, field: &Ident) -> Value {
        if self.checked.callees.contains_key(&expr.id) {
            return Err(unsupported("a method used as a value", expr.span));
        }
        // `i64.MAX` and `u8.MIN`: an integer type's limit.
        if let Some((ty, max)) = Type::int_limit(base, &field.name) {
            let Some(Ty::Int(int)) = super::lower_types::convert(&ty, expr.span)? else {
                unreachable!("an integer keyword names an integer type")
            };
            let value = if max { int.max() } else { int.min() };
            return Ok(Some(Operand::Const(super::Const::Int(value, int))));
        }
        let base_ty = &self.checked_ty(base);
        match base_ty {
            // `CPtr.null`: C's NULL.
            Type::Unit
                if field.name == "null"
                    && matches!(self.checked_ty(expr), Type::Handle(k) if k == crate::check::CPTR) =>
            {
                return Ok(Some(Operand::Const(super::Const::Null)));
            }
            Type::Unit => return self.construct(expr, &field.name, &[]),
            Type::Array(_) | Type::String | Type::View(..) if field.name == "len" => {
                let Some(op) = self.expr(base)? else {
                    return Ok(None);
                };
                let place = self.held_place(op, base)?;
                return Ok(Some(self.temp(Ty::Int(I64), Rvalue::Len(place))));
            }
            Type::Struct(..) => {}
            other => {
                return Err(unsupported(&format!("a field of `{other}`"), expr.span));
            }
        }
        let fields = self.fields(base_ty, base.span)?;
        let index = field_index(&fields, &field.name, field)?;
        let Some(op) = self.expr(base)? else {
            return Ok(None);
        };
        let place = self.held_place(op, base)?;
        Ok(Some(Operand::Place(place.project(Projection::Field {
            index,
            name: field.name.clone(),
        }))))
    }

    /// `base[index]` on an array, its `[` at offset `open`: out of bounds
    /// panics where it is read.
    pub fn index(&mut self, expr: &Expr, (base, open): (&Expr, usize), index: &Expr) -> Value {
        self.indexable(expr, base)?;
        let Some(op) = self.expr(base)? else {
            return Ok(None);
        };
        let base_ty = self.value_ty(base)?;
        let op = self.settle(op, &[index], base_ty);
        let place = self.held_place(op, base)?;
        let Some(at) = self.index_local(index)? else {
            return Ok(None);
        };
        Ok(Some(Operand::Place(place.project(Projection::Index(
            at,
            open,
            base.span.start,
        )))))
    }

    /// The place an assignment writes to: a local, a field of one, or an
    /// element of an array in one, to any depth.
    pub fn place_of(&mut self, expr: &Expr) -> Result<Option<Place>, Unsupported> {
        match &expr.kind {
            ExprKind::Name(name) => match self.named(name) {
                Some(place) => Ok(Some(place)),
                None => Err(unsupported("an assignment to a constant", expr.span)),
            },
            ExprKind::Field(base, field) => {
                let fields = self.fields(&self.checked_ty(base), base.span)?;
                let index = field_index(&fields, &field.name, field)?;
                let Some(place) = self.place_of(base)? else {
                    return Ok(None);
                };
                Ok(Some(place.project(Projection::Field {
                    index,
                    name: field.name.clone(),
                })))
            }
            ExprKind::Index(base, open, index) if self.is_map(base) => {
                let Some(map) = self.place_of(base)? else {
                    return Ok(None);
                };
                self.map_entry_place(expr, (base, map), open.start, index)
            }
            ExprKind::Index(base, open, index) => {
                self.indexable(expr, base)?;
                let Some(place) = self.place_of(base)? else {
                    return Ok(None);
                };
                let Some(at) = self.index_local(index)? else {
                    return Ok(None);
                };
                Ok(Some(place.project(Projection::Index(
                    at,
                    open.start,
                    base.span.start,
                ))))
            }
            _ => Err(unsupported("an assignment to this place", expr.span)),
        }
    }

    /// Refuses `base[…]` unless it indexes an array directly.
    fn indexable(&self, expr: &Expr, base: &Expr) -> Result<(), Unsupported> {
        match &self.checked_ty(base) {
            Type::Array(_) | Type::String | Type::View(..) => Ok(()),
            other => Err(unsupported(&format!("indexing a `{other}`"), expr.span)),
        }
    }

    /// `index` in a local of its own, as a place's index step needs.
    fn index_local(&mut self, index: &Expr) -> Result<Option<super::Local>, Unsupported> {
        let Some(op) = self.expr(index)? else {
            return Ok(None);
        };
        match op {
            Operand::Place(Place { local, projection }) if projection.is_empty() => Ok(Some(local)),
            other => {
                let ty = self.value_ty(index)?;
                let local = self.local(ty, None);
                self.assign_local(local, Rvalue::Use(other));
                Ok(Some(local))
            }
        }
    }

    /// `op` as a place, a constant first stored in a local.
    pub fn held_place(&mut self, op: Operand, expr: &Expr) -> Result<Place, Unsupported> {
        match op {
            Operand::Place(place) => Ok(place),
            other => {
                let ty = self.value_ty(expr)?;
                let local = self.local(ty, None);
                self.assign_local(local, Rvalue::Use(other));
                Ok(Place::local(local))
            }
        }
    }
}

/// The index of field `name` among `fields`.
fn field_index(fields: &[(String, Type)], name: &str, at: &Ident) -> Result<u32, Unsupported> {
    fields
        .iter()
        .position(|(n, _)| n == name)
        .map(|i| i as u32)
        .ok_or_else(|| unsupported(&format!("the field `{name}`"), at.span))
}

/// About how many bytes a field of checked type `ty` takes: a nested
/// struct, an array or anything else counted as a pointer's 8.
fn checked_bytes(ty: &Type, depth: u32) -> u64 {
    match ty {
        Type::I8 | Type::U8 | Type::Bool => 1,
        Type::I16 | Type::U16 => 2,
        Type::I32 | Type::U32 | Type::F32 | Type::Char => 4,
        Type::Unit => 0,
        Type::String | Type::Enum(..) => 16,
        Type::Option(inner) if depth < 4 => 8 + checked_bytes(inner, depth + 1),
        _ => 8,
    }
}

#[cfg(test)]
#[path = "places_tests.rs"]
mod tests;
