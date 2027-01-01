//! `@caller_location` in codegen. A marked function or method takes three
//! hidden trailing parameters, the place it was called from: the file
//! name (a C string), the line and the column. A call passes the call's
//! own place as constants, or, inside a marked function, the place that
//! function was given, so a chain of marked calls reports the first
//! unmarked caller. `panic(…)` inside a marked function reports it.

use inkwell::types::BasicMetadataTypeEnum;
use inkwell::values::{BasicValueEnum, FunctionValue};

use super::lower::Lowerer;

impl<'ctx> Lowerer<'ctx> {
    /// The hidden parameters' types, after a marked function's own.
    pub(super) fn location_types(&self) -> [BasicMetadataTypeEnum<'ctx>; 3] {
        let ptr = self.context.ptr_type(Default::default());
        let i64_type = self.context.i64_type();
        [ptr.into(), i64_type.into(), i64_type.into()]
    }

    /// `types` with the hidden parameters added when `key` is marked.
    pub(super) fn located_types(
        &self,
        key: &str,
        mut types: Vec<BasicMetadataTypeEnum<'ctx>>,
    ) -> Vec<BasicMetadataTypeEnum<'ctx>> {
        if self.located.contains(key) {
            types.extend(self.location_types());
        }
        types
    }

    /// Records that `function`, declared for `key`, takes the hidden
    /// parameters when `key` is marked.
    pub(super) fn mark_located(&mut self, key: &str, function: FunctionValue<'ctx>) {
        if self.located.contains(key) {
            self.located_functions.insert(function);
        }
    }

    /// The place a call at source offset `at` passes to a marked callee:
    /// the current function's own place when it is marked, else `at`'s.
    pub(super) fn place(&mut self, at: usize) -> [BasicValueEnum<'ctx>; 3] {
        if let Some((function, place)) = self.location
            && Some(function) == self.function
        {
            return place;
        }
        let file = self.file_name(at);
        let (line, col) = self.source.line_col(at);
        let i64_type = self.context.i64_type();
        [
            file.into(),
            i64_type.const_int(line as u64, false).into(),
            i64_type.const_int(col as u64, false).into(),
        ]
    }
}
