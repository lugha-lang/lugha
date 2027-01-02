//! The symbols of the functions built from the MIR, named as the program's
//! other route names them: `lugha_fn_Stack<string>.tag<f64>`,
//! `lugha_fn_insert.$own`, `lugha_closure_main.0`, `lugha_ref_double`.

use std::collections::HashMap;

use crate::check::{Checked, Unit, symbol};
use crate::mir::{Body, Origin, Program};

/// Each body's symbol, by its name.
pub(super) fn symbols(
    checked: &Checked,
    units: &[Unit],
    program: &Program,
) -> HashMap<String, String> {
    let bodies: HashMap<&str, &Body> = program.iter().map(|b| (b.name.as_str(), b)).collect();
    let mut named = HashMap::new();
    for body in program.iter() {
        symbol_of(checked, units, (&bodies, body), &mut named);
    }
    named
}

/// `body`'s symbol, and each enclosing body's before it: a closure's
/// names the function it is written in.
fn symbol_of(
    checked: &Checked,
    units: &[Unit],
    (bodies, body): (&HashMap<&str, &Body>, &Body),
    named: &mut HashMap<String, String>,
) -> String {
    if let Some(known) = named.get(&body.name) {
        return known.clone();
    }
    let mut within = |name: &str| match bodies.get(name) {
        Some(outer) => symbol_of(checked, units, (bodies, outer), named),
        None => format!("lugha_fn_{}", symbol(name)),
    };
    let found = match &body.origin {
        Origin::Instance { instance, own, .. } => {
            let tables = (&checked.derives, &checked.impl_owners);
            let plain = super::instances::instance_symbol(units, instance, tables);
            if *own { format!("{plain}.$own") } else { plain }
        }
        Origin::Closure(outer, n) => format!("lugha_closure_{}.{n}", base(&within(outer))),
        Origin::Ref(of) => format!("lugha_ref_{}", base(&within(of))),
        Origin::Variant(ty, variant) => format!("lugha_ref_{}.{variant}", symbol(ty)),
        Origin::Made => format!("lugha_fn_{}", symbol(&body.name)),
    };
    named.insert(body.name.clone(), found.clone());
    found
}

/// A function's or closure's symbol without its prefix, what a closure
/// written in it or its value's wrapper puts after their own.
fn base(symbol: &str) -> &str {
    (symbol.strip_prefix("lugha_fn_"))
        .or_else(|| symbol.strip_prefix("lugha_closure_"))
        .unwrap_or(symbol)
}
