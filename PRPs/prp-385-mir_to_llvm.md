## FEATURE: `lughac build --via=mir` compiles a program from the experimental MIR instead of the AST, for integers, control flow, direct calls, structs and enums; the sweep compares each such program with its expected output.

This becomes milestone 369.

## OBJECTIVE
The MIR now lowers 454 of the suite's 507 programs, and the interpreter agrees with the compiled output on all of them. The MIR also decides counting and unwinding on its own, with far fewer retains than codegen (313,961 against 2,480,293 in the sweep). The next step is to compile from it: a second way to build, behind a flag, checked against codegen on every program it can build.

This PRP lays the path and covers the first slices: no counting and no unwinding yet.

```lugha
struct Point { x: i64, y: i64 }

enum Shape { Dot(Point), Line(Point, Point) }

fun length(s: Shape): i64 {
    match s {
        .Dot(_) => 0,
        .Line(a, b) => (b.x - a.x) + (b.y - a.y),
    }
}

fun main(console: Console) {
    let mut i = 0;
    while i < 3 {
        console.println(length(Shape.Line(Point { x: 0, y: 0 }, Point { x: i, y: 2 * i })));
        i += 1;
    }
    console.println("done");
}
```

```
$ lughac run --via=mir shapes.la
0
3
6
done
$ lughac build --via=mir --emit=ir shapes.la    # the LLVM IR built from the MIR
```

A program using anything not covered yet stops with a limitation of lughac, exit 2:

```
$ lughac build --via=mir words.la
internal error: not compiled from the MIR yet: `retain` (counting)
```

The sweep in `tests/mir.rs` gets a second line, something like:

```
mir: 52 of 454 lowered programs compile from the MIR; 52 of 52 match
```

About 50 programs need no counting today (their MIR has no `retain`, `release` or unwind block). Most programs print a built string, so they need counting and unwinding, which are the next PRP's slice and go together: every counted local gets a cleanup block.

## CONTEXT
- **Read first:**
  - `docs/research/mir.md` §5 (the plan: a stage beside codegen, compared on every program);
  - `src/mir/mod.rs`, `rvalue.rs` and `ty.rs` (what is compiled);
  - `src/codegen/lower.rs` (`lower`: the `Lowerer`, declarations, then AST bodies, then the module-wide passes);
  - `src/codegen/value.rs` (`llvm_type`), `arith.rs`, `printing.rs`, `enums.rs`, `structs.rs`;
  - `src/driver/build.rs`, `pipeline.rs`, `cli.rs` and `mir_run.rs`; `tests/mir.rs`.
- **Creates:** `src/codegen/from_mir/` (a few files under 500 lines each: the entry and bodies, types, places and rvalues, terminators and calls, tests), a `--via` option, and decision 248.
- **Changes:** `src/codegen/lower.rs` (its setup split from its AST bodies so both paths share it), the driver's `build` and `run`, `tests/mir.rs`, and CLAUDE.md's architecture rule 1.
- **Spec:** no language change. Spec §9 (the CLI table) gets `--via=mir`, marked experimental; the `--emit` row's milestone range grows.
- **Decisions:** decision 247 (2026-12-14) put the MIR beside codegen, "never on the build path", and listed MIR→LLVM under "Not now: after structs, counting and unwinding lower". All three have now lowered. This PRP needs a new decision, 248, written below. Approving this PRP approves it.

## REQUIREMENTS

### Must Do
- **Decision 248, the user's call:** the MIR may build programs, but only when asked with `--via=mir`. The default build stays on codegen, and nothing else reads the MIR. Codegen's IR for every program is byte-for-byte unchanged.
- **The flag.** `--via=ast|mir` on `build` and `run`; `ast` is the default. It works with `-o`, `-O0`/`-O2`, `--cpu`, `--target` and `--emit=ir`. With `--shared`, `--jni`, `--emit=tokens|ast|mir`, or in a package (`target/` builds), it is a usage error, exit 2: those stay codegen's.
- **Shared, not copied.** The MIR path builds with codegen's own `Lowerer`: the same struct and enum layouts, symbol names, runtime declarations, `main`'s C entry, overflow and division checks, printing calls, and the module-wide passes (struct results through a pointer, struct splitting, stack probes). Only the walk over MIR bodies is new.
- **What compiles:**
  - locals as stack slots (LLVM's `mem2reg` makes them registers at `-O2`);
  - constants: integers, `bool`, floats, `char`, `()`, string literals (the immortal ones codegen makes), and `Const::Fn` only as a direct callee;
  - `Use`, `Binary`, `Unary` and `Cast` on integers, `bool`, `char` and floats, panicking as codegen's do;
  - `Aggregate` of structs, tuples and variants with no boxed payload; places with `Field` and unboxed `Payload` steps;
  - `Goto`, `Branch`, `SwitchVariant`, `Return`, `Unreachable`, and `Panic` of a string constant (exit 101);
  - `Call` of `Callee::Fn` and `Callee::Own`, and `Callee::Print` of integers, `bool`, `char`, floats and string constants, to stdout or stderr.
- **Everything else** — `retain`/`release`, an unwind block, arrays, strings built at run time, closures, interfaces, tasks, the runtime's operations, `mut` arguments — stops the build with `not compiled from the MIR yet: <what>`, exit 2, before any code is emitted. It never builds half a program.
- **Whole programs.** Every body the MIR lowers is compiled from the MIR. No function falls back to codegen's.
- **The sweep.** `tests/mir.rs` builds each program the MIR interprets with `--via=mir`, runs it the way the suite runs it (`LUGHA_WORKERS=1`, the case's stdin and arguments), and compares stdout and the exit code with the case's files. It prints how many build and how many match, and the commonest `not compiled from the MIR yet` reasons. A mismatch fails the test.

### Must NOT Do
- No change to codegen's output, to the default build, or to anything a program prints.
- No counting or unwinding: the next PRP, together, because one needs the other.
- No fallback from MIR code to codegen per function: the two would have to agree on every calling convention, which is where bugs hide. Whole programs only, until the MIR covers what codegen does.
- No new crate, no `unsafe`, no new E-code (a gap is lughac's limitation, as `unsupported in MIR` is).

## DESIGN
- **Judgement calls, for review:**
  1. **The code lives in `codegen/`, as `codegen/from_mir/`.** It needs the `Lowerer`'s helpers, which are private to codegen. Making `mir/` reach into codegen would mean opening dozens of helpers to the crate. So codegen reads the MIR's types (a new edge, codegen → mir). The MIR still never reads codegen.
  2. **`lower` is split, not copied.** `codegen::lower::lower` becomes three steps: build the `Lowerer` and declare types, runtime and functions; define bodies (the AST's, or now the MIR's); run the module-wide passes and verify. The AST path calls the same steps in the same order, so its IR doesn't change. I'll check that by comparing `--emit=ir` before and after over the whole suite.
  3. **Types by the checker's name.** The MIR names a struct or enum as the checker prints it (`Pair<i64>`), which is the name codegen gives its LLVM struct. A table from that printed name to the checker's `Type`, built once from `Checked`, lets the MIR's types reach codegen's helpers, which take the checker's types.
  4. **Functions keep codegen's symbols.** `Callee::Fn(key)` is `lugha_fn_<key>` as codegen names it. An owning instance `f.$own` gets codegen's owning-instance symbol where codegen has one, and otherwise a name of the same form. The MIR's instances can differ from codegen's (its table is wider), so no MIR body ever calls a codegen body.
  5. **The flag is `--via=mir`, not `--mir`.** It names the route a build takes, and leaves room for `ast` to be named explicitly. It is marked experimental in `--help` and in the spec's CLI table.
  6. **Panic places.** Codegen's overflow panics carry the expression's place. The MIR's `Binary` has none yet, so the MIR's build prints the message with no place. The sweep compares only exit codes for panics today (stderr comparison is TODO's first MIR item), so this is fine until then.
- **Security:** none. No `unsafe`, no new dependency, no new input: the flag's values are a clap enum.

## TESTS
- [ ] `codegen/from_mir` unit tests (IR text, on small programs):
  - integer arithmetic calls `llvm.sadd.with.overflow` and branches to the overflow panic;
  - a `while` loop becomes blocks and branches;
  - a direct call is `call @lugha_fn_<name>`;
  - a struct literal and a field read use codegen's struct type;
  - a `match` on an enum loads the tag and switches;
  - `console.println(3)` calls the same runtime function codegen calls.
- [ ] A test for each gap's message: `retain`, an unwind block, an array, a closure.
- [ ] Integration tests (`tests/mir_build.rs`):
  - the OBJECTIVE's program runs with `--via=mir` and prints the same as without;
  - a program that overflows exits 101;
  - `--via=mir --shared` is a usage error, exit 2;
  - a program needing counting stops with `not compiled from the MIR yet`, exit 2.
- [ ] `tests/mir.rs`: the sweep builds, runs and compares; every program that builds matches.
- [ ] Codegen unchanged: `--emit=ir` for every suite program is identical before and after the split (run once by hand; the result recorded here).

## ACCEPTANCE
- [ ] `lughac run --via=mir` prints the same as `lughac run` for every program the MIR path builds, at `-O0` and `-O2`. The count is recorded here.
- [ ] Codegen's IR is unchanged across the suite.
- [ ] `cargo test --lib codegen::from_mir mir codegen::lower`, `--test mir --test mir_build --test emit_mir --test comments` pass; `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- [ ] Every `pub` item documented. Decision 248 in DECISIONS.md; CLAUDE.md's architecture rule and COMMANDS; the spec's §11 row, "Changes" line and CLI table; CHANGELOG; TODO; `skill/SKILL.md`'s `milestone:`.

## NEXT, NOT IN THIS PRP
1. Counting and unwinding: `retain`, `release`, `release … except`, cleanup blocks as landing pads, strings built at run time. Most of the suite needs these.
2. Arrays, boxes and `Ref`; then closures and interfaces; then tasks, channels and the runtime's operations; then extern C.
3. Measure: speed, size and retains counted at run time, against codegen.

## CHANGES DURING THE BUILD
- **The sweep is in `tests/mir_build.rs`, not `tests/mir.rs`.** `tests/mir.rs` is at 488 lines, so the build sweep went into the new file with the command-line tests. It checks each program for gaps in-process (`lugha::driver::build_from_mir`), so only the programs the MIR path covers are linked and run.
- **`lower`'s setup and finish moved to `src/codegen/lower_setup.rs`.** `Lowerer::new` (the lowerer built from `Checked`) and `finish_module` (struct results through a pointer, struct splitting, invokes, stack probes, the verifier) now live there, shared by both paths. Splitting `lower.rs` in place would have taken it past 500 lines.
- **Stack checks.** Codegen marks every function for the stack check at its entry, and the first MIR build didn't. The two programs that overflow the stack on purpose died from a signal instead of panicking. The MIR's functions are now marked too.
- **Panic places.** A `panic(msg)` already carries its place in the MIR's message (`boom at p.la:3:5`). The MIR path takes the place back off and passes it to the runtime as codegen does, so its stderr is the same. Operator panics (overflow, division) point at `file:1:1` for now, as judgement call 6 said; TODO has the follow-up.
- **Codegen's IR is unchanged.** I compared `--emit=ir` before and after the split for all 518 suite programs. 516 are byte-identical. The other two (`text/printing_anything/more.la` and `anything.la`) differ only in the order of their derived `Debug` instances, and that order already changes from run to run on `main`: each output matches one of the variants seen on `main`. TODO records this, because it makes builds not byte-for-byte reproducible.
- **`--via=mir` in a package** is refused with exit 2 for both `build` and `run`, as the PRP said. `build -o` still works there, since `-o` skips `target/`.
- **Measured.** 55 of the 476 programs the MIR lowers compile from it. All 55 print and exit as the compiled programs do, at `-O0` and `-O2`. The commonest gaps are arrays (125), interface values (92), scopes (65), channels (31) and `release` (27); counting shows up behind the type gaps, since a program's types are checked first. The interpreter sweep is unchanged: 454 of 454 match.
