## FEATURE: `@caller_location` in the MIR: a marked function's panics report its caller's place in `--via=mir` builds and in the interpreter, and the sweep's `NO_PLACE` list goes.

This becomes milestone 383.

## OBJECTIVE
`--via=mir` builds 472 suite programs that match the default build on stdout, exit code, counting and stderr, except 10 cases, all `@caller_location` panics: `unwrap`, `expect`, `assert`, `assert_eq`, `assert_ne`, and a program's own marked functions. The MIR passes no caller's place, so they report `1:1` or nothing.

```lugha
@caller_location
fun positive(n: i64): i64 {
    if n <= 0 {
        panic("{n} isn't positive");
    }
    n
}

@caller_location
fun checked(n: i64): i64 = positive(n);

fun main(console: Console) {
    console.println(positive(3));
    console.println(checked(-1));
}
```

```
$ lughac run --via=mir located.la
3
panic: -1 isn't positive at located.la:14:21
```

Today the second line is `panic: -1 isn't positive`, with no place.

**Measured before writing,** with a temporary patch (reverted): all 10 `NO_PLACE` cases match the default build's stderr. With `NO_PLACE` emptied, the sweep builds 472 programs, all matching on everything, and they still allocate 5,995,148 objects and copy 24,433 arrays, as before. One MIR unit test changes: it pinned that `unwrap` reports no place.

## CONTEXT
- **Read first:**
  - `src/codegen/located.rs`: the default build's three hidden parameters (file, line, column) and how a marked function passes its own on;
  - `src/check/located.rs`: which functions are marked; a marked one can't be a value, an interface's item or a derive block's (E0210, E0406), so it is only ever called directly;
  - `src/mir/lower.rs` (`located`), `lower_calls.rs` (`call_instance`, `method_call`), `lower_expr.rs` (`panic`), `lower_maps.rs` (`m[k]`'s missing key).
- **Changes:** the lowering only. A marked body gets a hidden last parameter; a direct call of a marked function passes one more argument. The interpreter and `from_mir` need nothing new, since the parameter is an ordinary `string`.
- **Spec:** no language change. The spec gets a §11 row 383 and a "Changes" line.
- **Decisions:** decision 248's slices. No new decision is needed.
- **Security:** none touched.

## REQUIREMENTS

### Must Do
- **A marked function's body takes its caller's place** as a hidden last parameter, `$place`.
- **A direct call of a marked function passes the place:**
  - for a function, the call's start; for a method, its name's start, as the default build takes them;
  - inside a marked function, its own `$place`, so a chain of marked calls reports the first unmarked caller.
- **Its panics report that place:** `panic(m)` in a marked function. (`m[k]` with a missing key reports its own `[`, as the default build does: see CHANGES.)
- **`NO_PLACE` goes:** the sweep compares every case's stderr, except build warnings.
- **The interpreter** reports the same places, since it runs the same MIR.

### Must NOT Do
- No change to codegen's output, the default build, the runtime, or the checker.
- No new crate, `unsafe`, E-code or runtime function.

## DESIGN
- **Judgement calls, for review:**
  1. **One hidden `string`, not three values:**
     - The MIR's panics already carry their place as text: ` at file:line:col` added to the message. So the hidden parameter is that text.
     - The default build passes three values (a C string, a line and a column) because its runtime prints them.
     - One string keeps the MIR's form, and neither the interpreter nor `from_mir` changes.
     - A call site's text is a constant string: no allocation (measured: counts unchanged).
  2. **The parameter is named `$place`** (a name no program can write), and `--emit=mir` prints it as a marked body's last parameter, as it prints any.
  3. **A method's place is its name's,** a function's the call's start, as the default build takes them. `m[k] = v` reaches the map's `insert` through the method path, with the place's start, matching the default build.
  4. **The copy report inside a marked function** still names the write's own place, not the caller's as the default build does. That only touches `LUGHA_COPY_REPORT`'s listing of where copies happened, which nothing compares. Its totals don't change.
- **How it's carried:** `Lowerer::located` becomes the hidden parameter's local, `Option<Local>` instead of `bool`. A method call records its name's offset for `call_instance`, which adds the argument when the callee is marked.

## TESTS
- [x] MIR tests:
  - a marked function's body has `$place` last;
  - a call passes ` at test.la:l:c` as a constant, or its own `$place` inside a marked function;
  - the interpreter's panic names the caller;
  - the old test pinning "no place" now pins the caller's place.
- [x] Integration tests (`tests/mir_build_located.rs`), at `-O0` and `-O2`, each with the default build's stdout, stderr and exit code:
  - the OBJECTIVE's program;
  - `unwrap` on `None` and on `Err`;
  - a marked method;
  - `assert_eq`;
  - `m[k]` with a missing key inside a marked function, at its own `[`.
- [x] The sweep: every case's stderr compared, `NO_PLACE` gone.

## ACCEPTANCE
- [x] The sweep builds 472 programs, all matching on stdout, exit code, counting and stderr (warnings aside), at `-O0` and `-O2`.
- [x] These pass:
  - `cargo test --lib codegen:: mir::`;
  - `--test mir_build --test mir_build_located --test mir_build_places --test mir --test comments --test emit_mir`;
  - `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- [x] Records updated:
  - the spec's §11 row 383 and "Changes" line;
  - CHANGELOG;
  - TODO (`@caller_location` off the list);
  - `skill/SKILL.md`'s `milestone:`;
  - decision 248's record.

## CHANGES DURING THE BUILD
- **A missing key reports its own place:** the PRP said `m[k]` with a missing key inside a marked function would report the caller's place. The default build reports the `[` itself there (`at main.la:2:51`), so the MIR does too. Before this, the MIR gave such a panic no place at all. A test pins it.
- **Measured:** 472 programs build, all matching at `-O0` and `-O2` on stdout, exit code, counting and stderr (warnings aside), with `NO_PLACE` gone. They allocate 5,995,157 objects against codegen's 6,006,485 in this run (both totals move by a few from run to run, as the concurrent programs' do), and copy 24,433 shared arrays against codegen's 24,465, unchanged.
- **The body's lowering takes the mark as an argument:** `function()` is handed a body's name, which for a generic instance (`unwrap<i64>`) isn't the checker's key, so the caller passes whether the key is marked.

## NEXT, NOT IN THIS PRP
- `Weak` (5 programs), then extern C and `Held`; then measure speed, size and retains at run time against codegen.
