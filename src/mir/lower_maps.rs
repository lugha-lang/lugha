//! Maps in the MIR, as codegen does them, through the prelude's methods the
//! checker recorded:
//! - `m[k]` calls the map's `$entry`, panicking at the `[` with its `Err`'s
//!   message when the key is missing.
//! - `m[k] = v` calls its `insert`.
//! - A write inside `m[k]` (`m[k] += 1`, `m[k].x = v`, `m[k].push(x)`)
//!   finds the entry's slot with `$slot` and writes `m.$vals[slot]`.
//!
//! A struct or enum of the program's indexes through its own methods:
//! `g[i]` calls `index` and `g[i] = v` calls `set_index`.

use super::lower::{Lowerer, unsupported};
use super::lower_expr::Value;
use super::{Operand, Place, Projection, Rvalue, Terminator, Ty};
use crate::ast::{Expr, Ident};
use crate::check::Type;

/// The prelude's map.
const MAP: &str = "$prelude.Map";

impl Lowerer<'_> {
    /// Whether `e` is a map.
    pub(super) fn is_map(&self, e: &Expr) -> bool {
        matches!(self.checked_ty(e), Type::Struct(k, _) if k == MAP)
    }

    /// Whether `base[i]` calls `base`'s own `index` (or `set_index`): a
    /// struct other than the map, an enum or an interface value.
    pub(super) fn indexes_by_method(&self, base: &Expr) -> bool {
        match self.checked_ty(base) {
            Type::Struct(k, _) => k != MAP,
            Type::Enum(..) | Type::Interface(..) => true,
            _ => false,
        }
    }

    /// `base[i]` or `base[i] = v` through `base`'s own method `name`,
    /// recorded at `at`; `ret` is what it gives when not `at`'s type.
    pub(super) fn by_method(
        &mut self,
        at: &Expr,
        (base, name): (&Expr, &str),
        args: &[Expr],
        ret: Option<Ty>,
    ) -> Value {
        if let Some(ret) = ret {
            self.returns.insert(at.id, ret);
        }
        if Self::is_interface_value(&self.checked_ty(base)) {
            return self.dynamic_call(at, base, name, args);
        }
        let method = Ident {
            name: name.into(),
            span: at.span,
        };
        match self.method_call(at, base, &method, args) {
            Some(done) => done,
            None => Err(unsupported(&format!("indexing through `{name}`"), at.span)),
        }
    }

    /// `m[k]`: the key's value, or a panic at `open`, the `[`.
    pub(super) fn map_read(&mut self, expr: &Expr, base: &Expr, open: usize, key: &Expr) -> Value {
        let value = self.checked_ty(expr);
        let found = self.map_method(expr, base, "$entry", key, value.clone())?;
        let Some(found) = found else {
            return Ok(None);
        };
        self.found_or_panic(found, value, open, expr)
    }

    /// `m[k] = v`: the map's `insert`, which the checker recorded at the
    /// place.
    pub(super) fn map_insert(&mut self, place: &Expr, value: &Expr) -> Result<(), Unsupported> {
        let crate::ast::ExprKind::Index(base, _, key) = &place.kind else {
            unreachable!("an entry's place is an index")
        };
        self.returns.insert(place.id, Ty::Unit);
        let insert = Ident {
            name: "insert".into(),
            span: place.span,
        };
        let args = [(**key).clone(), value.clone()];
        match self.method_call(place, base, &insert, &args) {
            Some(done) => done.map(|_| ()),
            None => Err(unsupported("a map's `insert`", place.span)),
        }
    }

    /// The place of `m[k]`'s value inside a write, with `map` the place
    /// of `m`: `m.$vals[slot]`, the slot found by `$slot`, recorded at the
    /// place's write id. A missing key panics at `open`.
    pub(super) fn map_entry_place(
        &mut self,
        place: &Expr,
        (base, map): (&Expr, Place),
        open: usize,
        key: &Expr,
    ) -> Result<Option<Place>, Unsupported> {
        let at = place.with_id(place.write_id());
        let Some(found) = self.map_method(&at, base, "$slot", key, Type::I64)? else {
            return Ok(None);
        };
        let Some(slot) = self.found_or_panic(found, Type::I64, open, place)? else {
            return Ok(None);
        };
        let i64 = super::IntTy {
            bits: 64,
            signed: true,
        };
        let slot_local = self.local(Ty::Int(i64), None);
        self.assign_local(slot_local, Rvalue::Use(slot));
        let fields = self.fields(&self.checked_ty(base), base.span)?;
        let values = fields
            .iter()
            .position(|(n, _)| n == "$vals")
            .expect("a map has its values") as u32;
        Ok(Some(
            map.project(Projection::Field {
                index: values,
                name: "$vals".into(),
            })
            .project(Projection::Index(slot_local, 0, 0)),
        ))
    }

    /// `base.name(key)`, a map method the checker recorded at `at`'s id,
    /// returning `Result<ok, string>`.
    fn map_method(&mut self, at: &Expr, base: &Expr, name: &str, key: &Expr, ok: Type) -> Value {
        let result = Type::Enum(
            crate::check::RESULT.to_string(),
            vec![self.concrete(&ok), Type::String],
        );
        let ty = super::lower_types::convert(&result, at.span)?.expect("a `Result` has values");
        self.returns.insert(at.id, ty);
        let method = Ident {
            name: name.into(),
            span: at.span,
        };
        match self.method_call(at, base, &method, std::slice::from_ref(key)) {
            Some(done) => done,
            None => Err(unsupported(&format!("a map's `{name}`"), at.span)),
        }
    }

    /// The `Ok` of `found`, a `Result<ok, string>`, or a panic at `open`
    /// with its `Err`'s message, placed as a `panic` is.
    fn found_or_panic(&mut self, found: Operand, ok: Type, open: usize, e: &Expr) -> Value {
        let result = Type::Enum(
            crate::check::RESULT.to_string(),
            vec![self.concrete(&ok), Type::String],
        );
        let place = self.held_place(found, e)?;
        let variants = self.variants(&result, e.span)?;
        let at = |name: &str| variants.iter().position(|(v, _)| v == name);
        let (Some(ok_at), Some(_)) = (at("Ok"), at("Err")) else {
            unreachable!("a `Result` has `Ok` and `Err`")
        };
        let (pass, fail) = (self.block(), self.block());
        self.terminate(Terminator::SwitchVariant {
            place: place.clone(),
            targets: vec![(ok_at as u32, "Ok".into(), pass)],
            otherwise: fail,
        });
        self.enter(fail);
        let message = Operand::Place(place.project(Projection::Payload {
            variant: "Err".into(),
            index: 0,
            boxed: self.boxed(&result, &Type::String),
        }));
        // Its own `[`, even in a `@caller_location` function, as compiled
        // code reports it.
        let text = Operand::Const(super::Const::Str(self.place_text(open)));
        let message = self.temp(Ty::Str, Rvalue::Concat(message, text));
        self.terminate(Terminator::Panic(message));
        self.enter(pass);
        let ok = self.concrete(&ok);
        Ok(Some(Operand::Place(place.project(Projection::Payload {
            variant: "Ok".into(),
            index: 0,
            boxed: self.boxed(&result, &ok),
        }))))
    }
}

use super::Unsupported;

#[cfg(test)]
#[path = "maps_tests.rs"]
mod tests;
