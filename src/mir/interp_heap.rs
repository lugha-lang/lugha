//! The interpreter's heap: strings made while running, arrays and the boxes
//! of recursive enums' slots, each with a count of its holders. A count
//! reaching zero frees the object and lets go of what it holds, through a
//! worklist rather than recursion. A freed slot gets a new generation
//! before it is reused, so a reference kept past its object's end is
//! caught: the MIR's counting is wrong somewhere. A `Ref`'s box is a
//! cell, which a cycle can hold; `interp_cycles.rs` frees those.

use std::rc::Rc;

use super::Projection;
use super::interp::{Stop, Value};

/// A counted object's slot and the generation it was made in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ObjRef {
    index: u32,
    generation: u32,
}

/// What a counted object holds.
#[derive(Debug, Clone)]
pub(super) enum Contents {
    Text(Rc<str>),
    Items(Vec<Value>),
    /// A recursive enum's slot.
    Boxed(Value),
    /// An interface value's box: its table and the value it holds.
    Iface(Rc<super::Table>, Value),
    /// A task's handle: the task, and what `join` gives once it has
    /// finished.
    Task(usize, Option<Value>),
    /// An actor's handle: the actor's task.
    Actor(usize),
    /// A channel, which its senders hold.
    Chan(Box<super::interp_chans::Chan>),
    /// A channel's receiving end, holding the channel: when it goes, the
    /// channel is unread.
    Recv(ObjRef),
    /// A `Ref`'s box, shared by every copy and changed in place.
    Cell(Value),
}

#[derive(Debug)]
struct Slot {
    generation: u32,
    count: u64,
    /// `None` once freed.
    contents: Option<Contents>,
}

/// Every counted object made so far.
#[derive(Debug, Default)]
pub(super) struct Heap {
    slots: Vec<Slot>,
    free: Vec<u32>,
    live: usize,
    /// How many items copies on write have copied: work a run's step
    /// count includes, since one step may copy a whole array.
    pub copied: u64,
    /// The constants' values, each holding one holder until the run ends.
    pub globals: std::collections::HashMap<String, Value>,
    /// The program's dispatch tables, by name.
    pub tables: std::collections::HashMap<String, Rc<super::Table>>,
    /// Senders an unread channel let go of, for the scheduler to wake.
    pub woken: Vec<super::interp_chans::Waiter>,
    /// Boxes whose count dropped but stayed above zero since the last
    /// collection, each a possible piece of a dead cycle.
    pub suspects: u64,
    /// How many suspects start a collection; 0 before the first.
    pub threshold: u64,
    /// The boxes whose debug form is being written, outermost first: one
    /// met again inside prints as `Ref(…)`.
    pub printing: std::cell::RefCell<Vec<ObjRef>>,
    /// Where the counts of the body's own `retain`s and `release`s go,
    /// when the run's caller wants them.
    pub tally: Option<Rc<std::cell::Cell<super::interp_input::Counts>>>,
}

impl Heap {
    /// A new object holding `contents`, its one holder the value returned.
    pub fn alloc(&mut self, contents: Contents) -> Value {
        self.live += 1;
        if let Some(index) = self.free.pop() {
            let slot = &mut self.slots[index as usize];
            slot.count = 1;
            slot.contents = Some(contents);
            return Value::Obj(ObjRef {
                index,
                generation: slot.generation,
            });
        }
        self.slots.push(Slot {
            generation: 0,
            count: 1,
            contents: Some(contents),
        });
        Value::Obj(ObjRef {
            index: self.slots.len() as u32 - 1,
            generation: 0,
        })
    }

    /// How many objects are still live.
    pub fn live(&self) -> usize {
        self.live
    }

    /// What object `r` holds, if it is still live.
    pub fn get(&self, r: ObjRef) -> Result<&Contents, Stop> {
        let slot = &self.slots[r.index as usize];
        match &slot.contents {
            Some(contents) if slot.generation == r.generation => Ok(contents),
            _ => Err(Stop::Bug("an object read after it was freed".into())),
        }
    }

    /// What object `r` holds, to change in place.
    pub fn get_mut(&mut self, r: ObjRef) -> Result<&mut Contents, Stop> {
        let slot = &mut self.slots[r.index as usize];
        match &mut slot.contents {
            Some(contents) if slot.generation == r.generation => Ok(contents),
            _ => Err(Stop::Bug("an object written after it was freed".into())),
        }
    }

    /// A copy of the values an array holds: no holder is added.
    pub fn items_of(&self, r: ObjRef) -> Result<Vec<Value>, Stop> {
        match self.get(r)? {
            Contents::Items(items) => Ok(items.clone()),
            other => Err(Stop::Bug(format!("items expected, not {other:?}"))),
        }
    }

    /// The text of a string, a constant or one made while running.
    pub fn text<'a>(&'a self, value: &'a Value) -> Result<&'a str, Stop> {
        match value {
            Value::Str(text) => Ok(text),
            Value::Obj(r) => match self.get(*r)? {
                Contents::Text(text) => Ok(text),
                other => Err(Stop::Bug(format!("a string that is {other:?}"))),
            },
            other => Err(Stop::Bug(format!("a string that is {other:?}"))),
        }
    }

    /// An empty heap, its statements' counts kept in `tally` if given.
    pub fn with_tally(tally: Option<Rc<std::cell::Cell<super::interp_input::Counts>>>) -> Self {
        Heap {
            tally,
            ..Heap::default()
        }
    }

    /// A `retain` statement: [`Self::retain`], counted.
    pub fn retain_held(&mut self, value: &Value) -> Result<(), Stop> {
        self.tallied(value, |c, n| c.retains += n);
        self.retain(value)
    }

    /// A `release` statement: [`Self::release`], counted.
    pub fn release_held(&mut self, value: Value) -> Result<(), Stop> {
        self.tallied(&value, |c, n| c.releases += n);
        self.release(value)
    }

    /// Adds how many objects `value` holds to the tally, if one is kept.
    fn tallied(&self, value: &Value, add: fn(&mut super::interp_input::Counts, u64)) {
        if let Some(tally) = &self.tally {
            let mut found = Vec::new();
            objects(value, &mut found);
            let mut counts = tally.get();
            add(&mut counts, found.len() as u64);
            tally.set(counts);
        }
    }

    /// Adds a holder to every object `value` holds.
    pub fn retain(&mut self, value: &Value) -> Result<(), Stop> {
        let mut found = Vec::new();
        objects(value, &mut found);
        for r in found {
            self.get(r)?;
            self.slots[r.index as usize].count += 1;
        }
        Ok(())
    }

    /// Lets go of one holder of every object `value` holds, freeing those
    /// whose count reaches zero and, in turn, what they hold.
    pub fn release(&mut self, value: Value) -> Result<(), Stop> {
        let mut work = Vec::new();
        objects(&value, &mut work);
        while let Some(r) = work.pop() {
            let slot = &mut self.slots[r.index as usize];
            if slot.generation != r.generation || slot.contents.is_none() {
                return Err(Stop::Bug("an object released after it was freed".into()));
            }
            slot.count -= 1;
            if slot.count > 0 {
                if matches!(slot.contents, Some(Contents::Cell(_))) {
                    self.suspects += 1;
                }
                continue;
            }
            let contents = slot.contents.take().expect("checked live above");
            slot.generation += 1;
            self.free.push(r.index);
            self.live -= 1;
            match contents {
                Contents::Text(_) | Contents::Task(_, None) | Contents::Actor(_) => {}
                Contents::Items(items) => items.iter().for_each(|v| objects(v, &mut work)),
                Contents::Boxed(inner)
                | Contents::Iface(_, inner)
                | Contents::Cell(inner)
                | Contents::Task(_, Some(inner)) => objects(&inner, &mut work),
                Contents::Chan(chan) => {
                    chan.buf.iter().for_each(|v| objects(v, &mut work));
                    chan.sendq.iter().for_each(|(_, v)| objects(v, &mut work));
                }
                // The last receiving end: the channel lets go of what it
                // buffers, and its waiting senders go on, their values
                // dropped.
                Contents::Recv(chan) => {
                    let Some(Contents::Chan(c)) = self.slots[chan.index as usize].contents.as_mut()
                    else {
                        return Err(Stop::Bug("a receiving end without its channel".into()));
                    };
                    c.unread = true;
                    for v in std::mem::take(&mut c.buf) {
                        objects(&v, &mut work);
                    }
                    for (w, v) in std::mem::take(&mut c.sendq) {
                        objects(&v, &mut work);
                        self.woken.push(w);
                    }
                    work.push(chan);
                }
            }
        }
        Ok(())
    }

    /// A `release … except` statement: what `retain` of the part `path`
    /// leads to inside `value`, then `release` of `value`, do. A box with
    /// no other holder is freed without its part being counted; one held
    /// elsewhere too keeps its part, which is retained.
    pub fn release_except(&mut self, value: Value, path: &[Projection]) -> Result<(), Stop> {
        let Some((step, rest)) = path.split_first() else {
            // The part is the whole: retained and released, nothing changes.
            return Ok(());
        };
        let bug = |what: &str| Err(Stop::Bug(format!("`release … except` {what}")));
        match (step, value) {
            (Projection::Field { index, .. }, Value::Parts(parts))
            | (Projection::Payload { index, .. }, Value::Variant(_, parts)) => {
                let boxed = matches!(step, Projection::Payload { boxed: true, .. });
                let mut part = None;
                for (i, v) in parts.into_iter().enumerate() {
                    if i == *index as usize {
                        part = Some(v);
                    } else {
                        self.release_held(v)?;
                    }
                }
                match (part, boxed) {
                    (Some(Value::Obj(r)), true) => self.release_box_except(r, rest),
                    (Some(v), false) => self.release_except(v, rest),
                    _ => bug("of a missing part"),
                }
            }
            (Projection::Inside(_), Value::Obj(r)) => self.release_box_except(r, rest),
            _ => bug("along a path it can't take"),
        }
    }

    /// What box `r` holds, or an interface value's value.
    fn unboxed(&self, r: ObjRef) -> Result<Value, Stop> {
        match self.get(r)? {
            Contents::Boxed(inner) | Contents::Iface(_, inner) => Ok(inner.clone()),
            other => Err(Stop::Bug(format!("a box that is {other:?}"))),
        }
    }

    /// [`Self::release_except`] at box `r`, its part `rest` further in.
    fn release_box_except(&mut self, r: ObjRef, rest: &[Projection]) -> Result<(), Stop> {
        if self.count(r) > 1 {
            let mut inner = self.unboxed(r)?;
            for step in rest {
                inner = match (step, inner) {
                    (Projection::Field { index, .. }, Value::Parts(mut parts)) => {
                        parts.swap_remove(*index as usize)
                    }
                    (Projection::Payload { index, boxed, .. }, Value::Variant(_, mut parts)) => {
                        match parts.swap_remove(*index as usize) {
                            Value::Obj(r) if *boxed => self.unboxed(r)?,
                            part => part,
                        }
                    }
                    (Projection::Inside(_), Value::Obj(r)) => self.unboxed(r)?,
                    _ => return Err(Stop::Bug("a part along no path".into())),
                };
            }
            self.retain_held(&inner)?;
            return self.release_held(Value::Obj(r));
        }
        let slot = &mut self.slots[r.index as usize];
        if slot.generation != r.generation {
            return Err(Stop::Bug("an object released after it was freed".into()));
        }
        let contents = slot.contents.take().expect("a counted box is live");
        slot.generation += 1;
        self.free.push(r.index);
        self.live -= 1;
        if let Some(tally) = &self.tally {
            let mut counts = tally.get();
            counts.releases += 1;
            tally.set(counts);
        }
        match contents {
            Contents::Boxed(inner) | Contents::Iface(_, inner) => self.release_except(inner, rest),
            other => Err(Stop::Bug(format!("a box that is {other:?}"))),
        }
    }

    /// Whether object `r` is still live: a `Weak`'s question.
    pub fn alive(&self, r: ObjRef) -> bool {
        let slot = &self.slots[r.index as usize];
        slot.generation == r.generation && slot.contents.is_some()
    }

    /// Every live object.
    pub(super) fn objects(&self) -> Vec<ObjRef> {
        (self.slots.iter().enumerate())
            .filter(|(_, slot)| slot.contents.is_some())
            .map(|(index, slot)| ObjRef {
                index: index as u32,
                generation: slot.generation,
            })
            .collect()
    }

    /// How many slots there are, live or free.
    pub(super) fn slot_count(&self) -> usize {
        self.slots.len()
    }

    /// Object `r`'s count of holders.
    pub(super) fn count(&self, r: ObjRef) -> u64 {
        self.slots[r.index as usize].count
    }

    /// Frees object `r` whatever its count, giving what it held: the
    /// collector's, for a dead cycle.
    pub(super) fn free_slot(&mut self, r: ObjRef) -> Contents {
        let slot = &mut self.slots[r.index as usize];
        let contents = slot
            .contents
            .take()
            .expect("a dead object is live until freed");
        slot.generation += 1;
        self.free.push(r.index);
        self.live -= 1;
        contents
    }

    /// The channel `value`, a sender or a receiving end, holds.
    pub fn chan(&mut self, value: &Value) -> Result<&mut super::interp_chans::Chan, Stop> {
        let &Value::Obj(mut r) = value else {
            return Err(Stop::Bug(format!("a channel that is {value:?}")));
        };
        if let Contents::Recv(chan) = self.get(r)? {
            r = *chan;
        }
        match self.get_mut(r)? {
            Contents::Chan(chan) => Ok(chan),
            other => Err(Stop::Bug(format!("a channel that is {other:?}"))),
        }
    }

    /// `r`, or a copy of it when something else holds it too, so that it
    /// can be written: copy on write. The copy's parts get a holder each,
    /// and `r` loses the one the writer had.
    pub fn unique(&mut self, r: ObjRef) -> Result<ObjRef, Stop> {
        self.get(r)?;
        if self.slots[r.index as usize].count == 1 {
            return Ok(r);
        }
        let contents = self.get(r)?.clone();
        if let Contents::Items(items) = &contents {
            self.copied += items.len() as u64;
        }
        match &contents {
            Contents::Items(items) => items.iter().try_for_each(|v| self.retain(v))?,
            Contents::Boxed(inner) | Contents::Iface(_, inner) => self.retain(inner)?,
            _ => {}
        }
        self.slots[r.index as usize].count -= 1;
        match self.alloc(contents) {
            Value::Obj(copy) => Ok(copy),
            _ => unreachable!("`alloc` gives an object"),
        }
    }
}

impl ObjRef {
    /// The object's slot.
    pub(super) fn index(self) -> usize {
        self.index as usize
    }
}

/// The objects `contents` holds directly.
pub(super) fn children(contents: &Contents) -> Vec<ObjRef> {
    let mut out = Vec::new();
    match contents {
        Contents::Text(_) | Contents::Task(_, None) | Contents::Actor(_) => {}
        Contents::Items(items) => items.iter().for_each(|v| objects(v, &mut out)),
        Contents::Boxed(inner)
        | Contents::Iface(_, inner)
        | Contents::Cell(inner)
        | Contents::Task(_, Some(inner)) => objects(inner, &mut out),
        Contents::Chan(chan) => {
            chan.buf.iter().for_each(|v| objects(v, &mut out));
            chan.sendq.iter().for_each(|(_, v)| objects(v, &mut out));
        }
        Contents::Recv(chan) => out.push(*chan),
    }
    out
}

/// The objects `value` holds directly: its own, or those inside a struct,
/// tuple or variant held inline.
fn objects(value: &Value, out: &mut Vec<ObjRef>) {
    match value {
        Value::Obj(r) | Value::Fun(_, Some(r)) => out.push(*r),
        Value::Parts(parts) | Value::Variant(_, parts) => {
            parts.iter().for_each(|p| objects(p, out));
        }
        _ => {}
    }
}
