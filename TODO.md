# TODO — lugha

What's next. Shipped work is in CHANGELOG.md (and the spec's §11 milestone table); questions that need a decision go in DECISIONS.md. Every feature below needs a PRP before code. Done items are removed, not ticked.

---

## Known bugs and limits

BUGS.md holds the bugs understood but not fixed, with the fixes weighed. The ones found writing the Lugha skill (milestones 230–237) are fixed; CLAUDE.md's "Known issues" lists the specified behaviour that looks like a bug.

## Language and library

- [ ] **Deterministic simulation testing** (parked 2026-12-02): simulated machines, network, disk and clock under one seed, with replay; the research, the plan and the open questions are in `docs/research/simulation-testing/`. Needs a decision first (not in the Draft).
- [ ] **Tools built on the compiler** (researched 2026-12-04; the facts table, `lughac api` with the C ABI, the header's layout assertions, the deadlock report and `lughac diff` are done): C-surface acceptance on `lughac update`, a lockdown preview, a capability lock, `lughac fix`, `check --since`; the plan, the order and the open questions are in `docs/research/compiler-tooling/`. Each needs a PRP; the `ffi` and lockdown parts need the user's security review.
- [ ] **JSON, later:** base64 bytes; adjacent (`{"type": …, "content": …}`) and untagged enums, if asked.
- [ ] **Boxes and bytes** (v16 §12): editing a box in place (`r.with`); a bounds-checked byte buffer.
- [ ] **`Proc`:** streaming pipes to a running child and timeouts (found with oyster). Needs the user's security review.
- [ ] **Parsing values back from text.** Also module paths in printed type names, so two modules' `Point`s print differently.
- [ ] **One-element tuples.**
- [ ] **`.len()`** as a method beside the `.len` field.
- [ ] **Format specifiers chosen at run time.**
- [ ] **Literal patterns on `f64`.**
- [ ] **Small values stored inline in interface values** (an optimisation only).
- [ ] **The stack check: measure and optimise** (after PRP-237): fib is 35% slower and fannkuch 4% (target 3%). Skip the check in functions whose frames are small and that call nothing (as Go does), and move it past a function's early returns (shrink-wrapping: fib's base cases then check nothing).
- [ ] **Maps: measure and optimise** (after PRP-236, user's call): SipHash-1-3 made `wordfreq` about 18% slower (target 10%). End a string with a `0xff` byte in a buffered byte stream, as Rust does, instead of a length word (about 4 rounds for a short word instead of 6); then a SwissTable-style table (groups of control bytes), where most of the gap to Rust's 0.15 s lies.
- [ ] **Packages, more:** a registry; `ssh` URLs; branches or commits as requirements; two versions of one package in a build; full version ranges and pre-release versions.
- [ ] **Imports, more:** re-export chains (`m.v.w.X`), a `--package` flag, package-level (not `public`) re-exports.
- [ ] **Listing a git package's `extern` functions at `lughac update`.** Needs a security review, like PRP-079.
- [ ] **Checking the program's own `[package]` version,** e.g. against a minimum `lughac` version.
- Ruled out by the user (session 127): full Unicode `char` classification and case tables (§11's exclusion stands).

## Concurrency (v17)

- [ ] Built-in supervisors (restart policies), links/monitors; a stack overflow inside an actor ending only that actor. (Generic actors, actors as interface values, bounded mailboxes and actors on several threads shipped in milestones 201–210.)
- [ ] **Guest mode for loop-owning frameworks** (after PRP-247, the user's call: later, alongside macOS): a wake fd and "run the tasks ready on this thread, then return", so `gtk_main()`, Qt's `exec()` and Cocoa's run loop deliver queued callbacks (the Draft, §4.8).
- [ ] **Cancelling's lock, only if measured:** a scope's own spawn and finish bookkeeping has its own lock (PRP-245), but failing, cancelling, deadlines and shields still share the scopes lock. If a program shows it contended, move them to the scope locks, parent before child, as Go's `context` does.
- [ ] **One task spawning many, on one worker** (after PRP-245, the user's call to ship with the miss): `bench/measure/scaling` spawn_many 1.41 s against 1.33 s at milestone 212. Its tasks are all queued before any finishes, so the stack cache never gets one back, and each finished stack past the cache still gives its pages back (`madvise`, about 40% of a spawn); without that call it ran in 0.78 s. Ideas: keep every finished stack's pages until its worker parks (pool included), at the cost of holding a burst's memory while the program stays busy; a scope lock taken in name only on one thread, as the scopes lock was.
- [ ] **The `park` false deadlock under ThreadSanitizer, rarely** (`tests/scheduler_stress.rs`): milestone 214's fix took it from about 1 run in 100 to none in 600, but it came back once during PRP-250's run (none in 200 more runs then). A timer racing the last worker's deadlock check, still; find it with the harness looping the case under ThreadSanitizer.
- [ ] **ThreadSanitizer on a Mac:** the runtime's ThreadSanitizer builds (`tests/workers.rs`, `rc_alloc_threads.rs`, the `scheduler_stress.rs` harness) crash with no report or hang on CI's Mac where the plain builds pass, so they run on Linux only. Find whether it's macOS's TSan and the runtime's stack switches or a race only the Mac's layer has.
- [ ] **The macOS (Apple Silicon) job was cancelled once after 15 minutes** (2026-12-14, run 49295687100's first attempt, on a printer-only change): no step failed and its log was never kept (GitHub answers 404), so the runner was most likely lost; the rerun passed. If it happens again, give the job a `timeout-minutes` and see whether one program hangs past perl's 60-second alarm. It happened again on 2026-12-14 (run 49327626074, the MIR strings branch, a change off the build path): cancelled at 15 minutes, then cancelled again on the rerun while still waiting for a runner, no step run either time; merged on the user's okay with every other job green. Again on 2026-12-15 (run 49560611695, the MIR split, no build-path change): cancelled before any step ran; the rerun passed. And again on 2026-12-15 (run 49589938802, MIR operators): the same, the rerun passed; three times in two days, so giving the job a `timeout-minutes` and a retry is worth doing. Again on 2026-12-22 (run 51023166003, the `-O2` slot-sharing fix): cancelled at 15 minutes before any step ran; the rerun passed. The API shows why: the job never got a runner (`runner_name` empty), so a `timeout-minutes` can't help. `.github/workflows/retry.yml` now reruns a CI run's failed jobs once when the only ones not green are Mac jobs cancelled without a runner; if a second attempt loses its runner too, look at moving the job to another macOS image. That happened the same day on the branch adding the retry (run 51040018851): both attempts waited exactly 15 minutes with no runner, four losses that day, while another `macos-15` job got one; merged on the user's okay with every other job green.
- [ ] **`foreign_threads`'s `a_spawned_callback_from_cs_thread_runs_as_a_task_that_may_wait` hung once** (2026-12-16, run 49802641324's first attempt, "Tests 3/4", on the MIR hand-over branch, which changes nothing on the build path): it ran to nextest's 600-second timeout while the job's other 637 tests passed, and passed on the rerun. A callback from a C thread waiting on a task that never wakes it: if it hangs again, run it in a loop locally and look at where the waiting task parks. The same file hung again on 2026-12-17: `every_kind_of_wait_on_cs_thread_is_refused_and_leaves_nothing_behind` (run 50170277282's first attempt, "Tests 4/4", on the MIR runtime-values branch, which changes nothing in the runtime) ran to the timeout and passed on the rerun. Two tests waiting from a C thread now, so the cause is likely shared: look at how a refused wait on a foreign thread returns.
- [ ] **`segv_from_c.la` failed once on 32-bit ARM under qemu** (2026-12-12, the nightly run 48998081860, "Linux on 32-bit ARM (qemu)"): `collections/growable_arrays/segv_from_c.la` failed (510 passed, 1 failed), on a commit that passed the nights before and after. A fault raised in C under qemu-arm's signal emulation, rarely mishandled, or a real race in the runtime's fault path on 32-bit: if it comes back, run the case in a loop under `qemu-arm` locally.
- [ ] **Timer tests flaky on a loaded CI runner, rarely:** `tests/tasks_runtime.rs`'s `sleepers_wake_by_deadline` once woke its 10, 20 and 30 ms sleepers as 10, 30, 20, and `scheduler_stress.rs`'s `a_select_racing_its_cases_and_a_timeout_loses_nothing` once had ThreadSanitizer report `add_sleeper` against `run_due_timers` on one fiber's wake time, under two workers' heap locks (2026-11-27, CI only; each passed on a rerun and in 15 local runs). The same race report came back on 2026-12-16 (run 49847046529's first attempt, "Tests 3/4", on the MIR `release … except` branch, which changes nothing on the build path), and passed on the rerun: twice now, so more likely a real race than ThreadSanitizer missing an order. A third time on 2026-12-18 (run 50309488925's first attempt, "Tests 3/4", on the iterator-copy fix, which changes only codegen's loops): the same `add_sleeper` (from `lugha_rt_task_select`) against `run_due_timers` (from `steal_work`), passing on the rerun. A fourth on 2026-12-21 (run 50748654552's first attempt, "Tests 1/4", on the MIR exports branch, which changes nothing in the runtime): the same `add_sleeper` from `lugha_rt_task_select`, passing on the rerun. Real-time gaps of 10 ms on a busy machine, or ThreadSanitizer missing the order a task's hand-off between workers gives: find which.
- [ ] **macOS job cancelled once, with no step failing** (2026-12-04, the multiline-strings branch's run 47394780957): "macOS (Apple Silicon)" ended cancelled while every other job was green, and passed on its rerun. A runner lost or a job timing out: if it recurs, see which step it stops in.
- [ ] **chanping: measure and optimise** (after PRP-243, the user's call to ship with the miss): 0.29–0.38 s against 0.18 s at milestone 209; on one worker 0.36 s since PRP-244, whose channel locks are real atomics even then (the shared lock was free on one thread). Where it goes, from a C harness: re-reading the thread pointer on every runtime access (a task may move threads, so a cached thread-local address would be wrong), the lock's sections on each send and receive, the run-next exchanges. Ideas: pass the worker down explicitly through the hot paths so it is read once per call; a channel lock per channel (next PRP) so a ping-pong takes no shared lock; checking whether the compiler keeps a thread-local address across calls only where it can't (asserted by a test on the runtime's assembly).
- [ ] **Waiting: measure and optimise** (after PRP-240): the parking handoff made `chanping`, two tasks ping-ponging over a channel, about 13% slower (0.154 s to 0.176 s), and the thread-local `Worker` record (PRP-241) another 3%; the other benchmarks didn't move. Most of it is the extra state checks on every wait and wake (`is_waiting`'s two compares, `park_finish` at each switch), measured in a C harness against the runtime; try numbering the wait states so one compare tests both, and completing the park inside the switch itself. Measure again once several workers run, where the compare-and-swaps come back.
- [ ] **Helper threads: quick calls inline.** A small file read through a helper costs about 21 µs against 3 µs inline (`bench/RESULTS.md`): try each call in place first and hand it over only when the kernel says it would wait (`openat2`'s `RESOLVE_CACHED`, `preadv2`'s `RWF_NOWAIT`), and measure again.

## Portability — one platform at a time

Done: portable x86-64 binaries (`--cpu`), `$LUGHA_CC`, Linux on ARM64 with AAPCS64 struct passing (milestones 130–134); foreign targets through `zig cc` and Linux musl (milestone 247, Draft Part 9 step 1); `run`/`test --target` under qemu, ARM and musl in CI (milestone 248, step 2); 32-bit ARM Linux and 4-byte pointers (milestone 296, step 6b); WebAssembly modules for hosts that give nothing (milestone 297, step 7's first part). The rest is v18's Draft, Part 9.

- [ ] **WASI programs** (step 7's second part): `main`, capabilities and one worker on `wasm32-wasip1`, panics unwinding again.
- [ ] **A Lugha guest for Rapidkoi:** the counterpart of `rapidkoi-rust`, in its own repository, over `wasm32-unknown-unknown` modules; check one opens in `../rapidkoi`'s `./main`.

- [ ] **More tasks on 32-bit:** fixed 1 MiB stacks allow about 2 500 at once; growable stacks would lift it.
- [ ] **ARM32 on real hardware:** CI runs it under qemu, where lockdown doesn't apply; check seccomp and Landlock on a Raspberry Pi.

- [ ] **`[build]` in `lugha.toml`** (`cpu`, target): not in the Draft's Part 9 yet.
- Step 3 (C1) is done: the OS layer and the runtime's folders (milestone 249), sockets at the operation level (milestone 250).
- [ ] **C2 — Mac runtime, the rest** (hello world runs: milestone 251; helper threads, pipes, signals and limits checked against XNU: milestone 253; folders confined: milestone 254; lockdown, sockets and processes: milestone 255; the program suite on CI's Mac: milestone 256): lughac itself on a Mac: milestone 287, on Windows: milestone 288. No Intel Macs (decision 228). TLS and crypto for a Mac build: milestone 257; certificates checked by the Mac's own verifier: milestone 258.
- [ ] **Signed downloads:** notarize the Mac's and sign Windows' (they need an Apple Developer account and a code-signing certificate); then an install script, and Homebrew and winget.
- [ ] **C3 — Mac calling rules and linking:** Apple's AArch64 differences (variadics), Mach-O, signing; built and tested on a Mac runner.
- [ ] **Across JNI, more types:** extern structs as Kotlin data classes, arrays, and Lugha calling back into Kotlin (decision 229; milestone 286 has numbers, strings and handles).
- [ ] **Capabilities for exported functions:** a library's `lugha.toml` granting some (`[library] allow = ["net"]`), supplied when C calls (decision 230).
- [ ] **Android on a phone:** run the cases on a real ARM64 device (`adb`); CI runs only the x86-64 emulator.
- [ ] **E — WebAssembly (wasm32-wasi):** decisions first (tasks with no threads, or none; which capabilities and std modules exist). Large.

## Compiler internals

- [ ] **MIR, next steps** (`docs/research/mir.md` §5; integers and control flow done, milestone 334; ranges and casts, 335; data and patterns, 336; strings and floats, 337; counting, 338; unwinding, 339; `defer`, 340; `debug` and array methods, 341; generics, 342; methods, 343; `mut` parameters, 344; built-in methods, 345; function values and closures, 346; closure environments, 347; operators and constants, 348; tasks and channels, 349; interfaces, 350; iterators and the runtime's string methods, 351; `char`, 352; small gaps, 353; maps and sets, 354; boxes, 355; format specifiers, 356; scope settings and shields, 357; program input, 358; actors, 359; derive intrinsics, 360; the last language gaps, 361; rings and handlers, 362; the system's calls, lowered but never run, 363; function and actor wrappers, 364; handing over and borrowed bindings, 365; borrowed copies and counts, 366; `release … except`, 367; wider handing over, 368; compiled from with `--via=mir`, 369; counting and unwinding from it, 370; arrays and boxes from it, 371). `tests/mir.rs` prints how many cases lower and the commonest gaps (programs reaching the system lower but are never interpreted; extern C calls (`c_malloc`, `puts`, `strlen`, …) and C pointers, a program's own `Console` (calls on one lower to the built-in printing) and a `Ref`'s debug form around a hand-written `Debug` are left too). In order:
  - [ ] Panic messages compared on stderr: `panic(msg)` carries its place now, but a `@caller_location` function's panic doesn't yet (`unwrap`), nor the runtime's own (an index out of bounds).
  - [ ] Fix codegen rerunning defers when a deferred statement panics (BUGS.md).
  - [ ] Closures, interfaces, generics after monomorphisation; printing through `Display` instead of the interpreter's own.
  - [ ] **Hand an iterator over instead of copying its box** (both builds): `iter_sum`, `iter_collect_set` and the other prelude functions looping over an `Iter` parameter copy its box on the first `next`, as the spec's hidden copy requires, even when the caller passed a temporary it is done with (`[1, 2].iter().sum()`). The checker's liveness counts `for x of p` over a parameter as a read, not a store; counted as a store, a last use would make the function keep `p`, and its owning instance would take the caller's temporary without a copy. Codegen's owning instances keep only values holding arrays, so it needs them for interface values too. About 80 of the suite's array copies are this.
- [ ] MIR→LLVM, next slices (`--via=mir`; `tests/mir_build.rs` builds and compares every case it covers, counting checked against codegen's live objects, array copies printed: all 485 it lowers today, the commonest gaps printed; every case's stderr compared too, the build's warnings aside). Every suite program now lowers, and the MIR's builds were measured against codegen's: level in size, peak memory and time across the suite, and on the benchmarks once arrays are owned once per loop and the prelude is internal (`bench/run.py --lang lugha,lugha-mir`). Left: arrays inside arrays (`grid[i]` in a loop over `j`) aren't owned once per loop as codegen's are; a `Ref`'s debug form copies its contents out (`ref_cycles.la` peaks at 11.3 MB against 8.9 MB); calling the real console directly when a `Console` value holds it, in both builds. The interpreter's retains are down to 313,961 (from 2,480,293); what's left is mostly environments built per task (`many_tasks.la`) and maps of closures (`channel_cycles.la`).
  - [ ] Overflow and other operator panics, index panics and `[v; n]`'s negative count from `--via=mir` point at `file:1:1`: the MIR's `Binary`, `Index` and `Repeat` carry no place yet. Give the MIR's panicking rvalues their source offset, then compare stderr too.
  - [ ] Codegen's IR order isn't deterministic for some programs: `text/printing_anything/more.la` and `anything.la` emit their derived `Debug` instances in a different order from run to run (found comparing codegen's IR before and after the MIR path's split). Same behaviour, but builds aren't byte-for-byte reproducible: find the map iterated in hash order.
  - [ ] **An `i32` index's panic from the MIR prints it unsigned:** `let i: i32 = -1; xs[i]` panics with "the index is 4294967295" in a `--via=mir` build (on main before channels), "-1" in the default build (`collections/bytes_and_indexes/index_panic.la`). The MIR widens a narrow signed index as unsigned for the message.

## Editor support and tools

- [ ] **Expression error nodes** — keep a broken statement with a hole, so `foo(p).` on the broken line completes too.
- [ ] **Lexer recovery** — tokens up to an unclosed string, so a fresh `"` without auto-closing doesn't lose the tree.
- [ ] Format Selection (the statements or items a selection touches).
- [ ] Formatter: break long binary chains and method chains; `fmt --check` in CI once the repo's own `.la` files are formatted (moves panic lines).
- [ ] Later quick fixes: did-you-mean for any undefined name (E0301), an import for a user module.
- [ ] **Go to Implementations** — from an interface method to every type's.
- [ ] **A read-only view of bundled sources** (`std`, the prelude) for hover and definitions that land there.
- [ ] **Bundling** the extension (vsce warns about 231 files; needs a bundler such as esbuild as a dev dependency).
- [ ] **Publishing** the extension to the Marketplace and Open VSX (publisher accounts, a token as a CI secret).
- [ ] Tests in the editor, later: a Debug profile (needs debug info), test items from unsaved text, UTF-16 columns from `lughac test --list`.
- [ ] **Outline and breadcrumbs** (`textDocument/documentSymbol`).
- [ ] **Go to Symbol in Workspace** (`workspace/symbol`, `Ctrl+T`).
- [ ] **Highlight uses** (`textDocument/documentHighlight`).
- [ ] **Inlay hints** (`textDocument/inlayHint`) — a `let`'s inferred type and parameter names at calls.
- [ ] **Iterator helpers as methods:** `it.map(f)` and the other helpers of any `Iter` still come from a name table (`check/iter_helpers.rs`); make them `Iter`'s default methods once interface defaults can take their own type parameters.
- [ ] **`min`/`max` on floats:** `math.min`, `math.max` and `math.clamp` take `T: Ord`, which floats aren't since milestone 168; give floats their own (`math.fmin`/`fmax` following IEEE `minNum`, or `T: Float` versions), decided in a PRP.
- [ ] **Imported enum qualifiers:** in `Msg.Launched` with `Msg` imported (`import m { Msg };`) the checker records no definition for `Msg`, so Go to Definition, References and semantic tokens miss it (found building milestone 154).
- [ ] **Run from the editor** — a "▶ Run" code lens running `lughac run`; needs a security review (it starts programs).
- [ ] **Debugging** — breakpoints and stepping through a Debug Adapter; needs debug info (DWARF) from codegen first. Large.
- [ ] **Call hierarchy** (`callHierarchy/*`).
- [ ] **Go to Type Definition** (`textDocument/typeDefinition`).
- [ ] **Smart expand selection** (`textDocument/selectionRange`).
- [ ] **Folding by syntax** (`textDocument/foldingRange`).
- [ ] **A `lughac doc` tool** (HTML from doc comments).

## Ideas — noted, not scheduled

- **Decorators:** user-written `@name` attributes that wrap a function, as Python's do (`@logged`, `@memo`); `@` is already reserved for them. Needs a way to wrap any signature (variadic generics or compile-time rewriting). Also `@test(skip)`-style arguments.
- **`@cfg` on items** (DECISIONS 208): code for one OS or architecture, every target checked; with portability stage C1.
