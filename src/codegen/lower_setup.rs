//! Setting up a module's lowering and finishing it: the `Lowerer` built
//! from the checker's tables, and the module-wide passes once every body
//! is defined. Both ways of lowering a program share them: from the AST
//! (`codegen::lower`) and from the MIR (`codegen::from_mir`).

use std::collections::HashMap;

use inkwell::context::Context;
use inkwell::module::Module;

use super::lower::Lowerer;
use super::runtime::Constants;
use super::scope::Scopes;
use super::source::OwnedSource;
use super::{CodegenError, ModuleSource};
use crate::check::Checked;

impl<'ctx> Lowerer<'ctx> {
    /// A lowerer for one module of `checked`, with no type or function
    /// declared yet.
    pub(super) fn new(
        context: &'ctx Context,
        checked: &Checked,
        (sources, target, instruments, release): (
            &[ModuleSource],
            super::Target,
            super::Instruments,
            bool,
        ),
    ) -> Lowerer<'ctx> {
        Lowerer {
            target,
            instruments,
            release,
            rc_slots: Default::default(),
            rc_envs: 0,
            context,
            module: context.create_module("lugha"),
            builder: context.create_builder(),
            types: super::c_ints::settled_types(&checked.types, target),
            structs: super::c_ints::settled_structs(&checked.structs, target),
            enums: checked.enums.clone(),
            moves: checked.moves.clone(),
            param_moves: checked.param_moves.clone(),
            param_hands: checked.param_hands.clone(),
            hands: checked.hands.clone(),
            dead_after: checked.dead_after.clone(),
            borrowing_arms: checked.borrowing_arms.clone(),
            borrowing: false,
            claims: None,
            pads: Default::default(),
            pad_error: None,
            keeps: checked.keeps.clone(),
            owning_instances: HashMap::new(),
            owning: false,
            functions: HashMap::new(),
            callees: checked.callees.clone(),
            annotations: super::c_ints::settled_annotations(&checked.annotations, target),
            methods: HashMap::new(),
            used: checked.used.clone(),
            instances: checked.instances.clone(),
            monos: HashMap::new(),
            outs: Vec::new(),
            subst: HashMap::new(),
            captures: checked.captures.clone(),
            // Collection runs at the countdown's scheduling points, so a
            // program that may make cells counts down too.
            uses_weak: super::weak::uses_weak(&checked.types),
            uses_tasks: checked.uses_tasks
                || crate::check::makes_cells(&checked.types, &checked.structs, &checked.enums),
            presets: HashMap::new(),
            closure_fns: HashMap::new(),
            c_params: super::c_ints::settled_plans(&checked.c_params, target),
            pinned: checked.pinned.clone(),
            c_entries: 0,
            variant_values: checked.variant_values.clone(),
            const_uses: checked.const_uses.clone(),
            const_globals: HashMap::new(),
            includes: checked.includes.clone(),
            include_globals: HashMap::new(),
            const_init: None,
            conversions: checked.conversions.clone(),
            interfaces: checked.interfaces.clone(),
            try_conversions: checked.try_conversions.clone(),
            through_index: checked.through_index.clone(),
            collections: checked.collections.clone(),
            impls: checked.impls.clone(),
            nominal_calls: checked.nominal_calls.clone(),
            qualified: checked.qualified.clone(),
            impl_owners: checked.impl_owners.clone(),
            default_args: checked.default_args.clone(),
            derives: checked.derives.clone(),
            derived: checked.derived.clone(),
            derive_calls: checked.derive_calls.clone(),
            json_options: checked.json_options.clone(),
            iterations: checked.iterations.clone(),
            tests: checked.tests.as_ref().map(|tests| {
                tests
                    .iter()
                    .map(|t| (t.clone(), checked.integration.contains(t)))
                    .collect()
            }),
            upcasts: Default::default(),
            shows: Vec::new(),
            closure_counts: HashMap::new(),
            function: None,
            ret: None,
            scopes: Scopes::default(),
            aliases: std::collections::HashMap::new(),
            owned: Vec::new(),
            loops: Vec::new(),
            loop_labels: std::collections::HashMap::new(),
            defers: Vec::new(),
            defer_cuts: Vec::new(),
            constants: Constants::default(),
            source: OwnedSource::new(sources),
            located: checked.located.clone(),
            located_functions: std::collections::HashSet::new(),
            location: None,
            copy_place: None,
        }
    }

    /// The module once every body is defined: the module-wide passes, then
    /// LLVM's verifier.
    pub(super) fn finish_module(mut self) -> Result<Module<'ctx>, CodegenError> {
        let context = self.context;
        // Struct results through a hidden pointer.
        super::sret::results_through_pointers(context, &self.module);
        // Struct values split into their fields.
        super::split::split_structs(context, &self.module, self.target.pointer_bytes());
        if let Some(e) = self.pad_error.take() {
            return Err(e);
        }
        // Calls with cleanup to run on a panic become invokes of their pads.
        self.invokes();
        // Stack probes; the caller shares slots, before or
        // after optimising (`codegen::frames`).
        super::frames::probe_stacks(context, &self.module, self.target);
        self.module
            .verify()
            .map_err(|e| CodegenError::Verify(e.to_string()))?;
        Ok(self.module)
    }
}
