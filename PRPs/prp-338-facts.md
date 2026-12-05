## FEATURE: `lughac facts`: what each function takes, does and reaches, from the checker, for people and tools

## OBJECTIVE

The checker already works out what every function calls and what it does outside the program, then keeps it private: only the purity of constants (E0445) and WebAssembly's E0515 read it. `lughac facts` makes it public, one record per function, in words for people and as JSON for tools. It is the foundation the planned tools read (API snapshots, the lockdown preview, editor badges, the semantic diff, review of what a dependency update adds); see `docs/research/compiler-tooling/`.

```lugha
fun load(dir: Dir, path: string): string {
    dir.read_file(path).unwrap_or("")
}

fun average(xs: i64[]): i64 {
    let mut sum = 0;
    for i in 0..xs.len { sum += xs[i]; }
    sum / xs.len
}

fun main(console: Console, fs: Fs) {
    let text = load(fs.cwd(), "scores.txt");
    console.println("{text.len} {average([1, 2])}");
}
```

```
$ lughac facts prog.la
load   prog.la:1   fun load(dir: Dir, path: string): string
  takes    Dir
  does     uses Dir (read_file, line 2)

average   prog.la:5   fun average(xs: i64[]): i64
  pure

main   prog.la:11   fun main(console: Console, fs: Fs)
  takes    Console, Fs
  does     uses Fs (cwd, line 12)
           uses Console (println, line 13)
  reaches  uses Dir: main calls load, which uses Dir
```

`lughac facts prog.la --json` prints the same as one JSON document (shape under DESIGN).

## CONTEXT

- Read first: `src/check/purity.rs` (`Effect`, `effect`, `calls_by_owner`, the walk in `reach_const`), `src/check/hostless.rs` (the same walk from each export, E0515), `src/check/instances.rs` (`Use`, `targets`), `src/check/entry.rs` (`maker`, `lockdown_kinds`, the capability tables), `src/check/exports.rs` (`export_capability`), `src/driver/cli.rs`, `src/driver/json.rs` (JSON written by hand), `src/driver/update.rs` (a small command over the loaded program).
- Creates `src/check/facts.rs`, `src/driver/facts.rs`, `tests/facts.rs`; changes `src/check/mod.rs` (the entry returning facts), `src/driver/cli.rs`, `src/driver/mod.rs`.
- Spec: section 9's command table and a short description below it; a new §11 row; "Changes since v16". Not in the v18 Draft: a tooling command over what the checker already computes, as `lughac skill` and `lughac explain` are; it changes no language rule.
- Decisions: no open entry in DECISIONS.md applies. The research and plan are `docs/research/compiler-tooling/README.md` (the facts table is its foundation).
- Checked before writing this: the call graph already follows calls through closures, functions passed as values and interface values. A WebAssembly export reaching a channel by each of the four routes (direct call, a closure it writes and calls, `run(shout)` with `shout` passed as a value, a method through an interface value) gets E0515 each time. A closure's effects are charged to the function that writes it.

## REQUIREMENTS

### Must Do

- `lughac facts FILE [--json] [--offline] [--diagnostics=human|json]`: load and check `FILE` as `lughac check` does (a file without `main` is a library), then print one record per function and method of the program's own modules and its packages, in module order then source order. Not the prelude's or std's.
- Each record has:
  - **name** as written (`load`, `Stack.push`; a module's item as `geo.area`), its **kind** (`fun`, `method`, `main`, `test`, `export`) and **location** (file, line, column);
  - its **signature** as written;
  - **takes**: the capabilities among its parameters, by name (`Console`, `Fs`, `Net`, `Proc`, `Clock`, `Dir`, …: the types `maker` knows);
  - **does**: what its own body does outside the program, each once with the first line: the effects the checker records today (prints, reads input, reads the command line, ends the program, starts a task, makes a channel, makes a scope for tasks, uses C memory), plus **uses X** for each call to a method of capability X (`fs.read_text` is `uses Fs`), plus **calls C** for each `extern` function it calls, naming it;
  - **reaches**: each distinct thing the functions it calls (transitively) do, once, with the shortest path, as E0445 and E0515 word theirs: `uses Fs: main calls load, which uses Fs`;
  - **pure** in place of the last three when there is nothing to list.
- A call to a capability's method ends the walk there (`uses Fs`): what the runtime does behind it isn't the program's. A call into std or the prelude that isn't a capability's method is followed, and shown by its own name in paths (`json.parse`), so a std function that prints or takes `Console` is still seen.
- `--json`: one document, `{"facts": 1, "functions": [...]}`, each function an object with `name`, `kind`, `file`, `line`, `column`, `signature`, `takes` (strings), `does` (objects with `what`, `by`, what does it, and `line`) and `reaches` (objects with `what` and `path`, the functions from this one to the one doing it). Field order fixed; strings escaped as `src/driver/json.rs` does.
- A program with errors: the diagnostics as `check` prints them, exit 1, no facts. Exit 2 for bad usage, as every command.
- The build path is unchanged: facts are worked out only when `lughac facts` asks.

### Must NOT Do

- No facts for a program with errors (the language server needs those, mid-edit; that is a later PRP, built from `Partial`).
- No panics, allocation, blocking, recursion, closure captures, identity hashes or per-target layouts yet: each is its own PRP once this table exists, so this one stays reviewable.
- No new diagnostic codes; no change to E0445 or E0515's wording or behaviour (the walk is shared, not changed).
- No new crate; no `serde_json` outside the language server.
- No lockdown wording per system: that is the lockdown preview's PRP.

## DESIGN

- **Where it lives.** `src/check/facts.rs` builds `Facts` (a `pub struct` with a `Vec<FunctionFacts>`) from the checker after a clean check, reusing `calls_by_owner`, `targets` and `effects`; the walk is the one `reach_const` and `reach_host` use, made to collect every distinct effect with its shortest path instead of stopping at the first. A new entry in `src/check/mod.rs` returns `Facts` beside the usual output; codegen's `Checked` doesn't grow. `src/driver/facts.rs` renders words and JSON. Stages still only depend backwards.
- **Capability uses** are classified in the walk: a callee whose key is a method of one of `maker`'s capability types counts as `uses <Capability>` and isn't followed further. Narrowed values (`Dir`, `OnlyNet`, the `env.only` and `console.*_only` types) count as the capability they narrow, named as written.
- **Calls C**: a callee with `is_extern`, as E0445 already finds it.
- **Paths** use `purity::path_text`'s wording and its shortening past six steps.
- **Size.** `src/check/facts.rs` and `src/driver/facts.rs` each stay well under 500 lines; `tests/facts.rs` too.
- **Security.** Reads source only, loads packages exactly as `check` does (`--offline` runs no `git`), starts nothing. No `unsafe`, no new dependency. Not on the security list.

### Calls made for review (my judgement; say if any should change)

1. **A new command, not `check --facts` or `build --emit=facts`.** `--emit` is a build's intermediate stage; facts are a different product, and a command of its own keeps `check`'s output unchanged for the editor and CI.
2. **Words by default, `--json` for tools,** as `lughac test --json` does.
3. **The program's own modules and its packages, never prelude or std.** Packages matter for review (what a dependency does); std is described once by its docs.
4. **Only programs that check cleanly** in this PRP.
5. **`uses X` stops at the capability.** Without it every file read would end in "uses the operating system" inside std, which says less.
6. **`"facts": 1` in the JSON** so the shape can change later without silently breaking readers.
7. **Closures are charged to the function that writes them,** as the checker already does: a library calling a closure you passed isn't charged with what your closure does.

## TESTS

- [ ] `src/check/facts.rs` unit tests: direct effects; a capability method call is `uses Fs` and isn't followed further; `calls C` for an extern; `reaches` with the shortest path through two functions; a closure's effect charged to its writer; a call through an interface value reaching each implementation; a pure function is `pure`; recursion doesn't loop.
- [ ] `tests/facts.rs`: the OBJECTIVE program's words output exactly; the same program's `--json` exactly; a library file (no `main`); a program with a package (records for the package's functions, none for std); a program with an error is exit 1 with the diagnostic and no facts; an unknown file is exit 2.
- [ ] The E0445 and E0515 tests still pass unchanged (`tests/programs/` cases for both run in CI).

## ACCEPTANCE

- [ ] `lughac facts prog.la` prints the OBJECTIVE's output for its program; `--json` prints the shape above.
- [ ] `cargo test --lib check::facts`, `cargo test --test facts` pass; `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean; the branch's CI is green.
- [ ] Every `pub` item documented; spec section 9 (command table and description), §11 row and "Changes since v16"; CHANGELOG under Unreleased; the skill's `tools/lughac.md` names the command; CLAUDE.md's COMMANDS list gains the line.
