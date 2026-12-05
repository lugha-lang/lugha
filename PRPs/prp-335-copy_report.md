## FEATURE: `LUGHA_COPY_REPORT=1` lists, at exit, the copies a program's writes made of shared values, by source place; a milestone of v18 (319)

**Status:** approved 2026-12-05. Asked for by the user (2026-12-05), after a review from a project written in Lugha: "`books.records()` returned the whole ledger by value and silently copied it every tick, which slowed tests until I added delegating methods."

## OBJECTIVE
A program whose writes copy shared values says where, when asked:

```lugha
struct Ledger { records: i64[] }

impl Ledger {
    fun records(self): i64[] = self.records;
    fun add(mut self, x: i64) { self.records.push(x); }
}

fun main(console: Console) {
    let mut start: i64[] = [];
    for i in 0..100000 {
        start.push(i);
    }
    let mut books = Ledger { records: start };
    let mut seen = 0;
    for tick in 0..100 {
        let view = books.records();
        books.add(tick);
        seen += view.len;
    }
    console.println(seen);
}
```

```text
$ LUGHA_COPY_REPORT=1 lughac run ledger.la
10004950
lugha: copies made by writes to shared values: 100, 10004950 items
  100 × 10004950 items  ledger.la:5:39
```

The line points at the write (`self.records.push(x)`), which copied the array 100 times because `view` still held it. Without the variable the program prints only `10004950` and runs as fast as today.

## CONTEXT
- **Read first:** the spec's "Value semantics" and "Array copies" (section 4: copies are shared until written) and the runtime's reports (`LUGHA_RC_REPORT`, section 9); `src/codegen/cow.rs` (`own`, the one place an array is unshared before a write; its copy branch is already cold), `src/codegen/rc_objects.rs` (`rc_own_box`, the same for an interface value's box), `src/codegen/channels.rs` (`location`), `src/codegen/located.rs` (`@caller_location`'s hidden place parameters); `runtime/memory/rc.c` (`lugha_rc_start`, `rc_report`), `runtime/memory/cycle_sites.c` (a table of places); `src/prelude/maps.la`, `sets.la` (maps and sets are prelude structs over arrays).
- **Creates:** `runtime/memory/copy_report.c` (the table and the report); `tests/copy_report.rs`.
- **Changes:** `own` and `rc_own_box` (a call on the copy branch); the prelude's map and set writers (`@caller_location`); the runtime's fragment list; the spec (section 9's environment variables, §11 row 319, the change list); the skill (the values page: what copies and how to see it); CLAUDE.md's command list; CHANGELOG.
- **Decisions:** none open. Value semantics are unchanged.

## REQUIREMENTS

### Must Do
- **`LUGHA_COPY_REPORT=1`**, read at start (as `LUGHA_RC_REPORT`), makes the program print to stderr at exit, after its own output: a total line, then one line per source place, most items first: `<count> × <items> items  <file>:<line>:<col>`.
- **What counts:** every copy made because a write found its array (or interface value's box) shared: `a[i] = v`, `push`, `pop`, a `mut self` method's changes, `for x of mut a`, a hoisted loop's unsharing, and the same inside maps and sets. "Items" is the copied array's length (for a box, 1).
- **The place is the program's:** a copy inside a map's or set's writer (`m[k] = v`, `insert`, `remove`, …) is reported at the program's call, through `@caller_location` on those writers; any other copy inside the prelude or std is reported at its own line there.
- **At most 20 places** are listed, then `… and N more places`.
- **Off by default:** without the variable (or with any other value) nothing is recorded or printed. With it, a run's output and exit code are unchanged except for the stderr lines.
- **Every exit prints it** that `LUGHA_RC_REPORT` covers: `main` returning, `exit`, a panic.
- **Tests too:** under `lughac test`, each test's process prints its own report to its stderr.

### Must NOT Do
- **A compile-time warning** for writes that may copy: whether a value is shared is known only when the program runs.
- **Changing what copies:** no new borrowing, views or moves; this only reports.
- **WebAssembly modules:** a module has no environment or stderr; the calls are compiled out for `wasm32-unknown-unknown`.
- **Naming the other holder** (`view` above): the runtime knows the count, not who holds it.

## DESIGN
- **Codegen.** In `own` and `rc_own_box`'s copy branch, a call `lugha_rt_copy_note(file, line, col, items)`. The place is the write's source offset (passed down from the place being written; `own_place` has the path's span), or, inside a function marked `@caller_location`, the hidden place it was given. The call sits on the cold branch, so the hot path is unchanged.
- **Runtime** (`copy_report.c`, joined after `rc.c`): `lugha_copy_start()` reads the variable; `lugha_rt_copy_note` returns at once when it is off; when on, it adds to a table keyed by `(file, line, col)` under a mutex (copies are rare and already cost a clone); `atexit` prints the report.
- **Prelude.** `@caller_location` on `Map`'s and `Set`'s writers that may unshare (`set_index`, `insert`, `remove`, `clear` and kin). It adds three constant arguments to each call; `bench/run.py wordfreq --runs 5` before and after must stay within noise (2%), else the marking is dropped and map copies report the prelude's line (stated in the docs).
- **Diagnostics:** none new.
- **Breaking:** none.
- **Security:** none: the variable only adds lines to the program's own stderr; no file, network or process access.
- **Decisions made in discovery (mine, for review):**
  1. **A report at run time, not a warning or a language change:** a measurement tells the writer exactly which write copied; borrowed views or `Ref` everywhere would add a concept to every signature for a cost one line of output explains.
  2. **A variable of its own, not `LUGHA_RC_REPORT=3`:** a different question (where time goes, not what leaks), useful on its own.
  3. **Map and set copies at the program's call**, through the existing `@caller_location`, gated on the benchmark.
  4. **Items, not bytes:** the length is what the writer can relate to their data; the element size is in the type.

## TESTS
- [ ] **Integration** (`tests/copy_report.rs`): the OBJECTIVE program with the variable reports `100 × … items` at the `push` line, and without it prints no report; a view that ends before the write reports no copies; a copy in `m[k] = v` on a shared map reports the program's line; an interface value written while shared reports once; more than 20 places list 20 and `… and N more places`; a panic after copies still prints the report; output and exit code are otherwise unchanged.
- [ ] **Runtime unit** (C, through the harness as `rc.c`'s are, if one exists for reports): the table orders by items.
- [ ] **Benchmark:** `wordfreq` before and after, recorded in the PRP's BUILT notes.

## ACCEPTANCE
- [ ] The OBJECTIVE run prints the report shown (counts exact, place exact).
- [ ] `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean; `tests/copy_report.rs` and the touched unit tests pass; `wordfreq` within 2%.
- [ ] Spec (section 9, §11 row 319, the change list), the skill's values page, CLAUDE.md's commands and CHANGELOG updated.

## BUILT
- **The place is what is written**, the path's start: the OBJECTIVE reports `ledger.la:5:33` (`self.records` in `self.records.push(x)`), and a set's `s.insert(2)` the method's place (`:7`).
- **No copies still prints the total line** (`… 0, 0 items`), so a run with the variable always says it looked.
- **Order:** the report flushes `stdout` first, so it follows the program's output (`exit` flushes C's streams only after the `atexit` handlers).
- **Benchmark** (`bench/run.py wordfreq --lang lugha --runs 5`): 0.501 s median before, 0.503 s after (0.4%); the map and set marking stays.
- **Marked writers:** `Map.$put`, `Map.insert`, `Map.remove`, `Set.insert`, `Set.remove`; `m[k] += 1` writes in place at the program's own line already. The five lines moved later prelude lines by five, so three cases citing `<prelude>:N` were updated (`interfaces/eq_key/bad_key`, `text/helpers/repeat_negative`, `text/helpers/replace_empty`).
