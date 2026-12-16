//! `Ref` boxes and `Weak` handles in the interpreter, and the collector that
//! frees boxes only a cycle holds.
//!
//! A box is a cell, shared by every copy of its `Ref` and changed in place.
//! A `Weak` is the box's slot and generation, which holds nothing: it reads
//! `None` once the slot has been freed.
//!
//! Only a box can close a cycle. A box whose count drops but stays above
//! zero may just have become garbage, so it counts as a suspect. When the
//! suspects reach the threshold, at the next terminator, the heap is looked
//! at by trial deletion. It counts every reference between objects; an
//! object with more holders than that is held from outside, alive with all
//! it reaches. The rest is held only from inside, a dead cycle, and is
//! freed, letting go of what it held that is alive. The threshold adapts as
//! the runtime's does: sooner while it finds garbage, later while it finds
//! little. Freeing runs no Lugha code, so only a `Weak` can see when it ran.

use super::interp::{Stop, Value};
use super::interp_heap::{Contents, Heap, ObjRef, children};

/// The first threshold, and its bounds as it adapts.
const FIRST: u64 = 256;
const LEAST: u64 = 64;
const MOST: u64 = 100_000;

impl Heap {
    /// `Ref.new(v)`: a box holding `v`, which keeps `v`'s holder.
    pub fn new_cell(&mut self, value: Value) -> Value {
        self.alloc(Contents::Cell(value))
    }

    /// `r.get()`: a copy of what box `r` holds, with a holder of its own.
    pub fn cell_get(&mut self, cell: &Value) -> Result<Value, Stop> {
        let value = match cell {
            Value::Obj(r) => match self.get(*r)? {
                Contents::Cell(value) => value.clone(),
                other => return Err(Stop::Bug(format!("a box that is {other:?}"))),
            },
            other => return Err(Stop::Bug(format!("a box that is {other:?}"))),
        };
        self.retain(&value)?;
        Ok(value)
    }

    /// `r.set(v)`: box `r` holds `v` now, and lets go of what it held.
    pub fn set_cell(&mut self, cell: &Value, value: Value) -> Result<(), Stop> {
        let Value::Obj(r) = cell else {
            return Err(Stop::Bug(format!("a box that is {cell:?}")));
        };
        let old = match self.get_mut(*r)? {
            Contents::Cell(held) => std::mem::replace(held, value),
            other => return Err(Stop::Bug(format!("a box that is {other:?}"))),
        };
        self.release(old)
    }

    /// `w.get()`: `Some` with the box, held again, while it is live.
    pub fn weak_get(&mut self, weak: &Value) -> Result<Value, Stop> {
        let Value::Weak(r) = weak else {
            return Err(Stop::Bug(format!("a weak handle that is {weak:?}")));
        };
        if !self.alive(*r) {
            return Ok(Value::Variant(0, Vec::new()));
        }
        let held = Value::Obj(*r);
        self.retain(&held)?;
        Ok(Value::Variant(1, vec![held]))
    }

    /// A collection, if there are enough suspects.
    pub fn maybe_collect(&mut self) -> Result<(), Stop> {
        let threshold = if self.threshold == 0 {
            FIRST
        } else {
            self.threshold
        };
        if self.suspects < threshold {
            return Ok(());
        }
        self.collect()
    }

    /// Frees every object only cycles hold, and sets the next threshold.
    pub fn collect(&mut self) -> Result<(), Stop> {
        self.suspects = 0;
        let objects = self.objects();
        let looked = objects.len() as u64;
        // References from object to object, by slot.
        let mut inside = vec![0u64; self.slot_count()];
        for r in &objects {
            for child in children(self.get(*r)?) {
                inside[child.index()] += 1;
            }
        }
        let mut alive = vec![false; self.slot_count()];
        let mut work: Vec<ObjRef> = (objects.iter().copied())
            .filter(|r| self.count(*r) > inside[r.index()])
            .collect();
        while let Some(r) = work.pop() {
            if std::mem::replace(&mut alive[r.index()], true) {
                continue;
            }
            work.extend(children(self.get(r)?));
        }
        let dead: Vec<ObjRef> = objects.into_iter().filter(|r| !alive[r.index()]).collect();
        let mut held_alive = Vec::new();
        for r in &dead {
            let contents = self.free_slot(*r);
            // What a dead object held that lives on loses that holder.
            held_alive.extend(children(&contents).into_iter().filter(|c| alive[c.index()]));
        }
        for r in held_alive {
            self.release(Value::Obj(r))?;
        }
        let threshold = if self.threshold == 0 {
            FIRST
        } else {
            self.threshold
        };
        let threshold = if dead.len() as u64 * 2 >= looked {
            threshold * 2 / 3
        } else {
            threshold * 3 / 2
        };
        self.threshold = threshold.clamp(LEAST, MOST);
        Ok(())
    }
}
