//! Interface values in the interpreter: a counted box holding the value and
//! its table, as compiled code's `{ table, box }` pair does. A call through
//! one runs the body its table names for the method; a `mut self` call
//! lends the value inside, its box copied first if another holder shares
//! it.

use std::rc::Rc;

use super::interp::{Stop, Value};
use super::interp_heap::{Contents, Heap};
use super::{Table, Ty};

/// `value` in a new box, as an interface value with table `table`. The box
/// takes the holder the value came with.
pub(super) fn boxed(heap: &mut Heap, table: &str, value: Value) -> Result<Value, Stop> {
    let table = (heap.tables.get(table).cloned())
        .ok_or_else(|| Stop::Bug(format!("no table `{table}`")))?;
    Ok(heap.alloc(Contents::Iface(table, value)))
}

/// The table and the value inside interface value `value`; no holder is
/// added.
pub(super) fn inside(heap: &Heap, value: &Value) -> Result<(Rc<Table>, Value), Stop> {
    let Value::Obj(r) = value else {
        return Err(Stop::Bug(format!("an interface value that is {value:?}")));
    };
    match heap.get(*r)? {
        Contents::Iface(table, inner) => Ok((table.clone(), inner.clone())),
        other => Err(Stop::Bug(format!("an interface value that is {other:?}"))),
    }
}

/// Whether interface value `value` holds a value of type `ty`.
pub(super) fn holds(heap: &Heap, value: &Value, ty: &Ty) -> Result<Value, Stop> {
    let (table, _) = inside(heap, value)?;
    Ok(Value::Bool(table.concrete == *ty))
}

/// The body `table` runs for method `name`.
pub(super) fn method(table: &Table, name: &str) -> Result<Rc<str>, Stop> {
    (table.methods.iter())
        .find(|(m, _)| m == name)
        .map(|(_, body)| Rc::from(body.as_str()))
        .ok_or_else(|| Stop::Bug(format!("`{}` has no method `{name}`", table.name)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mir::{FloatTy, Shapes};

    fn heap_with(name: &str) -> Heap {
        let mut heap = Heap::default();
        let table = Table {
            name: name.into(),
            concrete: Ty::Float(FloatTy::F64),
            shapes: Some(Shapes::default()),
            methods: vec![("area".into(), "f64.area@Shape".into())],
        };
        heap.tables.insert(name.into(), Rc::new(table));
        heap
    }

    #[test]
    fn a_box_holds_its_value_and_table() {
        let mut heap = heap_with("f64 as Shape");
        let value = boxed(&mut heap, "f64 as Shape", Value::Float(2.0, FloatTy::F64)).unwrap();
        let (table, inner) = inside(&heap, &value).unwrap();
        assert_eq!(inner, Value::Float(2.0, FloatTy::F64));
        assert_eq!(&*method(&table, "area").unwrap(), "f64.area@Shape");
        let is = |ty| holds(&heap, &value, &ty).unwrap();
        assert_eq!(is(Ty::Float(FloatTy::F64)), Value::Bool(true));
        assert_eq!(is(Ty::Bool), Value::Bool(false));
        heap.release(value).unwrap();
        assert_eq!(heap.live(), 0);
    }

    #[test]
    fn a_missing_table_or_method_is_a_bug() {
        let mut heap = heap_with("f64 as Shape");
        assert!(matches!(
            boxed(&mut heap, "bool as Shape", Value::Bool(true)),
            Err(Stop::Bug(_))
        ));
        let table = heap.tables["f64 as Shape"].clone();
        assert!(matches!(method(&table, "grow"), Err(Stop::Bug(_))));
        assert!(matches!(inside(&heap, &Value::Int(1)), Err(Stop::Bug(_))));
    }
}
