# What lughac already computes and exposes, for new developer tools

All sources are files in /home/kithinji/Documents/kithinji/lugha (paths relative to it). Read-only survey, 2026-12-04, branch `bytes-across-exports`.

## Q1. What the checker's output holds: types, resolution, call graph, reachability

### Takeaway
The checker computes a lot: a type for every expression, the callee of every call, every generic instance reached, effects per body, and a call-use list it walks for reachability (constants' purity E0445, wasm exports E0515). But the call graph and the effects are private (`pub(super)`) inside `src/check/`, and nothing outside the checker can read them. The public outputs are `Checked` (for codegen, only when there are no errors) and `Partial` (for the LSP, even with errors).

### Cited Findings
- `Checked` (public, codegen's input) holds: `types` (type of every expression by `ExprId`), `structs`, `enums`, `callees: HashMap<ExprId, String>` (key of the function/extern each call calls), `annotations` (resolved type of every written type by span), `instances` (type arguments of each generic use), `monos` (every generic instance the compiled code reaches), `used` (every concrete type used), `captures` (closure captures), `uses_tasks` (whether a `spawn` exists), `pinned` handles, `c_params` (how externs with callbacks pass parameters), `consts`, `const_uses`, `includes` (include_bytes/str contents), `conversions` (to interface values), `interfaces` (method slots), `impls`, `nominal_calls`, `derives`, `derived`, `debug_calls`, `located` (`@caller_location`), `iterations`, `tests` (test names under `lughac test`), `library` (shared-library build), `integration` (which tests are `@test(integration)`), plus move/ownership tables (`moves`, `param_moves`, `hands`, `param_hands`, `dead_after`, `borrowing_arms`, `keeps`) — [src/check/checked.rs](src/check/checked.rs)
- `Partial` (public, "the checker's findings for a whole program, errors or not", read by hover and go-to-definition): `types: Vec<Option<Type>>`, `spans`, `annotations`, `instances`, `conversions`, `callees`, `names: HashMap<Span, Name>` (Local {name, ty, mutable} / Function {decl, call} / Field / Const / Included {file, size}), `definitions: HashMap<Span, Target>` (Decl(span) / Module(path) / File), `members` (each type's members, for completion), `prelude`, `derives`, `signatures: HashMap<Span, Sig>`, `missing_arms` (for E0417 fixes), `variants` (W0103 fixes), `diagnostics` — [src/check/partial.rs](src/check/partial.rs)
- An internal call graph exists: `Checker.uses: Vec<instances::Use>`, each `Use { owner (key of the calling body), callee: Instance, through: Option<String> (call through a bound), per_field, span }`; `purity.rs` turns it into `calls_by_owner()` — [src/check/instances.rs](src/check/instances.rs) lines 37–48; [src/check/mod.rs](src/check/mod.rs) line 414; [src/check/purity.rs](src/check/purity.rs) line 106
- An internal effect table exists: `Checker.effects: HashMap<String, Vec<purity::Effect>>`, each `Effect { name (as written, e.g. read_file), reason ("reads files"), span }`; `intrinsic_reason(name)` classifies intrinsics that "reach outside the program" — [src/check/purity.rs](src/check/purity.rs) lines 14–40; [src/check/mod.rs](src/check/mod.rs) line 418
- Reachability walks already built on these: constants' values are "followed through the calls it reaches, at their real type arguments" (E0445, purity); every wasm export is followed through the calls it reaches and the first host-needing thing (task, channel, wait, print, `$os`, blocking C, capability parameter, held value, C scope) is E0515 with a path text — [src/check/purity.rs](src/check/purity.rs) header; [src/check/hostless.rs](src/check/hostless.rs) header and `check()`
- Both walks are `pub(super)` (private to `check`), bounded by `MAX_DEPTH` from `instances.rs`, and report only the first offending path — [src/check/hostless.rs](src/check/hostless.rs); [src/check/purity.rs](src/check/purity.rs)
- Capability knowledge in the checker: `lockdown_kinds(params)` maps an entry's parameter types to the runtime's lockdown bits (`$prelude.Fs`=1, `Net`=2, `Proc`=4, `Clock`=8, `Dir`=16); `AMBIENT` lists the 15 intrinsics only prelude/std may call ("a program reaches them through a capability"); `TEST_CAPABILITIES` maps each capability to its plain-test and integration-test implementation (e.g. `Dir` → `$prelude.$test_dir`) — [src/check/entry.rs](src/check/entry.rs) lines 28–110
- `export_capability(ty)` / `export_capability_named(name)` recognise capability types in export signatures — [src/check/exports.rs](src/check/exports.rs) lines 14, 25
- The `ffi` permission is computed at module loading, not in the checker: which packages declare C code (`extern` or `[link]`), which grants cover them (a grant covers its package and everything reachable through manifests), E0333 for the rest; `Holder = (package, granting package)` — [src/modules/ffi.rs](src/modules/ffi.rs) lines 1–17, 26, 72, 88

### Inferences
- A "capability audit / least-authority" tool could reuse the `uses` graph plus `effects` almost directly: hostless.rs is already a per-export "what outside effects does this reach" walk; generalising it to "per function, which capability interfaces/intrinsic effects are reachable" is mostly exposing and re-running existing data.
- Because `Checked` is only produced for error-free programs and `uses`/`effects` are private, any tool needs a new public summary type (e.g. a `Facts` table) produced by the checker; architecture rule 1 (stages only depend backwards) allows a driver-level tool to read it.
- Calls through interface values (dynamic dispatch) are recorded as conversions/nominal calls, not as edges to one callee; a conservative audit must treat an interface-typed capability parameter as "anything implementing it" — the capability interfaces themselves are the natural boundary.

### Gaps
- Did not verify whether `uses` records calls through closures/function values or only direct and bound calls; matters for soundness of any call-graph tool.
- Did not check how `Effect` covers extern C calls from user packages (beyond the "blocking C" mentioned in hostless.rs).

## Q2. What the language server already offers

### Takeaway
`lughac lsp` offers diagnostics, hover, go-to-definition, references, rename (re-checked in memory), formatting, semantic tokens, quick fixes (E0417, E0501, W0103, E0301), signature help, completion and snippets. It has no code lens, inlay hints, document symbols, call hierarchy, workspace symbols or type definition; those are on TODO.

### Cited Findings
- Server capabilities: hover, definition, references, rename (with prepare), document formatting, full semantic tokens, code actions (QUICKFIX only), signature help, completion (trigger `.`), full text sync — [src/driver/lsp/mod.rs](src/driver/lsp/mod.rs) `capabilities()` lines 289–330
- Each feature reads the checker's `Partial`: hover ("from the checker's findings for the last check"), definition, references ("every place a name resolves to the same declaration, across every check the server holds", keyed by file and byte range since each check has its own offset space), rename ("after the renamed text has been checked again in memory and found to mean the same. Every refusal is a one-line reason, never a partial edit") — [src/driver/lsp/hover.rs](src/driver/lsp/hover.rs), [references.rs](src/driver/lsp/references.rs), [rename.rs](src/driver/lsp/rename.rs) headers
- The server "never runs `git`", checks offline, 200 ms after typing stops, whole-program, panics caught per check; modules reached through `lugha.entries` setting or mains already checked (no workspace scan) — [src/driver/lsp/mod.rs](src/driver/lsp/mod.rs) header; [src/driver/lsp/targets.rs](src/driver/lsp/targets.rs); DECISIONS.md decisions 132–133 (lines 1843–1851)
- Doc comments (`/** … */` with `@param`/`@returns`) are parsed for hover/completion — [src/driver/lsp/docs.rs](src/driver/lsp/docs.rs)
- TODO "Editor support and tools" lists not-done: documentSymbol, workspace/symbol, documentHighlight, inlay hints, call hierarchy, type definition, go to implementations, a read-only view of bundled sources, a "Run" code lens ("needs a security review (it starts programs)"), debugging (needs DWARF), `lughac doc` (HTML from doc comments) — [TODO.md](TODO.md) "Editor support and tools"
- VS Code extension sources: `explain.ts`, `extension.ts`, `server.ts`, `testing.ts`, `tests.ts`; it starts `lughac lsp`, and `lughac test` only when asked in a trusted workspace — [editors/vscode/src/](editors/vscode/src); CLAUDE.md STACK
- CLAUDE.md SECURITY: "what the VS Code extension starts and the language server may do" needs the user's explicit review — [CLAUDE.md](CLAUDE.md)

### Inferences
- Fact-sheet badges are most naturally inlay hints or code lenses (neither exists yet); hover already has the slot (function header + doc) to append facts like "reaches Net, Fs" or "allocates".
- Call hierarchy (on TODO) and a capability audit need the same exposed call graph — one piece of work serves both.

### Gaps
- Did not read hover.rs body to see exactly what a function hover prints today.

## Q3. `lughac test` and runtime hooks (scheduling, RC, lockdown)

### Takeaway
`lughac test` runs each `@test` in its own process with virtual time (`LUGHA_SCHED=deterministic`) or a seeded shuffle (`shuffle:<seed>`), timeouts, filters, `--list`/`--json`, and reports cycles left for the collector. The runtime has env-var hooks for RC counting, poisoning, owner checks, a cycle-site table and lockdown reporting — all print to stderr in ad-hoc text, none machine-readable, and the scheduler's choices are not logged or replayable beyond the seed.

### Cited Findings
- `lughac test [paths…] [--filter TEXT]… [--exact] [--integration] [--timeout SECS (default 10)] [--list] [--json] [--cpu] [--target] [--shuffle[=SEED]]` — [src/driver/cli.rs](src/driver/cli.rs) `Test`
- Each file's tests build into one executable; each test is its own process named by `LUGHA_TEST`, in a fresh temp folder (`LUGHA_TEST_DIR`), started without a shell, killed at the time limit; `LUGHA_SCHED` set by the driver — [src/driver/test.rs](src/driver/test.rs) header and lines 356–374
- Scheduler modes from `LUGHA_SCHED`: normal; deterministic ("virtual time, which jumps to the next timer once every task waits and no I/O is ready"); `shuffle:<seed>` ("each next ready task picked at random from a seed, as `select`'s ready arm is", splitmix64); hash key fixed in deterministic runs so runs repeat — [runtime/tasks/tasks.c](runtime/tasks/tasks.c) lines 203–260
- `--list`/`--json`: "one JSON object per line, for tools such as editors", hand-written (no serde in the CLI) — [src/driver/test_json.rs](src/driver/test_json.rs); [src/driver/cli.rs](src/driver/cli.rs)
- Cycle note: the runtime's `lugha-cycles:` stderr line, read by `lughac test` and printed as a note, never a failure — [src/driver/test_cycles.rs](src/driver/test_cycles.rs); cell creation sites (`file:line:col`) recorded with `LUGHA_RC_REPORT=2` or in a test — [runtime/memory/cycle_sites.c](runtime/memory/cycle_sites.c)
- `LUGHA_RC_REPORT=1` prints at exit how many objects were made, freed, still live; `=2` lists each live object (size, count, first bytes), keeps freed ones as tombstones; `LUGHA_RC_POISON=1` makes use-after-free panic; `LUGHA_RC_CHECK` (build and run) panics when an unshared object reaches a second task — [runtime/memory/rc.c](runtime/memory/rc.c) lines 15–46, 111–120; [src/driver/cli.rs](src/driver/cli.rs) line 253; CLAUDE.md COMMANDS
- Allocation sites: only `Ref` cells carry a creation site (`lugha_rt_rc_cell_alloc(size, visit, file, line, col)`); plain `lugha_rt_rc_alloc` takes no site — [runtime/memory/rc.c](runtime/memory/rc.c) lines 212–219
- Lockdown: compiler passes capability-kind bits to `lugha_rt_lockdown` (codegen `lower.rs` line 424; `entry.rs::lockdown_kinds`); Linux applies seccomp + Landlock, "skipped quietly where it doesn't [support]"; `LUGHA_LOCKDOWN=report` prints what was applied; macOS and Windows have their own lockdown.c with the same report switch — [runtime/os/linux/lockdown.c](runtime/os/linux/lockdown.c) lines 1–30, 288–301; [runtime/os/darwin/lockdown.c](runtime/os/darwin/lockdown.c); [runtime/os/windows/lockdown.c](runtime/os/windows/lockdown.c)
- Other runtime env vars: `LUGHA_WORKERS`, `LUGHA_HELPERS` (1–256 helper threads), `LUGHA_RT_LIBRARY`, `LUGHA_RT_WASM` — grep of runtime/ for `getenv`
- Deterministic simulation testing is parked (2026-12-02): "The keystone is one logged chooser in the runtime. Every nondeterministic choice (next task, `select` arm, test `Entropy` draws, fault decisions) goes through one call that appends to a log. Replay, the run-twice check, shrinking, PCT scheduling and guided exploration all build on it"; TODO says it "Needs a decision first (not in the Draft)" — [docs/research/simulation-testing/README.md](docs/research/simulation-testing/README.md); [TODO.md](TODO.md)

### Inferences
- Schedule exploration overlaps almost entirely with the parked simulation-testing plan; building it separately would duplicate (or pre-empt) the "logged chooser" keystone, so it should be framed as that plan's first step and needs a DECISIONS.md entry first.
- Exact allocation profiles need a site on every allocation (today only cells), so codegen must pass a location to `lugha_rt_rc_alloc` or a parallel entry point under a flag; RC_REPORT=2 already lists live objects but not where they came from.
- Lockdown preview can be computed statically from `lockdown_kinds` of `main`'s signature plus the platform's lockdown.c rules, without running; the runtime report gives the dynamic truth on the actual kernel.

### Gaps
- Did not check whether `select` arm choice in normal mode is random (comment implies it is) or how shuffle covers worker-thread parallelism (workers > 1).

## Q4. JSON diagnostics, --emit, explain, skill, update, lugha.lock [ffi], export headers

### Takeaway
There is a hand-written JSON line format for diagnostics and test results, `--emit=tokens|ast|ir`, 99+ explain pages, a skill with list/search/export, a lock with an `[ffi]` record and `lughac update` notes about newly C-running packages, and generated C headers/JNI glue for exports. There is no JSON for types, symbols, APIs or facts, and no `--emit` for the checker's output.

### Cited Findings
- JSON diagnostics: one object per line, written by hand "so no serialisation crate is needed"; fields include severity, code, message, span, file, labels (each with span, message, file if elsewhere), optional texts as `null` — [src/driver/json.rs](src/driver/json.rs) lines 1–40
- `--diagnostics=human|json` on build, run, check, update, fmt, test — [src/driver/cli.rs](src/driver/cli.rs)
- `--emit` is `Tokens | Ast | Ir` only — [src/driver/cli.rs](src/driver/cli.rs) line 356
- `serde_json` is allowed for `lughac lsp` only (STACK); the CLI writes JSON by hand — CLAUDE.md STACK; DECISIONS.md line 1977
- `lughac explain [CODE]` reads `docs/errors/<CODE>.md`, checked by `tests/explain.rs` — [src/explain.rs](src/explain.rs); DECISIONS.md line 1985
- `lughac skill [page] [--list] [--search T] [--export DIR]` — the Lugha skill "for people and AI assistants", exportable as an Agent Skill — [src/driver/cli.rs](src/driver/cli.rs); DECISIONS.md decision 225
- `lugha.lock`: `[locked]` table of git package commits, then an `[ffi]` table `name = { through = "…" }` — "a record for people and diffs, which no check reads"; `ffi_records(text)` parses it — [src/modules/lock.rs](src/modules/lock.rs) lines 1–6, 98–135
- `lughac update` prints one line per package that "may run C code now but couldn't before this update (by the lock's `[ffi]` record)" — only when a lock is rewritten — [src/driver/update.rs](src/driver/update.rs) lines 74–98
- TODO: "Listing a git package's `extern` functions at `lughac update`. Needs a security review, like PRP-079." — [TODO.md](TODO.md)
- C header for `build --shared`: "each function C calls, declared as C calls it, after the extern structs and handles their parameters and results name" — [src/driver/c_header.rs](src/driver/c_header.rs); JNI: [src/driver/jni.rs](src/driver/jni.rs), [jni_glue.rs](src/driver/jni_glue.rs), [jni_source.rs](src/driver/jni_source.rs)
- Existing binding tests: tests/exports.rs, export_bytes.rs, c_sized.rs, jni.rs (+ tests/jni/), wasm.rs, lockdown.rs — `ls tests`
- `src/link/wasm.rs` refuses a module that would import anything — CLAUDE.md STACK

### Inferences
- An API/ABI snapshot can start from c_header.rs (the C ABI surface already rendered as text) and from `Partial.signatures`/visibility for the Lugha API; a snapshot file is a natural committed artifact like lugha.lock.
- C-surface acceptance on update is a small extension of `newly_running_c` (which already diffs the [ffi] table), but listing extern functions is explicitly gated on a security review.
- An MCP/JSON facts interface would extend json.rs's hand-written style; adding `serde` to the CLI path would need a PRP line (crate rule) or keep hand-writing.

### Gaps
- Did not enumerate the exact keys of the JSON diagnostic object beyond those visible in lines 10–40.

## Q5. Records that constrain or forbid candidates

### Takeaway
Nothing forbids any candidate outright; DECISIONS.md has no open items. Constraints: semantic API diff was planned long ago (`lughac api-diff`); snapshot crates are ruled out (not snapshot files); simulation testing is parked pending a decision; several candidates hit the security-review list.

### Cited Findings
- `lughac api-diff` was deferred to v3 in the visibility decision: "A future `lughac api-diff` could report when a release removes or narrows a `pub` item, since that is the change that breaks dependents" — [docs/decisions/visibility.md](docs/decisions/visibility.md) lines 11, 114; DECISIONS.md line 508; Language v2 Draft line 418
- Decision 12 (acceptance tests) "Rules out: Snapshot crates (`insta`, `trycmd`)" — applies to the test harness's dependencies, not to user-facing snapshot files — [DECISIONS.md](DECISIONS.md) lines 125–132
- DECISIONS.md "OPEN — Requires human input": "None."; deferred: only `errdefer` — [DECISIONS.md](DECISIONS.md) lines 2462–2472
- Spec §11 out of scope for v18: default entry point/workspaces, parsing values from text, package registry/ssh/branches/version ranges, re-export chains and `--package`, closures changing captures, built-in supervisors, unwinding through C frames — none is a tooling item — [docs/specs/Language v18 Specification.md](docs/specs/Language%20v18%20Specification.md) line 4386
- Decision 236: export capabilities are the export's own parameters, made fresh by the runtime; "Not now: narrower capabilities from the host (one folder, one host name); lockdown in a host (the process is the host's)" — [DECISIONS.md](DECISIONS.md) lines 2422–2428
- Security list (needs user's explicit review): `src/modules/git.rs`, process start, `src/driver/emulate.rs`, `src/link/` pkg-config/cc, `ffi` permission (`src/modules/ffi.rs`), lockdown (`runtime/os/*/lockdown.c`), what the VS Code extension starts / LSP may do — [CLAUDE.md](CLAUDE.md) SECURITY
- Crate rule: "Never add a crate without a PRP line saying why"; files ≤ 500 lines; architecture: stages only depend backwards; codegen never infers types — [CLAUDE.md](CLAUDE.md)
- Simulation testing "Needs a decision first (not in the Draft)"; architecture rule 9 forbids implementing features the Draft doesn't plan — [TODO.md](TODO.md); [CLAUDE.md](CLAUDE.md) ARCHITECTURE 9
- MIR playground (`--emit=mir` + interpreter) is on TODO, "not needed for performance yet" — [TODO.md](TODO.md)
- `@cfg` on items is only an idea (DECISIONS 208): "code for one OS or architecture, every target checked" — [TODO.md](TODO.md) Ideas

### Inferences
- Rule 9 ("never implement … a feature the Draft doesn't plan") likely applies to language features; tooling has historically been planned by PRP + decision (e.g. lsp decisions 132–133). Each new tool would need a decision entry and PRP; any tool that changes language syntax (author-written migrations as attributes, `sometimes` assertions) is closer to a Draft-level feature.
- Capability audit, ffi acceptance, lockdown preview all touch security-listed areas (ffi permission, lockdown) at least by reading them; changes to their behaviour need review, read-only reporting probably less so but CLAUDE.md says "if unsure, stop and ask".

### Gaps
- Did not search BUGS.md content in depth (grep for lsp/test/tool hits only skimmed).

## Q6. Per candidate: reusable pieces, missing pieces, rough size

### Takeaway
Cheapest wins reuse what exists: API snapshot / semantic diff (signatures + c_header), C-surface acceptance (newly_running_c + ffi.rs), lockdown preview (lockdown_kinds), JSON facts (json.rs + Partial). Capability audit is medium once the private call graph is exposed. Schedule exploration and exact allocation profiles are runtime work and large; schedule exploration is the parked simulation plan.

### Cited Findings (per candidate; sources as in Q1–Q5)
- **Semantic diff**: reuse `Partial.signatures`, `names`, `definitions`, `annotations`, `members`, `Checked.callees`; LSP references.rs already keys declarations by file+byte range across offset spaces. Missing: a stable declaration identity across two versions of a program (spans differ), and a body-level comparison; no AST-level diff exists. Size: medium–large.
- **API/ABI snapshot files**: reuse `Partial.signatures`, visibility (`private`/`public`, E0313/E0318), `members`, and c_header.rs / jni_source.rs for the C/JNI surface; long-planned as `lughac api-diff` (visibility.md). Missing: a canonical text format of the public API, a `lughac api` command, compare/accept workflow; target-dependent layouts (`Target::pointer_bytes`, `c_long_bytes`) mean ABI snapshot per target. Size: small–medium.
- **Capability audit / least-authority suggestions**: reuse `Checker.uses` + `effects` + `purity::intrinsic_reason`, hostless.rs's per-export walk and path text, `entry.rs::AMBIENT`, `lockdown_kinds`, `export_capability`. Missing: public exposure of the graph, a per-function "reachable capability set", handling interface dispatch conservatively, suggestions (e.g. parameter `Fs` never used → drop it; `Fs` used only via a `Dir`). Size: medium.
- **C-surface acceptance on update**: reuse `newly_running_c`, `ffi_before`/`ffi` lists, lock `[ffi]` table, `ffi.rs` (first `extern` per package). Missing: listing each package's extern functions and `[link]` inputs, an accept record in the lock; TODO says this needs a security review. Size: small–medium.
- **Fact-sheet badges (LSP/docs)**: reuse hover, docs.rs, `Partial`; LSP lacks inlay hints/code lens (TODO); `lughac doc` doesn't exist (TODO). Missing: the facts themselves (from the capability audit, allocation, purity, hostless E0515 status), a provider. Size: small once facts exist; `lughac doc` medium.
- **Lockdown preview**: reuse `lockdown_kinds` (static), `LUGHA_LOCKDOWN=report` (dynamic, Linux/macOS/Windows). Missing: a static description per target of what each bit allows/refuses (currently only in C comments), a command or hover. Size: small.
- **Schedule exploration**: reuse `LUGHA_SCHED=shuffle:<seed>`, `--shuffle`, virtual time, per-test processes. Missing: a logged chooser, replay of a choice log, multiple-seed runs/PCT, shrinking — exactly the parked simulation-testing plan's core. Size: large; needs a decision first.
- **Exact allocation/RC profiles**: reuse `LUGHA_RC_REPORT=1/2`, tombstones, cycle sites (cells only), `lughac test`'s cycle note parser. Missing: a site on every allocation (codegen + `lugha_rt_rc_alloc` change), per-site counters, machine-readable output, a viewer. Size: medium–large (runtime + codegen + perf cost behind a flag).
- **Portability report per target**: reuse hostless.rs (wasm32 E0515), `Target` (`pointer_bytes`, `c_long_bytes`), per-target known.txt failure lists (tests/arm32/known.txt etc.), E0515/E0488 checks. Missing: running the checker once per target and collecting target-specific diagnostics; platform-specific behaviour (lockdown differences, Android 32-bit time_t, macOS refusing processes) is in comments/docs, not data. `@cfg` doesn't exist. Size: medium.
- **Structural search and author-written migrations (`lughac fix`)**: reuse parser/AST with spans, `Partial` types and definitions, rename.rs's "edit then re-check in memory, refuse on change of meaning", lsp/fixes.rs (one diagnostic → one edit), the formatter (`lughac fmt`). Missing: a pattern language, an AST walker (DECISIONS line 1929 notes "the AST has no general walker"), a way for library authors to ship migrations (possibly language-level → Draft). Size: large.
- **Binding round-trip tests**: reuse tests/exports.rs, export_bytes.rs, c_sized.rs, jni.rs, wasm.rs harnesses, c_header.rs, jni glue, `Target` ABI modules (c_abi_arm32.rs, c_abi_wasm.rs). Missing: a user-facing command generating a C/Kotlin harness from the header; running it under qemu/wine/wasmtime touches emulate.rs (security-listed). Size: medium.
- **MCP/JSON facts interface for AI assistants**: reuse json.rs hand-written JSON, `--diagnostics=json`, `test --json`, `skill`, `explain`, LSP's `Partial` (via `lsp::check`, offline, never runs git). Missing: a stable facts schema, a `lughac facts`/`--emit=facts` command or MCP stdio server; serde_json allowed only in lsp (crate/scope rule). Size: small (JSON emit of Partial) to medium (MCP server).

### Inferences
- A common enabling piece — a public, serialisable "facts" table from the checker (call graph, effects/capabilities per function, public API, per-target diagnostics) — would feed semantic diff, API snapshots, capability audit, badges, portability and the JSON/MCP interface at once.

### Gaps
- Sizes are judgement from file structure, not measured estimates.
- Did not inspect codegen's allocation call sites count to size the profiling change.
