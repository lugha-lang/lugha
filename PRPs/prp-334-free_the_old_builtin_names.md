## FEATURE: A module may declare a function named like one of the old built-ins (`read_line`, `println`, `exit`, …); a milestone of v18 (318)

**Status:** approved 2026-12-05. Asked for by the user (2026-12-05), after a review from a project written in Lugha: "A function named `read_line` clashed with a built-in."

## OBJECTIVE
A program's own function takes the name it wants:

```lugha
struct Tape { lines: string[] }

fun read_line(t: Tape, i: i64): string = t.lines[i];

fun main(console: Console) {
    let t = Tape { lines: ["first", "second"] };
    console.println(read_line(t, 1));
}
```

prints `second`. Today `fun read_line` is E0302 ("`read_line` is the name of a built-in function"). A program without its own `read_line` that calls `read_line()` is still E0471, whose help says to take a `Console`.

## CONTEXT
- **Read first:** the spec's "Gone from programs" paragraph (section 4: "the names stay reserved (E0302)") and its built-in names paragraph (section 2); the ledger's INT-21 ("a built-in name is reserved exactly when syntax depends on it … every other prelude name may be declared by a module, its own hiding the built-in there"); `src/check/env.rs` (`is_intrinsic`, the declaration check), `src/check/entry.rs` (`AMBIENT`), `src/check/input.rs` (`INPUT`), `src/check/call.rs` (a module's own function already wins over an intrinsic at the call); E0302's and E0471's pages.
- **Creates:** cases in `tests/programs/capabilities/own_builtin_names/`.
- **Changes:** the declaration check; the spec (the "Gone from programs" sentence, §11 row 318, the change list); E0302's page (its built-in example becomes `panic`); CHANGELOG.
- **Decisions:** none open. It applies INT-21 to the 15 names, which no syntax depends on.

## REQUIREMENTS

### Must Do
- **The 15 names are free to declare as functions in a program's module:** `print`, `println`, `eprint`, `eprintln`, `read_line`, `read_stdin_bytes`, `flush`, `read_file`, `write_file`, `append_file`, `read_bytes`, `write_bytes`, `append_bytes`, `args`, `exit`. Any signature, `public` or not, generic or not.
- **A call reaches the module's own function**, or one imported by name (`import tape { read_line };`), exactly as any function; it takes no capability.
- **Without one, a call is E0471 as today**, with its help naming the capability's method.
- **The prelude and std are unaffected:** their own calls still reach the intrinsics, and a program's `println` never changes what `console.println` does.

### Must NOT Do
- **The other intrinsics** (`panic`, `debug`, `swap`, `format`, `parse_i64`, `to_string`, `include_str`, the assertions, …): still callable from programs, so declaring one stays E0302.
- **Methods, constants and locals:** already free (`Console.println` is a method; `let println = 1` and `const exit` compile today).

## DESIGN
- **Checker.** The declaration check in `env.rs` reports E0302 for a name in `AMBIENT` only inside a bundled module (the prelude and std), where the intrinsic is live; in a program's module the name is an ordinary function name. Several of the 15 are also in `INPUT` (`read_line`, `args`, `exit`, …): the `AMBIENT` exemption comes first. Nothing changes at the call: `call.rs` already looks up the module's functions before the intrinsics and makes `println(x)` E0471 only when none is found.
- **Codegen:** none; the function is an ordinary `lugha_fn_<module>/read_line`.
- **Diagnostics:** no new code. E0302's message for the remaining intrinsics stays "`panic` is the name of a built-in function".
- **Breaking:** none; programs that compiled still do, with the same meaning.
- **Security:** none: a program's own `println` can't reach the console without a capability, since its body needs one to print.
- **Decisions made in discovery (mine, for review):**
  1. **Exactly the 15 `AMBIENT` names:** the ones a program can no longer call, kept reserved only for migration help; every intrinsic a program still calls stays reserved, as INT-21 has it.
  2. **E0471's help kept** where no own function exists: the help is what the reservation was for, and it doesn't need the reservation.

## TESTS
- [ ] **Checker units** (`src/check/env.rs`): `fun println() {}` in a program is clean (replacing the E0302 expectation); `fun panic() {}` is still E0302; a call of a declared `read_line` type-checks against its signature; `println("x")` without one is still E0471.
- [ ] **Programs** (`tests/programs/capabilities/own_builtin_names/`): `own.la` (the OBJECTIVE); `imported/` (a module's `public fun exit(code: i64): string` imported by name and called); `e0471.la` (`println("hi")` without one, `.stderr`).
- [ ] **E0302's page:** its examples checked by hand with `lughac check`.

## ACCEPTANCE
- [ ] The OBJECTIVE program prints `second`; existing programs unchanged (CI's suites).
- [ ] `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean; the touched unit tests and the new cases pass.
- [ ] Spec (section 4's sentence, §11 row 318, the change list), E0302's page and CHANGELOG updated.

## BUILT
- **Externs too:** `extern fun print(x: i32);` binds C's own `print` now; the extern test that expected E0302 uses `panic`, still reserved.
- **Stale tests turned:** the checker units that asserted the reservation (`access.rs`, `input.rs`, `entry.rs`, `env.rs`) now assert the names are free; `tests/fs_time.rs`'s `flush_is_a_built_in_name` became `a_program_may_declare_its_own_flush`, which runs one.
- **E0302's page** uses `panic` for the reserved example and says the old names are free.
