## FEATURE: Plain C calls in `--via=mir` builds: an `extern fun` taking and giving numbers, `bool`, strings, C's own integers, handles and `Option`s of them, called as the default build calls it; `==` and `!=` on handles; and `derive.address` in a `for handle` block.

This becomes milestone 385.

## OBJECTIVE
`--via=mir` builds stop at the first C call (``unsupported in MIR: a call of `strlen` ``, exit 2). 8 suite programs call C, and none build this way.

```lugha
extern fun strlen(s: string): c_size;
extern fun labs(x: c_long): c_long;
extern fun strerror(n: i32): string;
extern fun getenv(name: string): Option<string>;
extern "malloc" fun c_malloc(n: u64): CPtr;
extern fun free(p: CPtr);

fun main(console: Console) {
    console.println(strlen("héllo"));
    console.println(labs(-42));
    console.println(strerror(0));
    console.println(getenv("NO_SUCH_VARIABLE").is_none());
    let (p, q) = (c_malloc(16), c_malloc(16));
    console.println("{p == p} {p != q}");
    free(p);
    free(q);
}
```

```
$ LUGHA_RC_REPORT=1 lughac run --via=mir c.la
6
42
Success
true
true true
rc: … 0 live
```

**Measured before writing,** with a temporary patch (reverted):
- **The sweep:** all 485 lowered programs compile from the MIR, up from 477. All match the default build on stdout, exit code, counting and stderr, but one, `collections/growable_arrays/segv_from_c.la`. That one differs only in the sweep's own reading: the program dies by `SIGSEGV`, and the sweep read that as `-1`, where `lughac run` and the case's `.exit` give 139.
- **Totals:** 6,029,178 objects allocated against codegen's 6,040,655; 24,444 shared arrays copied against 24,476.
- **The default build:** its IR is byte-for-byte the same for all 649 suite programs.

## CONTEXT
- **Read first:**
  - `src/codegen/function.rs` (`call`, `arguments`): an extern's arguments are converted to C's (`c_string`, `nullable_to_c`, `c_int_out`), called through its own declaration or, for a renamed extern sharing a C function, its own C type (`call_site_abi`), and its result converted back (`value_from_c`).
  - `src/codegen/declare.rs` (`declare_functions`): externs are declared with C's attributes, and `blocking` and `pinned` marks for the C-stack pass.
  - `src/codegen/c_stack.rs`: after lowering, every call of a C function runs on the C stack, so a MIR build gets that without asking.
  - `src/mir/system.rs` (`needs_system`): the interpreter refuses a program that would reach the system before running any of it.
- **Changes:**
  - The MIR gets `Callee::Extern { key, at }` (C's function by key, each argument's offset), `Ty::Handle(key)` (an `extern type`'s handle or `CPtr`, never counted) and `Rvalue::Address`.
  - A new `src/mir/lower_externs.rs` lowers the calls, handle comparisons and `derive.address`.
  - A new `src/codegen/from_mir/externs.rs` emits the calls.
  - Codegen's code is split into halves both builds share: `to_c` (one argument's conversion), `call_signature` (the call itself) and `declare_function` (one item's declaration).
  - `emit_ir_from_mir` and `emit_object_from_mir` take the program's units, so the MIR build can declare its externs.
- **Spec:** no language change. The spec gets a §11 row 385, a "Changes" line, and the `--via` row's list.
- **Decisions:** decision 248's slices. No new decision is needed.
- **Security:** no change to which packages may run C (the `ffi` permission, checked before any code is made, on both routes), to linking, to `[link]`, or to the C-stack switch. The MIR build calls only the C functions a program declares, as the default build does. No `unsafe`.

## REQUIREMENTS

### Must Do
- **Plain externs:** a call of an `extern fun` with no callbacks, pointer parameters or arrays (no entry in the checker's plans), no `extern struct` by value, and not `blocking`, compiles from the MIR. Each argument is converted as the default build converts it:
  - a `string` passes its bytes;
  - an `Option` of a handle or of a `string` passes a nullable pointer;
  - C's own integers are narrowed, panicking at the argument's place where C's type is narrower (32-bit targets, Windows).
- **Results** come back as the default build gives them: C's text copied into a counted string, a nullable pointer as an `Option`, C's integers widened. Renamed externs (`extern "malloc" fun c_malloc`) call through their own C type when they share a C function.
- **Handles:** `extern type`s and `CPtr` are MIR values that are never counted. `==` and `!=` compare their pointers, and `derive.address(h)` gives a handle's address as a `u64`, so a handle can be a map key or hashed.
- **The interpreter** runs no C: a program calling C "needs the system" (``a call of C's `strlen` in `main` ``), as programs taking `Fs` do, and is never run.
- **What stays a gap** stops the MIR's lowering at its place (exit 2), each with its own message:
  - `blocking` externs;
  - externs taking callbacks, pointers or arrays;
  - externs taking or giving a struct.
- **The sweep reads signals as `lughac run` does:** a program killed by a signal exits 128 plus the signal's number, so `segv_from_c.la` compares as its `.exit` says.

### Must NOT Do
- No change to codegen's output, the default build, the runtime, the checker, linking or the `ffi` permission.
- No `--shared` or package builds with `--via=mir`: both stay refused, so a C file from `[link]` can't take part yet.
- No new crate, `unsafe`, E-code or runtime function.

## DESIGN
- **Judgement calls, for review:**
  1. **The MIR names C's function, not its types.** `Callee::Extern` carries only the key and the arguments' places. Lugha sees C's integers as `i64`/`u64` (`Type::CInt` never types an expression), so the MIR's operands are Lugha values, and compiled code converts them by the extern's declared signature, codegen's own `Signature`. One place decides each conversion, for both builds.
  2. **Handles are a MIR type of their own** (`Ty::Handle`), not `Resource`: a resource is counted by the runtime, a C handle is never counted.
  3. **Handle equality reuses `Rvalue::Same`**, the pointer comparison of channels and boxes, with a `not` for `!=`. `derive.address` is a new `Rvalue::Address`, since nothing in the MIR turned a pointer into a number.
  4. **The MIR build gets the program's units,** to declare externs through codegen's own `declare_function` (C's attributes, `blocking`/`pinned` marks, shared C functions). The alternative, a declaration made from the MIR, would duplicate the per-target C rules.
  5. **The sweep's exit code for a signal** becomes 128 plus the signal's number, the code `lughac run` and the suite's `.exit` files give. That is a fix to the test harness, not to either build.
- **The gap tests:** the command-line test `what_isnt_compiled_yet_stops_the_build` used an extern call as its example. It switches to a `blocking` extern, which this PRP leaves unsupported.
- **File sizes:** `src/mir/lower_expr.rs` reaches 500 lines (the extern hook is 3 lines); the rest goes in the new files.

## TESTS
- [x] `codegen/from_mir` unit tests:
  - an extern call converts a string to its bytes, calls the C symbol and copies C's text back (`lugha_rt_str_from_c`);
  - a renamed extern calls its C symbol;
  - a `c_long` argument is narrowed with `lugha_rt_panic_c_int` on 32-bit ARM, as the default build does;
  - `derive.address` is a `ptrtoint`.
- [x] MIR tests:
  - an extern call prints as `call c.strlen(…)`, its arguments borrowed;
  - handle `==`/`!=` print as `same`;
  - a program calling C needs the system (`needs_system`);
  - `blocking`, callback and struct externs stay unsupported at their places.
- [x] Integration tests (`tests/mir_build_c.rs`), at `-O0` and `-O2` with objects counted and freed ones poisoned, each with the default build's stdout, exit code and `0 live`:
  - the OBJECTIVE's program;
  - a handle as a map key, hashed through `derive.address`;
  - a death by signal from C (`raise(11)`), exit 139.
- [x] The sweep: all 485 programs compile and match.

## ACCEPTANCE
- [x] The sweep builds all 485 lowered programs, all matching on stdout, exit code, counting and stderr (warnings aside), at `-O0` and `-O2`, none with a live count above the default build's.
- [x] These pass:
  - `cargo test --lib codegen:: mir::`;
  - `--test mir_build --test mir_build_c --test mir --test comments --test emit_mir`;
  - `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean;
  - the default build's IR is unchanged (diffed over the suite).
- [x] Records updated:
  - the spec's §11 row 385, "Changes" line and `--via` row;
  - CHANGELOG;
  - TODO (plain extern calls off the list);
  - `skill/SKILL.md`'s `milestone:`;
  - decision 248's record.

## CHANGES DURING THE BUILD
- **A cleanup no call reaches:** `strlen(strerror(0))` failed LLVM's verifier (`ResumeInst needs to be in a function with a personality`). The MIR gives a C call a cleanup path, since a C integer's narrowing may panic. On a 64-bit target nothing in the call can, so no landing pad is made, and the cleanup's `resume` was left in a function without a personality. `invokes` now gives the personality to a function with a block ending in `resume` too, as it does one with a landing pad. LLVM then drops the unreached cleanup. The default build never has such a function, so its IR doesn't change.
- **A handle's debug form:** a `Map<CPtr, …>` carries its key's debug form (for a missing key's panic), so a handle shows as `<CPtr>`, as in the default build.
- **A name:** codegen's argument conversion is `argument_to_c` (clippy's naming rule for `to_*` methods).
- **Measured:** all 485 lowered programs build, all matching at `-O0` and `-O2` on stdout, exit code, counting and stderr (warnings aside). They allocate 6,029,178 objects against codegen's 6,040,655 and copy 24,444 shared arrays against 24,476. The interpreter's sweep: 456 programs run and match, 36 lower but need the system. The default build's IR is the same for all 649 suite programs, but for `text/printing_anything/anything.la` and `more.la`, whose string constants are numbered differently from run to run of the same binary (recorded in TODO).

## NEXT, NOT IN THIS PRP
- The rest of C, PRP-402: `extern struct`s by value, `out`/`ptr`/`mut` parameters, arrays to C, callbacks, `blocking` externs and `Held`.
- The other 11 programs the MIR doesn't lower: a program's own `Console`, a hand-written `impl Debug`, indexing through `Index`, interface methods across modules, constant patterns and operators on `()`.
