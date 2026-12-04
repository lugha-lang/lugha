# Tools built on the compiler: research before the design

Status: research only (2026-12-04). Nothing here is decided: none of it is in the v18 Draft, so each tool needs a decision (DECISIONS.md) where it changes a rule, and a PRP before code. Items that touch the `ffi` permission, lockdown, `emulate.rs` or what the language server may start need the user's security review first (CLAUDE.md's security list).

The idea: lughac already knows things about every program that most compilers don't (which capabilities each function uses, whether it can reach C, where it can panic, each export's layout on every target), and keeps them private. Make that knowledge one public table, and build small tools that read it: a semantic diff, API and ABI snapshots, review of what a dependency update adds, a lockdown preview, editor badges, a check against every target, and later concurrency and memory tools that only a language owning its runtime can offer.

It started as a question about a diff that understands the language instead of text, and grew into the general question of which tools the compiler should ship.

## What is in this folder

- `README.md` (this file): where the conversation landed, the tools and their order, what to leave out, and the open questions.
- `report.md`: the roadmap report: the facts table, 13 tools each with command shape, sample output, the lughac code it reuses (with paths), what's missing, size and evidence; build order; what not to build; risks.
- `semantic-diff.md`: the first report: about forty ideas for a diff built into the compiler, by theme, each with prior art and what lughac gains over generic tools, graded cheap, moderate or hard.
- `notes/`: the ten research notes the reports were written from, with every source and its date. `lughac_inventory.md` is a read of this repository (what the checker, language server, test runner and runtime already offer); the rest are outside research. Claims marked as from search snippets or background knowledge there were not checked against a full source.

## Where the discussion landed (2026-12-04)

1. **Not a general-purpose diff tool.** A generic tool has syntax (tree-sitter) but no names or types, so it competes with difftastic, SemanticDiff and Mergiraf on their own ground. A diff inside lughac can say what only a type checker knows: a type changed in a file nobody edited, a rename touched forty lines but is one change, a release breaks the C ABI on Windows only.
2. **One facts table first, then thin tools on top.** The checker records every call (`Checker.uses`, `src/check/instances.rs`) and each function's direct effects (`Checker.effects`, `src/check/purity.rs`), and two checks already walk them (E0445, and E0515 in `src/check/hostless.rs`), but both tables are `pub(super)` and `Checked` exists only for programs without errors. `Facts` would be a public record per definition, built on every check (from `Partial` too, marking what it couldn't work out), emitted as JSON by `lughac facts`. Without it each tool walks the program itself, and seven call graphs disagree at the edges.
3. **Three primitives carry most features:**
   - **Identity**: a hash per definition of its checked tree, local names replaced by position and calls by the callee's identity. Two hashes (interface, body) plus a deep one mixing in everything it reaches. Same body hash, different path: a rename or move. Deep hash changed: rerun the tests that reach it. Top-level definitions are paired by identity, so the costly tree diff runs only inside bodies that changed.
   - **Fact sheet**: per function, its type, export layout per target, can panic (and where from), allocates, may block, reaches the OS or C, capabilities, recursion, closure captures. Each fact is "proved" or "may". Diffed between versions and reported once at its root cause, not at every caller: "`average` can now panic: divide by zero, the check that ruled it out was removed".
   - **Snapshot files** committed to git: the API, the ABI per export door (C, wasm, JNI), the capabilities. `lughac snapshot` rewrites them; CI only compares. The baseline never needs old code to parse under today's rules, and accepting a change is a commit.
4. **Capabilities in Lugha code need no prompt.** They are values, so a package that wants the network must take a `Net`, and the caller's code stops compiling until it passes one: writing `net` is the acceptance. What a package does with a capability it already gets is worth showing, not gating; narrowing (`net.only`, a `Dir`) is the remedy.
5. **C code is where acceptance belongs, as a diff in CI, not a prompt.** An `ffi` grant covers a package and everything it depends on, so a later version can add any C without anyone being asked; `lughac update` today only notes a package newly running C (`newly_running_c`, `src/driver/update.rs`). Record each granted package's C surface (extern functions, `[link]` libraries, C files, `pkg-config` names) in `lugha.lock`, show the change on update with the call path to each new extern, and fail until it is accepted. The research is clear that prompts teach people to click yes (84% of runtime permission requests granted; 3% understood install-time ones), so: silence while nothing changes, a CI failure when authority grows, an explicit accept step. A package with `ffi` is labelled "unconfined: runs C", never given a list of guessed capabilities. The update report can add what lockdown still stops ("main takes no Net: the kernel refuses its sockets").

## The tools, in order

Sizes are estimates from the code's structure; the report gives each tool's reused code and gaps.

**Foundation**
- **`lughac facts`**: the public facts table (above). Small to medium.

**Now**
1. **`lughac api`**: API and ABI snapshots with a verdict per door and per target, computed without a build per target ("`Point` grew 16→24 bytes on Windows and armv7 only"). Already planned as `api-diff` in `docs/decisions/visibility.md`. Rust's own semver checker is stuck because it sits outside the compiler and can't see types.
2. **C-surface acceptance on `lughac update`** (point 5). Security review first; TODO already lists "listing a git package's `extern` functions at `lughac update`".
3. **Lockdown preview**: what the kernel will refuse for this program on each system, computed from `main`'s capabilities (`lockdown_kinds`, `src/check/entry.rs`), with the weak spots named (Windows doesn't limit the network; macOS doesn't limit files). Checked in CI against `LUGHA_LOCKDOWN=report` so it never promises what the kernel skips.
4. **Deadlock and task dump**: on a deadlock, which task waits on which channel and where each was spawned.
5. **Layout assertions in generated headers**: `_Static_assert(sizeof(Point) == 24)`, so a mismatched C side fails to compile.

**Next**
6. **Capability audit and a capability lock**: where `Net`, `Fs` and `Proc` flow from `main`; CI fails only when a package gains authority; narrowing hints only when the checker can prove the narrower capability is enough.
7. **`lughac fix`**: the language server's quick fixes (`src/driver/lsp/fixes.rs`) applied from the command line.
8. **`check --since <rev>`**: warnings split into introduced, fixed and pre-existing, matched by code and enclosing definition, not line.
9. **Facts in the language server**: hover badges ("can panic · needs Net · calls C"), call hierarchy.
10. **`check --target=all`**: what breaks on which target in one run, E0515's walk generalised to a table of what each target lacks.

**Later**
11. **Schedule exploration**: tests rerun under many task orders (random, then PCT), a failure replayed exactly from its seed. `LUGHA_SCHED=shuffle:<seed>` exists; the logged chooser, replay and PCT don't. It is the first steps of `docs/research/simulation-testing/`, which needs its decision first.
12. **Allocation and cycle reports with source sites**: today only `Ref` cells record where they were made (`cycle_sites.c`).
13. **Round-trip tests for exports**: generated programs calling the C header, Kotlin glue and wasm module from the other side (touches `emulate.rs`: security review).
14. **An interface for AI assistants (MCP) and `lughac doc`**: low priority; the measured gain of language-server tools for agents is small (68.4% → 70.4% in the one controlled study), and Lugha's error codes, `explain` pages and `skill` already do most of that work.
15. **Migrations written by library authors**, as Go's `//go:fix inline`: needs a language change in the Draft.

The semantic diff itself (`lughac diff <old>..<new>`) is the identity and fact-sheet primitives plus the snapshots; `semantic-diff.md` grades its forty features, the cheap ones being rename and move collapse, fact-sheet diffs, new-versus-fixed warnings and a type check of every merge result.

## Left out, and why

- Exhaustive schedule search (loom-style): random and PCT schedulers found as many bugs, faster, in the main study.
- A ThreadSanitizer build mode; a live console or flight recorder.
- Interactive permission prompts: people learn to approve them.
- Sandbox policies generated by tracing runs: they over-grant unless reviewed, and Lugha's are exact from `main`'s signature.
- A structured merge driver; equivalence proofs; fuzzing; data-flow diffs between trust domains: hard, for later if ever.
- A vulnerability scanner: the costly part is the advisory database, not the analysis.

## Rules for every tool

- Report changes, not whole states; say nothing while nothing changed.
- Report root causes once, not every caller they reach.
- Gate with file diffs in CI, never with questions at run time.
- Keep "proved" and "may" apart; a call through an interface or closure is "may".
- Noise kills these tools: Google kept each review analyser under about 10% "not useful".

## Open questions

- **Does `Checker.uses` record calls through closures and function values?** If not, every reachability tool under-reports. Check this before designing `Facts`.
- Where acceptance of new C surface is recorded: in `lugha.lock` (recommended: the manifest says whom you trust, the lock what you've seen them do) or in `lugha.toml`.
- The snapshot files' names, format (stable and sorted, so diffs stay small) and which are on by default.
- Facts for std and the prelude: computed once from their own code, so a program's facts stop at "calls `Fs.read_text` → reads files".
- Old revisions that no longer parse under today's rules: a line diff, marked as not analysed.
