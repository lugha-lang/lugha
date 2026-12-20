## FEATURE: The rest of C's calls in `--via=mir` builds: `extern struct`s by value, `out`/`ptr`/`mut` parameters, arrays passed to C, callbacks (`direct`, `spawned`, `realtime`, with `data` and `release`), `blocking` externs, and methods on `extern type`s.

This becomes milestone 386.

## OBJECTIVE
`--via=mir` builds call plain C functions, but stop at any other C call (`unsupported in MIR: a C function taking callbacks, pointers or arrays`, exit 2):

```lugha
extern struct LDiv { quot: c_long, rem: c_long }
extern fun ldiv(a: c_long, b: c_long): LDiv;
extern fun frexp(x: f64, out exp: i32): f64;
extern blocking fun usleep(us: u32): i32;

fun main(console: Console) {
    let d = ldiv(1000000000000, 7);
    console.println("{d.quot} {d.rem}");
    let mut e: i32 = 0;
    let m = frexp(48.0, out e);
    console.println("{m} {e}");
    console.println(usleep(1000));
}
```

```
$ LUGHA_RC_REPORT=1 lughac run --via=mir c.la
142857142857 1
0.75 6
0
rc: … 0 live
```

**Measured before writing,** with a temporary patch (reverted). A temporary switch also sent every build of these test files through the MIR, their own C files linked:
- **Pass whole:** `tests/callbacks.rs` (12 of 12), `blocking_externs` (5 of 5), `c_strings` (6 of 6), `extern_structs` (6 of 6), `pinned` and `scope_callbacks`.
- **Pass but for what this PRP leaves out:**
  - `out_params`: 4 of 5. The fifth indexes through a type's own `index`, one of the MIR's non-C gaps.
  - `c_arrays`: 2 of 3. The third builds an `extern union`.
  - `foreign_threads`, `rings`, `c_memory` and `c_sized` fail only on views of C's memory (`CPtr.view`, `MutView`), on `--shared` libraries, or on both.
- **The default build:** its IR is byte-for-byte the same for all 649 suite programs.

The measuring found three bugs in what the MIR already builds. They are fixed here, since each sits in the path of C's values (see DESIGN):
- an `extern struct`'s `c_long` field read as the wrong type, and printed `true`;
- an `Option` of a handle inside a struct or array matched wrongly, and in one case read freed memory;
- a method on an `extern type` didn't lower.

## CONTEXT
- **Read first:**
  - `src/codegen/function.rs` (`call`): an extern with a plan or a `c_sig` goes through `callback_arguments`, then `c_sig_call` or a plain call, then `write_outs`.
  - `src/codegen/callbacks.rs` (`callback_arguments`): each written argument is converted, then laid out by the plan. Callbacks become C entries (`static_entry`, `trampoline`), the closure is pinned for `data`, and `release` is `lugha_rt_cb_release`.
  - `src/codegen/out_params.rs`: `out`/`ptr`/`mut` slots of C's type, written back after the call; arrays pass their first element's address, a `mut` one made unique first.
  - `src/codegen/c_calls.rs` (`c_sig_call`): structs by value by each target's C rules.
  - `src/codegen/c_stack.rs`: a `blocking` extern's declaration is marked, and the C-stack pass sends its calls to a helper thread. A MIR build already runs this pass.
  - `src/mir/lower_externs.rs`, `src/codegen/from_mir/externs.rs`: the plain calls.
- **Changes:**
  - `lower_externs.rs` lowers an extern's written arguments by the checker's plan (`checked.c_params`).
  - `from_mir/externs.rs` emits slots, array addresses, the plan's layout and C's struct rules.
  - Codegen's halves: `planned_arguments` (the plan's layout from converted values), `pointer_slot`/`fill_c_slot`/`from_c_slot` (one pointer parameter's slot), `first_element` (an array's address).
- **Spec:** no language change. The spec gets a §11 row 386, a "Changes" line, and the `--via` row's list.
- **Decisions:** decision 248's slices. No new decision is needed.
- **Security:** no change to which packages may run C (the `ffi` permission), to linking, to `[link]`, to the C-stack pass or to how callbacks enter Lugha from C's threads. The MIR build reuses codegen's entries, pinning and release for callbacks, and its helper thread for `blocking`. No `unsafe`.

## REQUIREMENTS

### Must Do
- **`extern struct`s by value,** as arguments and results, pass by the target's C rules, codegen's `c_sig_call`: in registers, split, `byval` or in memory.
- **Pointer parameters:**
  - `out place` gives C a zeroed slot of C's type;
  - `ptr e` gives C a slot holding `e`;
  - `mut place` gives C a slot holding the place's value.
  - After the call, each `out` and `mut` slot is stored into its place, left to right, as the default build does. `bool` is a byte, an `Option` of a handle a nullable pointer, and C's integers are narrowed (panicking at the argument) and widened back.
- **Arrays:** `xs: T[]` passes its first element's address. `mut xs: T[]` makes the array the caller's own first, so no copy sees what C writes.
- **Callbacks:**
  - `direct`, `spawned` and `realtime` callbacks, with or without `data`, and `release`, become the default build's own C entries: static entries for callbacks without `data`, otherwise trampolines with the closure pinned.
  - A `realtime` callback reserves its thread record first.
- **`blocking` externs** run on the helper thread through the C-stack pass, as in the default build.
- **Methods on an `extern type`** (`impl W { fun id(self): i64 = … }`) lower as methods with a handle receiver.
- **Values C's types reach:**
  - a field of C's own integer type reads as Lugha's `i64`/`u64`;
  - an `Option` of a handle held in a struct, enum, array or `Ref` (a nullable pointer in memory) is matched and passed from a copy in its own form.
- **What stays a gap** stops at its place, exit 2: views of C's memory, `extern union` literals, and indexing through a type's own `index`.

### Must NOT Do
- No change to codegen's output, the default build, the runtime, the checker, linking or the `ffi` permission.
- No `--shared` builds with `--via=mir`, and no package builds into `target/` (both stay refused). A package's program builds with `-o`, which is how the tests link their own C files.
- No new crate, `unsafe`, E-code or runtime function.

## DESIGN
- **Judgement calls, for review:**
  1. **`out`, `mut` and `mut` array arguments are lent places,** in the call's existing `mutable` list, which Lugha's own `mut` arguments use. The verifier, the liveness pass and the unwinder already treat a lent place as read and written. An `out` place always holds a value (a variable starts with one), so treating it as read too loses nothing. `ptr e` and plain arrays are ordinary operands.
  2. **The MIR carries no C layout.** The emitter reads the extern's plan and signature, as codegen does, and calls codegen's halves for slots, entries, pinning and struct rules. One place decides each C rule, for both builds.
  3. **`blocking` needs no MIR change:** codegen's shared declaration marks it, and the C-stack pass, which a MIR build already runs, does the rest.
  4. **C's integers in the MIR are Lugha's `i64`/`u64`.** The MIR's types follow what Lugha code sees. Memory keeps C's width: compiled code narrows on store and widens on load, as codegen's `stored_form`/`loaded_form` do.
  5. **An `Option` of a handle in memory is read from a copy,** made where the emitter takes such a place's address (for a match, a payload, or a pointer argument). That is the same conversion codegen makes when it loads one, without the MIR knowing the memory form.
  6. **`extern union`s and views wait.** A union's fields share one place in memory, and views are a type of their own with bounds and alignment checks. Each is a slice of its own.
- **Tests linking C files** build a package's program with `--via=mir -o`, then run it. The default build runs the same package for comparison.
- **File sizes:** `src/codegen/out_params.rs` stays under 500 (about 200). `from_mir/externs.rs` grows to about 120 lines.

## TESTS
- [x] `codegen/from_mir` unit tests:
  - an extern returning `ldiv`'s struct calls through C's rules for x86-64, and for 32-bit ARM (in memory);
  - `out` passes a zeroed slot, and stores it back after the call;
  - `mut` stores back, `ptr` doesn't;
  - a `mut` array is made unique before C gets its address;
  - a `blocking` extern's call goes through `lugha_rt_c_blocking`;
  - a callback with `data` pins its closure and passes a trampoline.
- [x] MIR tests:
  - an `out`/`mut` argument prints as a lent place;
  - a `ptr` argument is an operand;
  - a method on an `extern type` lowers with a handle receiver;
  - a `c_long` field has type `i64`;
  - a view, an `extern union` literal and indexing through `index` stay unsupported at their places.
- [x] Integration tests (`tests/mir_build_c.rs`), at `-O0` and `-O2` with objects counted, each matching the default build's stdout and exit code with `0 live`:
  - the OBJECTIVE's program (libc only);
  - a package with its own C file: structs by value both ways, `out`/`ptr`/`mut` of numbers, `bool`, `Option` handles and structs, arrays read and written;
  - a package with its own C file: `direct`, `spawned` and `realtime` callbacks, with and without `data`;
  - an `Option` of a handle held in a struct, an array, an enum and a `Ref`, matched and passed.
- [x] The sweep: every lowered program compiles and matches.

## ACCEPTANCE
- [x] The sweep builds every lowered program, all matching on stdout, exit code, counting and stderr, at `-O0` and `-O2`, none with a live count above the default build's.
- [x] These pass:
  - `cargo test --lib codegen:: mir::`;
  - `--test mir_build --test mir_build_c --test mir --test comments --test emit_mir`;
  - the default build's own C tests (`--test callbacks --test out_params --test extern_structs --test blocking_externs --test c_arrays`);
  - `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean;
  - the default build's IR is unchanged (diffed over the suite).
- [x] Records updated:
  - the spec's §11 row 386, "Changes" line and `--via` row;
  - CHANGELOG;
  - TODO;
  - `skill/SKILL.md`'s `milestone:`;
  - decision 248's record.

## CHANGES DURING THE BUILD
- **A shared helper:** the kinds of an extern's written parameters (its plan without `data` and `release`) are `mir::written_kinds`, read by both the lowering and the emitter.
- **Names:** a pointer parameter's slot is `pointer_slot` (`c_slot` was taken by the struct rules), and what C left in it is `c_slot_result` (clippy's naming rule for `from_*` methods).
- **The gap test:** the command-line test `what_isnt_compiled_yet_stops_the_build` used a `blocking` extern, which now builds. It uses a view of C's memory instead.
- **The unit tests' slots:** a `mut` array's copy shows as the runtime's second allocation before C's call, since `own` is compiled inline.
- **Measured:**
  - **The sweep:** all 485 lowered programs build, all matching at `-O0` and `-O2` on stdout, exit code, counting and stderr. They allocate 6,029,188 objects against codegen's 6,040,657, and copy 24,444 shared arrays against 24,476.
  - **The default build:** its IR is byte-for-byte the same for all 649 suite programs.
  - **Its own C tests** pass unchanged: `callbacks` (12), `out_params` (5), `extern_structs` (6), `blocking_externs` (5) and `c_arrays` (3).

## NEXT, NOT IN THIS PRP
- Views of C's memory (`CPtr.view`, `View`, `MutView`) and `extern union`s.
- `--shared` libraries and exports (`Held` among them) with `--via=mir`.
- The other 11 programs the MIR doesn't lower, indexing through `index` among them.
