# Build one facts table, then the tools that read it

Build a public **facts table** from the checker first. It would list, for each definition, its call edges, the effects it reaches, its capability set, its public signature and its identity hash. Almost every tool worth building in lughac reads that table, and today the data sits in private fields of `src/check/`. After it, build in this order. **Now:** API and ABI snapshot files (`lughac api`) with a verdict for every target at once; acceptance of new C surface on `lughac update`; a static lockdown preview; and an explanation of which task waits on what when a program deadlocks. **Next:** a capability audit with a committed capability lock; `lughac fix`, which applies the fixes the compiler already knows; `check --since <rev>`, which shows only new warnings; facts in the language server; and a check against every target. **Later:** schedule exploration (the parked simulation-testing plan), allocation and cycle profiles with source sites, round-trip binding tests, an agent (MCP) interface, `lughac doc`, and migrations written by library authors. The case for building these inside the compiler is that the best outside tools are held back by exactly what lughac already owns: Rust's semver checker has spent years trying to get into cargo and is still blocked on type information ([Rust 2026 goal](https://rust-lang.github.io/rust-project-goals/2026/cargo-semver-checks.html)). The research also says what to avoid. Tools that prompt people, or report everything instead of what changed, get ignored. Install-time permission screens were read by **17%** of Android users ([Felt et al., SOUPS 2012](https://www2.eecs.berkeley.edu/Pubs/TechRpts/2012/EECS-2012-26.html)), while CI gates that fail only when authority grows are the pattern that works ([capcheck](https://pkg.go.dev/github.com/git-pkgs/capcheck); [LavaMoat](https://lavamoat.github.io/guides/policy-diff)).

## The checker already knows the answers but keeps them private

The survey of lughac's own code found that the checker computes most of what these tools need. It has the type of every expression and the callee of every call (`Checked.callees`). It has an internal call graph, `Checker.uses`, where each `Use` records the calling body, the callee instance and whether the call goes through a bound (`src/check/instances.rs`). It has an effect table, `Checker.effects`, where each entry gives a name, a reason such as "reads files" and a span (`src/check/purity.rs`). Two walks already run over these. One follows a constant's calls for purity (E0445); the other follows a wasm export's calls to the first thing that needs a host (E0515, `src/check/hostless.rs`). The capability knowledge is there too: `lockdown_kinds` maps `main`'s parameter types to the runtime's lockdown bits (Fs=1, Net=2, Proc=4, Clock=8, Dir=16), `AMBIENT` lists the 15 intrinsics only prelude and std may call, and `export_capability` recognises capability types in export signatures (`src/check/entry.rs`, `src/check/exports.rs`). The `ffi` permission is worked out when modules load (`src/modules/ffi.rs`).

Three things stop tools from using this. **The call graph and effects are `pub(super)`**, so nothing outside `check` can read them. **`Checked` exists only for programs with no errors**, and `Partial` (the language server's view, made even when there are errors) holds names, definitions and signatures but not the graph or effects (`src/check/partial.rs`). And **both walks report only the first offending path**, bounded by `MAX_DEPTH`. So the shared foundation is a new public `Facts` record that the checker fills in for a whole program, errors or not. The driver, the language server and the formatter read it; architecture rule 1 allows that, because the driver is a later stage.

### The foundation: `Facts` and `lughac facts`

| | |
|---|---|
| **Command** | `lughac facts prog.la [--target=T] [--json]`, or `--emit=facts` on `check` |
| **What a user sees** | `fun load(fs: Fs, path: str) -> Config` · reaches: Fs.read · can panic: yes (index, line 42) · allocates · calls C: no · id: `config/load#3f9a…` |
| **Why Lugha does it better** | Capabilities are typed values and C is gated by `ffi`, so "what can this reach" is a type-level fact, not a guess from linker relocations or SSA as capslock and Cackle must do ([cackle](https://davidlattimore.github.io/posts/2023/10/09/making-supply-chain-attacks-harder.html); [capslock caveats](https://github.com/google/capslock/blob/main/docs/caveats.md)) |
| **Reuses** | `Checker.uses`, `Checker.effects`, `purity::intrinsic_reason`, the hostless walk, `Partial.signatures`/`names`/`definitions`, `entry.rs::lockdown_kinds`/`AMBIENT`, hand-written JSON in `src/driver/json.rs` |
| **Missing** | A public `Facts` type made on every check; a per-function reachable set (not first path only); an identity per definition (module path plus a hash of its checked tree with locals renamed by position, split into an interface hash and a body hash); a stable JSON schema |
| **Size** | Small to medium |
| **Constraints** | `serde_json` is allowed only in `lughac lsp`, so the CLI keeps writing JSON by hand or a PRP must say why it needs the crate. Calls through interface values must count as reaching every implementation; this is safe but reports more than happens. The inventory did not confirm whether `uses` records calls through closures and function values, which decides whether the graph is sound |

The evidence for building this first is that it is the input to six or more later tools. The earlier semantic-diff research reached the same conclusion from the other side: about forty diff features reduce to queries over an identity hash, a fact sheet per definition and committed snapshot files. It also borrowed Unison's trick of renaming variables by position before hashing, which makes rename detection exact ([Unison](https://unison-lang.org/blog/writeup-of-our-first-unison-meetup)). Go's newest tooling uses the same shape, one analysis layer with several front ends: `go vet` and `go fix` "are now almost identical in implementation", and the same analyzers run live in gopls ([Go blog, Feb 2026](https://go.dev/blog/gofix)).

## Snapshots and diffs beat prompts and reports

Every tool below turns facts into a **committed text file that changes only when the contract changes**. A local command rewrites the file, and CI only compares. This is the one pattern the security and API research agrees on. LavaMoat says a generated policy gives no security until a person reviews it, and that reviewing each diff is where attacks are caught ([LavaMoat](https://lavamoat.github.io/guides/policy-diff)). capcheck exits 1 only when capabilities are gained ([capcheck](https://pkg.go.dev/github.com/git-pkgs/capcheck)). Kotlin moved its ABI-dump validator into the main Kotlin Gradle plugin in 2.2.0 ([Kotlin docs](https://kotlinlang.org/docs/gradle-binary-compatibility-validation.html)).

### 1. `lughac api`: API and ABI snapshots with a verdict for every target (now)

| | |
|---|---|
| **Command** | `lughac api [--write]` writes `api.txt` (Lugha surface) and `abi/<target>.txt` per export door; `lughac api --check` (CI) compares; `lughac api --diff v0.3.0` checks the tag from git |
| **What a user sees** | `MAJOR: struct Point grew 16→24 bytes on x86_64-pc-windows-gnu, armv7-* (field c_long)` · `MINOR: added pub fun parse_all` · `review: enum Mode gained Fast (breaks exhaustive match)` |
| **Why Lugha does it better** | lughac holds every target's layout rules (`Target::pointer_bytes`, `Target::c_long_bytes`, `c_abi_arm32.rs`, `c_abi_wasm.rs`) and writes the C header and JNI glue itself, so it can give an ABI verdict for all targets without building any of them. abidiff needs a debug build per target ([abidiff](https://sourceware.org/libabigail/manual/abidiff.html)). Kotlin has to guess for targets the host can't compile ([Kotlin docs](https://kotlinlang.org/docs/gradle-binary-compatibility-validation.html)) |
| **Reuses** | `Partial.signatures`, `members`, visibility checks (E0313/E0318), `src/driver/c_header.rs`, `jni_source.rs`, `jni_glue.rs` |
| **Missing** | A canonical text form of the public API; per-target layout rendering; the compare and accept workflow; severity axes (Lugha source, C ABI per target, wasm, JNI, "semantic, please review"), following revapi's binary/source/semantic split ([revapi](https://revapi.org/revapi-java/0.28.4/differences.html)) |
| **Size** | Small to medium |
| **Constraints** | Already planned as `lughac api-diff` in the visibility decision (`docs/decisions/visibility.md`), so no new architectural question. Decision 12 rules out snapshot *crates* (`insta`, `trycmd`) for the test harness, not snapshot files for users. An old tag written for an earlier language version may not parse today; the committed snapshot is the fallback baseline |

This is the best-evidenced tool. cargo-semver-checks has been an official Rust goal since 2024H2 and still is not in cargo. Its 2026 goal names type-checking inside lints (for example `x: i64` becoming `x: String`) as the main blocker, with 245 lints shipped ([Rust 2026 goal](https://rust-lang.github.io/rust-project-goals/2026/cargo-semver-checks.html)). lughac has no such blocker. Elm goes furthest: its package tool works out the version number from the API diff and refuses a wrong bump ([Renovate: Elm versioning](https://docs.renovatebot.com/modules/versioning/elm/)). A `--suggest-version` flag that reads git tags is a cheap follow-on. Before 1.0 it should only describe changes, never fail, as gorelease does at v0.

### 2. C-surface acceptance on `lughac update` (now, after security review)

| | |
|---|---|
| **Command** | `lughac update` prints the delta and refuses to rewrite `lugha.lock` until `lughac update --accept-ffi <pkg>`; CI runs `lughac update --check` |
| **What a user sees** | `pkg sqlite3 a1b2c3→d4e5f6: new extern functions: sqlite3_load_extension; new [link] library: dl. Not accepted; run lughac update --accept-ffi sqlite3` |
| **Why Lugha does it better** | C is the one place Lugha's capabilities can't see through, and `ffi` already makes it explicit per package. Deno treats `--allow-ffi` as allow-all ([Deno](https://docs.deno.com/runtime/reference/permissions/)). Cackle found `unsafe` was by far the most common permission real crates needed, often with no clear reason ([Lattimore 2023](https://davidlattimore.github.io/posts/2023/10/09/making-supply-chain-attacks-harder.html)). Listing *which* C functions and libraries a package reaches is the useful detail |
| **Reuses** | `newly_running_c` in `src/driver/update.rs` (already diffs the lock's `[ffi]` table), `ffi_records` in `src/modules/lock.rs`, `src/modules/ffi.rs` |
| **Missing** | Listing each package's `extern` functions, `[link]` libraries, C files and pkg-config names; an accepted-surface record in the lock (kept apart from regenerated lines, LavaMoat's policy/override split ([LavaMoat](https://lavamoat.github.io/guides/policy-diff))); a reason field for each acceptance, as cargo-vet records `who`, `criteria`, `notes` ([cargo-vet](https://mozilla.github.io/cargo-vet/audit-entries.html)) |
| **Size** | Small to medium |
| **Constraints** | TODO says listing a git package's `extern` functions "needs a security review, like PRP-079", and the `ffi` permission is on CLAUDE.md's security list. Also touches the lock format |

The strongest supply-chain evidence comes from diffing behaviour summaries against the last trusted version. RogueOne catches over 75% of rogue updates with under 5% false positives by diffing data flows across trust domains ([RogueOne](https://par.nsf.gov/servlets/purl/10524214)). Diff-CodeQL flagged every known malicious version in its dataset at about 1.4% false alarms ([Froh et al.](https://www.plai.ifi.lmu.de/publications/scored23-diff-codeql.pdf)). The lock already names the last trusted commit, so lughac has the baseline for free.

### 3. Lockdown preview (now)

| | |
|---|---|
| **Command** | `lughac lockdown prog.la [--target=T]`, also a line in `lughac caps` and on `main`'s hover |
| **What a user sees** | `main(fs: Fs, clock: Clock)` → `linux: Landlock files only, seccomp refuses sockets and exec (kernel 5.13+; skipped quietly on older)` · `windows: processes refused, files read-only (Low integrity), network NOT limited` · `android: no Landlock; folders confined by a walk` |
| **Why Lugha does it better** | Every other tool builds a sandbox policy by tracing a run (audit2allow, Inspektor Gadget, Node `--permission-audit`), and those policies "may allow more access than required" ([RHEL guide](https://docs.redhat.com/en/documentation/red_hat_enterprise_linux/6/html/security-enhanced_linux/sect-security-enhanced_linux-fixing_problems-allowing_access_audit2allow)). In Lugha, lockdown is a pure function of `main`'s signature and the target, so the preview is exact with no tracing |
| **Reuses** | `entry.rs::lockdown_kinds`; `LUGHA_LOCKDOWN=report` in `runtime/os/{linux,darwin,windows}/lockdown.c` for the run-time truth |
| **Missing** | A per-target table of what each bit allows and refuses (today it exists only in C comments) |
| **Size** | Small |
| **Constraints** | Reads, but does not change, `runtime/os/*/lockdown.c`, which is on the security list; reporting only, but the rules say "if unsure, stop and ask". The table and the C code must not drift: a test should compare the preview with `LUGHA_LOCKDOWN=report` on each CI runner |

The preview must state the boundary's real strength, as Node ("a seatbelt") and Deno (run plus write "amounts to escaping the sandbox") do ([Node](https://nodejs.org/api/permissions.html); [Deno](https://docs.deno.com/runtime/reference/permissions/)). The weak spots it has to name are Windows not limiting the network, Android not using Landlock, and Linux skipping Landlock quietly on kernels without it.

### 4. Capability audit and capability lock (next)

| | |
|---|---|
| **Command** | `lughac caps [--why <pkg|fn>] [--write|--check]`, writing `lugha.caps` beside `lugha.lock`; optional `--hints` |
| **What a user sees** | `pkg yaml v1.4→v1.5: now reaches Net` · `path: yaml.load → yaml.$include.fetch → Net.connect (include.la:88)` · `hint: report() takes Fs but only reads under logs/; take a Dir` |
| **Why Lugha does it better** | capslock has to report reflection, `unsafe`, cgo and linkname as catch-all categories, and assumes every block can run ([capslock caveats](https://github.com/google/capslock/blob/main/docs/caveats.md)). Lugha has no ambient authority outside prelude and std (`AMBIENT`), and capabilities arrive as values, so charging each use to a package is exact. Only `ffi` packages become "unconfined: runs C". Narrowing such as `net.only("host:port")` should show as the narrowed value on each edge, following Wyvern's non-transitive authority ([ECOOP 2017](https://drops.dagstuhl.de/entities/document/10.4230/LIPIcs.ECOOP.2017.20)); otherwise narrowing earns no visible credit |
| **Reuses** | `Facts`; the hostless walk's path text; `AMBIENT`; `export_capability`; the capability lock format from tool 2 |
| **Missing** | A per-function reachable capability set, package granularity by default, function granularity on request; least-authority hints only where the checker *proves* the narrower use |
| **Size** | Medium |
| **Constraints** | Reads the `ffi` permission; decision 236 says narrower host capabilities for exports are "not now", so the audit must not suggest them for exports |

The evidence for hints is that over-privilege is common and usually small. Stowaway found about a third of 940 Android apps over-privileged, more than half of those by one permission, mostly from confusing documentation ([Felt et al., CCS 2011](https://comp97109.doc.ic.ac.uk/reading/felt_ccs_11.pdf)). In npm, 31.9% of packages need no fs or network at all ([Ferreira et al., ICSE 2021](https://arxiv.org/abs/2103.05769)). But the proven, quiet feature is the *gained-capability* gate on update, not the full report, which is why the lock and gate should ship first and hints should stay opt-in. capcheck offers package granularity because function granularity makes the lock noisier ([capcheck](https://pkg.go.dev/github.com/git-pkgs/capcheck)).

## Fixes, warnings and the editor reuse what the language server has

### 5. `lughac fix` (next; author migrations later)

| | |
|---|---|
| **Command** | `lughac fix [paths…] [--diff]`; later `lughac fix --from 0.18` for language-version migrations |
| **What a user sees** | `a.la:12 E0417 added missing arms Mode.Fast, Mode.Slow` · `b.la:30 W0103 removed unused variant import` · `2 files changed; re-checked: same meaning` |
| **Why Lugha does it better** | One canonical formatter means every rewrite is reformatted the same way, and the rename machinery already re-checks edited text and refuses any change of meaning (`src/driver/lsp/rename.rs`). Lugha ships breaking changes each language version, so compiler-shipped migrations pay back more than in a stable language |
| **Reuses** | `src/driver/lsp/fixes.rs` (one diagnostic, one edit: E0417, E0501, W0103, E0301), `Partial.missing_arms` and `variants`, rename's re-check, `lughac fmt` |
| **Missing** | Fix-its attached to `Diagnostic` records (so CLI, LSP and JSON share them); an engine that applies non-overlapping edits and re-checks; for migrations, an AST walker, which DECISIONS notes the AST lacks |
| **Size** | Medium for diagnostic fixes; large for migrations |
| **Constraints** | An author-written annotation such as `@fix(inline)` is a language feature, so it needs the Draft (architecture rule 9), not only a PRP |

Go's 2026 rewrite of `go fix` is the model: fix analyzers must be safe to apply, conflicting fixes are skipped with a warning, and the same checks run in the editor ([Go blog](https://go.dev/blog/gofix)). Author migrations are the most proven scaled form: `//go:fix inline` prepared over **18,000 changelists** at Google ([Go blog: inliner](https://go.dev/blog/inliner)), and Coccinelle has over 6,000 Linux commits ([USENIX ATC'18](https://www.usenix.org/conference/atc18/presentation/lawall)). Demand is real: 33% of Go developers name following idioms as a top-three frustration ([Go survey 2025](https://go.dev/blog/survey2025)). The Go team also cites AI: assistants wrote old-style Go and denied newer features existed ([Go blog](https://go.dev/blog/gofix)). A young language with little training data has this problem more, and `lughac skill` can point agents at `lughac fix`.

### 6. `check --since <rev>`: only new warnings (next)

`lughac check --since main` splits diagnostics into introduced, fixed and existing. It matches them by error code and enclosing definition identity, not by line, so moves and reformatting create no "new" warnings. Example: `introduced: W0103 in parse_header (a.la:44) · fixed: 2 · existing: 31`. It reuses JSON diagnostics and `Facts` identity, and needs git access to load the old revision, which must go through `src/modules/git.rs` (security-listed). Size: small once identity exists. The precedent is `infer reportdiff` and SonarQube's "clean as you code", and the earlier research rated it cheap and certain.

### 7. Facts in the language server (next)

Hover on a function gains one line: `reaches Fs, Net(only api.x:443) · can panic · calls C: no`. Call hierarchy, which is on TODO, needs the same exposed call graph, so one piece of work serves both. Inlay hints and code lens do not exist yet (`src/driver/lsp/mod.rs` capabilities). Size: small once `Facts` exists. In capability-safe languages, authority is read from signatures, and the capability research found almost no tooling that shows it in the editor. That gap is Lugha's to fill. Gleam's survey shows users of a small language ask first for editor refactors and code actions ([Gleam survey 2024](https://gleam.run/news/developer-survey-2024-results/)). Constraint: "what the language server may do" is on the security list. Read-only providers should be cleared once, and the server must still never run `git` (decisions 132–133).

### 8. Check against every target (next)

`lughac check --target=all` runs the checker once per target and reports diagnostics that only some targets produce. Example: `wasm32-unknown-unknown: E0515 export count reaches print (via log.write)` · `x86_64-pc-windows-gnu: lockdown refuses processes; main takes Proc`. It reuses `src/check/hostless.rs`, `Target`, E0488 and E0515, and the per-target `known.txt` lists. Platform facts that live only in comments (Android 32-bit dates past 2038, macOS refusing processes under lockdown) must become data. Size: medium. The patterns it follows are Kotlin's `expect`/`actual` completeness per target ([Kotlin](https://kotlinlang.org/docs/multiplatform/multiplatform-expect-actual.html)) and Rust's checked cfg names ([Rust blog](https://blog.rust-lang.org/2024/05/06/check-cfg.html)). Lugha's advantage is that std is embedded, so availability can be data on std items rather than cfgs at each call site. `@cfg` is only an idea (DECISIONS 208), so this tool must not depend on it.

## The runtime is Lugha's own, so it can explain itself

### 9. Deadlock and task dump (now)

When the scheduler finds every task waiting, the runtime prints each task's state before exiting: `deadlock: task 3 (spawned at worker.la:20) waits on recv from chan#7 (made at main.la:9); no live task holds a sender`. The runtime knows every task and channel. Go 1.26's goroutine-leak profile uses the same rule: a goroutine blocked on a primitive no runnable goroutine can reach has leaked, and it costs nothing when unused ([Go 1.26 notes](https://go.dev/doc/go1.26); [Go blog](https://go.dev/blog/goroutine-leak-profiles)). Go's `synctest` turns a deadlock in a test into a failure, not a hang ([pkg.go.dev synctest](https://pkg.go.dev/testing/synctest)). This directly improves a listed known issue ("a deadlock ends the program with every task still waiting"): the behaviour stays, but the user learns why. Missing: a spawn site and wait target per task in `runtime/tasks/`. Size: small to medium. `lughac test` already parses a runtime stderr line for cycles (`src/driver/test_cycles.rs`), so the same route can turn a deadlock into a readable test failure.

### 10. Schedule exploration (later, after a decision)

**One correction to the concurrency notes:** they propose a seeded scheduler as new, but lughac already has one. `LUGHA_SCHED=shuffle:<seed>` and `lughac test --shuffle[=SEED]` pick the next ready task from a seed, and plain tests run on virtual time (`runtime/tasks/tasks.c`). What is missing is the parked simulation-testing plan's keystone: one logged chooser that every nondeterministic choice (next task, `select` arm, test entropy, fault decisions) goes through, so a run can be replayed, shrunk and explored with PCT (`docs/research/simulation-testing/README.md`). The evidence favours randomised strategies over exhaustive ones. In SCTBench, PCT with depth 3 found every bug the other techniques found plus three more, and plain random scheduling was at least as good as schedule bounding ([TOPC 2016](https://www.doc.ic.ac.uk/~afd/papers/2016/TOPC.pdf); [PPoPP 2014](https://www.doc.ic.ac.uk/~afd/papers/2014/PPoPP.pdf)). Command shape: `lughac test --explore=200 [--pct=3]`, printing `failed on seed 0x5e1d; replay: lughac test --seed 0x5e1d --filter t`. Size: large. Constraint: TODO says it "needs a decision first (not in the Draft)", so it waits for a DECISIONS.md entry. A fault-injection hook (FoundationDB's BUGGIFY, where each point fires 25% of the time in simulation ([FDB](https://apple.github.io/foundationdb/testing.html))) is cheap once the chooser exists.

### 11. Allocation and cycle reports with source sites (later)

`LUGHA_RC_REPORT=2` lists live objects, but only `Ref` cells carry a creation site (`lugha_rt_rc_cell_alloc` in `runtime/memory/rc.c`); plain `lugha_rt_rc_alloc` takes none. A site on every allocation, behind a switch, would give `cycle: Ref at a.la:12 → field next → Ref at a.la:30 → back` and per-site counts written as pprof or DHAT JSON, so existing viewers work with no UI. Lugha knows field names from types, which Xcode's memory graph does not show cleanly for closures ([WWDC24](https://developer.apple.com/videos/play/wwdc2024/10173?time=65)). CPython's tracemalloc shows the overhead can be about 1% when off ([bpo](https://bugs.python.org/msg328361)). Size: medium to large (codegen passes a location; the runtime keeps a side table so the 16-byte header stays). Value is performance work, not correctness, and no survey ranked profilers highly among requests.

### 12. Binding round-trip tests (header assertions now; harness later)

`lughac build --shared` can add `_Static_assert(sizeof(Point) == 24)` and `offsetof` lines per target to the generated `.h`. That avoids bindgen's known failure, bindings generated on Linux breaking Windows builds ([bindgen #2787](https://redirect.github.com/rust-lang/rust-bindgen/issues/2787)). This part is small and touches only `src/driver/c_header.rs`. The larger part, `lughac build --shared --selftest`, generates a C or Kotlin program that calls each export with sample values and checks the round trip. The research found no tool that does this for a user's own API; uniffi does it only with hand-written fixtures ([uniffi_testing](https://docs.rs/uniffi_testing)). Size: medium. Constraint: running the harness for another CPU goes through `src/driver/emulate.rs`, which is on the security list.

### 13. Agent interface and `lughac doc` (later)

An MCP mode (`lughac lsp --mcp`, or `lughac facts` over stdio) would give assistants types, facts, explain pages and `lughac fix`. The measured gain from language-server tools for agents is modest: one SWE-bench ablation went from 68.4% to 70.4% and cut turns from 82 to 77 ([SWE-Master](https://arxiv.org/html/2602.03411v1)). Structured compiler errors in a repair loop did better: RustAssistant fixed about 74% of real compile errors ([arXiv 2308.05177](https://arxiv.org/abs/2308.05177)). So the cheap, better-evidenced step comes first: fix-its in `--diagnostics=json` and a "how to fix" section on each explain page. gopls's MCP server shows the safe shape: it does nothing the IDE doesn't, and it asks the client to apply edits instead of writing files ([gopls MCP](https://go.dev/gopls/features/mcp)). `lughac doc` (on TODO) should take its per-target "available on" badges from the same table as `check --target=all`, so docs, hover and checks never disagree. rustdoc took years to stabilise the equivalent ([Rust goal](https://rust-lang.github.io/rust-project-goals/2025h2/rustdoc-doc-cfg.html)).

## Build order and what to leave out

| Order | Tool | Size | Gate before code |
|---|---|---|---|
| Now | `Facts` table and `lughac facts` | S–M | PRP; JSON written by hand or a crate line |
| Now | `lughac api` snapshots, ABI for every target | S–M | PRP (already planned in the visibility decision) |
| Now | C-surface acceptance on `update` | S–M | Security review (`ffi`, lock) |
| Now | Lockdown preview | S | Confirm read-only use of lockdown rules is fine |
| Now | Deadlock task dump | S–M | PRP |
| Now | `_Static_assert` layout lines in headers | S | PRP or chore |
| Next | Capability audit and `lugha.caps` | M | PRP; reuses tool 2's accept format |
| Next | `lughac fix` for diagnostic fix-its | M | PRP |
| Next | `check --since <rev>` | S | Git access only via `modules/git.rs` |
| Next | Facts in hover and call hierarchy | S | LSP security review |
| Next | `check --target=all` | M | PRP |
| Later | Schedule exploration (logged chooser, replay, PCT) | L | New DECISIONS.md entry |
| Later | Allocation and cycle sites, pprof output | M–L | PRP |
| Later | Round-trip binding harness | M | Security review (`emulate.rs`) |
| Later | MCP mode, `lughac doc` | M | LSP security review |
| Later | Author migrations (`@fix inline`) | L | Draft change |

Several ideas came up and are not recommended. **Exhaustive schedule search (loom-style DPOR)** loses to PCT per CPU-hour in SCTBench, and Tokio's loom tests took about six hours in CI ([tokio#5709](https://redirect.github.com/tokio-rs/tokio/issues/5709)). **A ThreadSanitizer build mode** would need the runtime's own synchronisation annotated, `LUGHA_RC_CHECK` already covers Lugha's main sharing mistake, and even Uber, which found over 2,000 Go races, kept race detection out of PR CI as too slow and noisy ([Uber, PLDI 2022](https://ar5iv.labs.arxiv.org/html/2204.00764)). **Interactive permission prompts** fail on the evidence: users accepted 84% of runtime requests ([Bonné et al., SOUPS 2017](https://www.usenix.org/conference/soups2017/technical-sessions/presentation/bonne)), and frequent benign prompts train people to approve without thinking ([Wijesekera et al.](https://arxiv.org/abs/1504.03747)). **Policy generation from traced runs** solves a problem Lugha doesn't have, since `main`'s signature is the policy. **A structured merge driver** makes quieter mistakes as it gets more structural ([MergirafSemi](https://arxiv.org/abs/2608.11345)); a type check after every merge gives most of the safety for almost no cost. **A vulnerability scanner** is mostly an advisory database, a data service rather than compiler knowledge. **A live console or flight recorder** needs a wire protocol and UI for less value than a dump at deadlock. **WIT and component output** is a separate large project while WASI 0.3 language support is "still landing" ([wasi.dev](https://wasi.dev/releases)). **Equivalence proofs, differential fuzzing and cross-domain data-flow diffs** are research-grade and wrong in quiet ways.

## Three risks: noise, prompt fatigue, false confidence

**Noise** is what kills analysis tools. Google counts any finding developers take no action on as an "effective false positive", whatever its technical truth, and Tricorder kept analyzers under about 10% "not useful" ([CACM 2018](https://cacm.acm.org/magazines/2018/4/226371-lessons-from-building-static-analysis-tools-at-google/pdf); [Tricorder](https://www.cs.umd.edu/class/spring2019/cmsc414/papers/tricorder-building-a-program-analysis-ecosystem.pdf)). The defences are built into the plan above: report changes, not states; show the root cause ("struct `Header` changed; 14 functions affected") rather than every caller; default to package granularity; make least-authority hints opt-in and only where proved; and give every finding a way to say "accepted, because…".

**Prompt fatigue** is why every gate here is a file diff in CI and never a question at run time. Never offer a one-key "grant everything"; Deno's `A` key is the warning ([Deno](https://docs.deno.com/runtime/fundamentals/security)). Acceptance must name the package and the change it accepts.

**False confidence** is the subtlest risk. capslock's own docs say matching expected capabilities "doesn't prove a library is correct" ([capslock](https://github.com/google/capslock/blob/main/docs/caveats.md)), and reachability shows that code is reached, not that it is exploitable ([Socket](https://socket.dev/glossary/reachability-analysis)). In Lugha three places can mislead. A package with `ffi` can do anything, so it must be labelled "unconfined: runs C", never given a tidy capability list. The lockdown preview must not promise what the kernel skips quietly; a CI test should check it against `LUGHA_LOCKDOWN=report`. And calls through interface values make every graph over-approximate, so tests are over-selected and capabilities over-reported. That is safe, but it must be labelled "may" rather than "does". Where an answer cannot be known (C code, an old revision that no longer parses), the tool should say "unknown" and why.

## Conclusion

The ranking changes what "developer tools" means for lughac. The work is less a set of separate commands than a single **memory of what each definition is and what it can do**, kept in files that diff well. Once the checker publishes `Facts`, the API snapshot, capability lock, C-surface gate, lockdown preview, editor hints and `check --since` are each a small renderer over the same records. That is also the only way they will stay consistent with each other. The runtime tools are the separate track, and the cheapest of them, explaining a deadlock, fixes a known issue users already hit.

Two gaps in the evidence should shape expectations. No study measures how *developers* react to capability or permission reports in build tools, so the anti-noise rules here are borrowed from phone users and from Google's linter data. Nor does any survey rank capability audits or concurrency explorers highly among requests. What people ask for is fixes, trustworthy dependencies and editor refactors. The strongest pitch for Lugha's distinctive tools is therefore not that users demand them. It is that only Lugha can make them exact (ABI for every target without building, authority read from types, lockdown known before running), and exactness is what keeps a security tool quiet enough to stay switched on.
