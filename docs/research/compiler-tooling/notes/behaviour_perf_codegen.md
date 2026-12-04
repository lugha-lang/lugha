# Behavioural, performance and compiled-output diffing (for a compiler-integrated semantic diff)

Research date: 2026-12-04. Sources are mostly tool docs and papers; dates noted where known. Context: a small statically typed language compiled via LLVM 21 to native code and wasm, with a C runtime that counts references, tasks/channels, panics, per-target builds, a test runner and benchmarks.

## Semantic equivalence checking between versions (SymDiff, differential symbolic execution, regression verification, Alive2, "pure refactoring" verdicts)

### Takeaway
There is a 15-year line of work on proving or refuting that two versions behave the same: SymDiff (mutual summaries over Boogie), regression verification (RVT, bottom-up over the call graph with uninterpreted functions for already-proven pairs), differential/shadow symbolic execution, and Alive2 (bounded SMT translation validation of LLVM IR). The reusable trick for a compiler is the *decomposition*: match functions across versions, abstract proven-equal callees as uninterpreted functions, and check only changed functions. A full prover is heavy; a bounded, per-function "equivalent / differs on input X / unknown" verdict is realistic, and Alive2 shows bounded checking with zero false alarms is a credible design point.

### Cited Findings
- SymDiff (Microsoft Research, Lahiri, Hawblitzel) does "differential program verification": it states and proves properties of the *differences* between two versions (equivalence and more general relational properties), with a specification language of "mutual summaries" relating procedures across versions, and can infer simple differential invariants. — [SymDiff project page](https://www.microsoft.com/en-us/research/project/symdiff-differential-program-verifier/)
- SymDiff is language-independent, working on the Boogie intermediate language, with front ends (C available) translating into Boogie; Lahiri frames it as catching unintended semantic differences during evolution, and notes that procedure-level equivalence rarely holds for feature additions or bug fixes, hence the focus on *relational* properties ("differential assertion checking", verifying bug fixes; FSE'13, PLDI'14, CAV'15). Project material dates from about 2015–2016. — [SymDiff project page](https://www.microsoft.com/en-us/research/project/symdiff-differential-program-verifier/); [Lahiri slides](https://homes.cs.washington.edu/~akcheung/pnw16/lahiri.pdf)
- Regression verification (Godlin & Strichman; Acta Informatica 2008 inference rules for recursive procedures; STVR 23(3), 2013): Hoare-style proof rules for equivalence of recursive functions under several notions of input/output equivalence. The RVT tool for C goes bottom-up over the two call graphs, abstracts already-proven-equivalent functions with uninterpreted functions, turns loops into recursion and abstracts recursive calls likewise. — [MSR talk page](https://www.microsoft.com/en-us/research/?p=181920); [Strichman grand-challenge paper](https://ofers.dds.technion.ac.il/publications/grand-challenge.pdf)
- RVT's known limit: it works when recursive functions are in lock-step and typically fails otherwise; follow-ups address unbalanced recursion (Strichman & Veitsman, FM 2016) and multiple recursive calls (Sayedoff & Strichman, 2022). — [Veitsman slides](https://cs.tau.ac.il/~maon/misc/vday-2016/vday-2016-maor.pdf); [arXiv 2207.14364](https://arxiv.org/abs/2207.14364)
- Differential symbolic execution (Person, Dwyer, Elbaum, Păsăreanu, FSE 2008, pp. 226–237): summarises each version symbolically and characterises input/output differences; unchanged code is replaced by uninterpreted functions to cut cost. — [bibtex record](https://bibtex.github.io/FSE-2008-PersonDEP.html); [PASDA, arXiv 2311.08071](https://arxiv.org/pdf/2311.08071)
- Shadow symbolic execution (Cadar, Palikareva, Kuchta; ICSE NIER 2014, TOSEM 2018) runs old and new versions in one symbolic execution, the old "shadowing" the new, and emits a test input whenever they diverge. — [Imperial SRG project](https://srg.doc.ic.ac.uk/projects/shadow/index.html); [TOSEM PDF](https://core.ac.uk/download/157801155.pdf)
- PASDA (2023) is a partition-based semantic differencing approach that classifies input partitions as equivalent/non-equivalent with "best effort" classification for undecided cases — i.e. three-valued verdicts are standard in this field. — [arXiv 2311.08071](https://arxiv.org/pdf/2311.08071)
- Alive2 (Lopes, Lee, Hur, Liu, Regehr; PLDI 2021): bounded translation validation of LLVM IR, described as the first fully automatic such tool supporting all of LLVM's forms of undefined behaviour; loops are unrolled to a bound (can miss bugs beyond it); designed for zero false alarms; found 47 new bugs in LLVM's unit tests; open source with a web version. — [PLDI'21 paper](https://www-old.cs.utah.edu/~regehr/alive2-pldi21.pdf); [PLDI page](https://pldi21.sigplan.org/details/pldi-2021-papers/5/Alive2-Bounded-Translation-Validation-for-LLVM)
- A 2026 arXiv paper (2609.19583) on LLVM translation validation with LLMs and Lean names Alive2's limits as solver scalability, fixed-bitwidth reasoning and loop unrolling. — [arXiv 2609.19583](https://arxiv.org/pdf/2609.19583)

### Inferences
- Compiler-integrated "pure refactoring" verdict, realistic tiers:
  1. **Syntactic/normalised equality**: after desugaring, alpha-renaming locals and canonicalising the typed IR, two function bodies are identical → "equivalent (structurally)". Cheap, certain, covers renames, reformatting, extract-variable, reordering of independent declarations.
  2. **IR-level equality after the compiler's own normalisation** (e.g. compare the optimised LLVM IR of each function at a fixed -O level, modulo symbol names) → "same machine meaning on this target". Cheap, and directly within the compiler's reach; false "differs" possible but no false "equal".
  3. **Bounded SMT check of changed pure functions** (RVT/Alive2 style: callees proven equal become uninterpreted functions; loops unrolled to k) → "equivalent up to bound k", or a concrete counterexample input. Feasible for integer/bool/struct code; hard for heap, RC objects, tasks/channels and FFI, which should yield "unknown".
- Lugha's semantics help here: no implicit conversions, overflow always panics (so arithmetic is total-or-panic, not wrapping UB), `as` never loses information. Panic must be modelled as an observable outcome (a refactoring that changes *which* input panics is not pure).
- A counterexample-producing checker doubles as a test generator: emit the diverging input as a ready-to-run `@test`.
- Alive2 itself could be used offline to validate lughac's own codegen changes (old vs new compiler on the same program) — that's a compiler-development diff, not a user-facing one.

### Gaps
- I did not verify SymDiff's current maintenance status (project material is ~2016) nor whether Alive2 has been adapted to LLVM 21 specifically.
- I found no source on production compilers shipping a built-in equivalence verdict for user code; this appears to be an unoccupied niche (absence of evidence, not confirmed).

## Differential testing/fuzzing between versions, change-targeted test generation, snapshot/golden diffing

### Takeaway
Run old and new builds on the same generated inputs and report divergences: BERT, DiffGen, EvoSuite's regression mode and (2025) the LLM-based Testora all do this, and all share one problem — they find differences but can't say if a difference was intended. Snapshot tools (insta) solve the "intended?" problem with a human review step. A compiler that already has a test runner, a `run` command with exit codes/stdout, and per-function type info is well placed to do differential runs of changed functions and to show golden-output diffs for review.

### Cited Findings
- BERT (Jin, Orso, Xie; "Automated Behavioral Regression Testing"): generates tests aimed at changed classes, runs them on both versions, compares behaviour, needs no external oracle; found real regression faults. — [Illinois record](https://experts.illinois.edu/en/publications/automated-behavioral-regression-testing/); [Orso WODA'08 slides](https://research.cs.wisc.edu/woda-2008/slides/p36-orso.pdf)
- DiffGen (Taneja & Xie): instruments the two versions with added branches that are only coverable when the versions' behaviour differs, then lets a coverage-driven test generator hunt for them; developers judge each failing test as intended change or regression. — [DiffGen paper](https://www.academia.edu/2842608/DiffGen_Automated_Unit_Test_Generation_for_Regression_Testing)
- EvoSuite regression mode (Shamshiri et al., FSE 2015) notes pre-existing tests often fail to exercise changed behaviour; in a later study of merge semantic conflicts, EvoSuite's differential mode was the best tool, detecting 47 of 89 behaviour changes. — [Shamshiri FSE'15](https://cs.unibg.it/esecfse_proceedings/fse15/p1038-shamshiri.pdf); [arXiv 2310.02395](https://arxiv.org/pdf/2310.02395)
- Testora (2025): an LLM generates tests exercising the modified code, runs them on both versions and uses the PR's natural-language description as oracle to classify differences as intended/unintended; found 30 PRs with unintended behaviour changes (19 regression bugs, 11 accidental bug fixes). — [arXiv 2503.18597](https://arxiv.org/html/2503.18597v3)
- Shadow symbolic execution (above) also generates divergence-revealing inputs automatically. — [Imperial SRG](https://srg.doc.ic.ac.uk/projects/shadow/index.html)
- insta/cargo-insta (Rust): snapshot assertions write pending snapshots; `cargo insta review` lets a human accept/reject each diff interactively; in CI, snapshots are not updated by default. — [cargo-insta README](https://docs.rs/crate/cargo-insta/1.18.2/source/README.md)

### Inferences
- Realistic compiler features:
  - **`diff --run`**: build both versions, run the existing `@test`s and `tests/programs`-style cases against both, and report "same stdout/exit/panic" vs divergences per test — a behavioural diff with zero new machinery. Lugha's deterministic options (`LUGHA_WORKERS=1`, the test runner's virtual time for plain tests) make outputs comparable.
  - **Changed-function fuzzing**: the checker knows parameter types, so it can auto-generate inputs (property-based, type-directed) for each changed/added public function and run old vs new side by side, reporting the first diverging input as a minimal `@test` to paste. Restrict to functions whose signature is unchanged and that don't touch `$os`/C (the compiler already tracks host-reaching code for E0515 — that analysis could gate which functions are safe to fuzz).
  - **Snapshot review**: a golden-output mode for `lughac test` with an accept/reject review loop (insta-like), integrated into the diff output.
  - **Intent classification** (Testora-style) is beyond a compiler; at most it could print divergences grouped so a human or an AI assistant can judge them.
- Divergence should include panics, exit codes, leaked objects (`LUGHA_RC_REPORT`), and deadlocks — runtime-observable outcomes the language already defines.

### Gaps
- Did not research property-based tools specifically (QuickCheck/Hypothesis "targeted at changed code") or Go/Rust fuzzers' differential modes; no sources gathered.
- Compiler Explorer's diff view was not confirmed by any source fetched.

## Performance diffs (benchmarks, instruction counts, size, allocation, IR/asm, optimisation remarks)

### Takeaway
Mature practice: (1) measure with a low-noise metric (instruction counts via Cachegrind/Callgrind, as rustc-perf and Gungraun do) and (2) gate with statistics (Bencher's t-test/z-score thresholds, CodSpeed per-benchmark thresholds). Size diffs (twiggy diff for wasm, bloaty) and LLVM's own tools (llvm-diff, opt-diff.py over optimisation-remark YAML) cover the output side. A compiler can add something none of these have: attributing size/instruction/remark deltas to *source-level* functions and generics it knows about, and counting runtime events (allocations, RC increments, task switches) it instruments itself.

### Cited Findings
- rustc-perf/perf.rust-lang.org uses `instructions:u` as its default metric because instruction counts are a high-quality, low-noise proxy for wall time. — [Rust internals thread](https://internals.rust-lang.org/t/what-is-perf-rust-lang-org-measuring-and-why-is-instructions-u-the-default/9815)
- Valgrind's Cachegrind gives highly reproducible (sometimes perfectly reproducible) instruction counts, and `cg_annotate` can diff two Cachegrind output files. — [Cachegrind manual](https://www.valgrind.org/docs/manual/cg-manual.html)
- rustc-perf's collector can profile two compilers and diff them with Cachegrind (`collector profile_local cachegrind +<SHA1> --rustc2 +<SHA2>`); results differ from the public site locally. — [rustc-dev-guide: profiling with rustc-perf](https://rustc-dev-guide.rust-lang.org/profiling/with-rustc-perf.html)
- Rust's triage process labels PRs that regress perf `perf-regression`; authors must justify the regression or open a follow-up issue; weekly triage reports list each PR's instruction-count change. — [triage 2021-07-06](https://github.com/rust-lang/rustc-perf/blob/master/triage/2021-07-06.md)
- Gungraun (successor name of iai-callgrind, docs 0.19.x in 2025–26; the rename is my inference from the docs, not an explicit statement found) uses Callgrind metrics "precise enough to reliably detect very small optimizations and regressions"; regression limits are opt-in (`--callgrind-limits='ir=5%'`, soft/hard limits); docs advise wall-clock benchmarks for end-to-end claims. — [Gungraun regressions](https://gungraun.github.io/gungraun/latest/html/regressions.html); [best practices](https://gungraun.github.io/gungraun/latest/html/best_practices.html)
- Rust's `compiler-builtins` runs instruction-count benchmarks in CI with `--callgrind-limits=ir=5.0%`; needs Valgrind, so only on some platforms. — [PR #1033](https://github.com/rust-lang/compiler-builtins/pull/1033/files)
- Bencher: thresholds are statistical tests (z-score, or Student's t-test when < 30 historical samples) per (measure, branch, testbed); alerts fire when a new metric crosses a boundary; e.g. `--threshold-test t_test --threshold-max-sample-size 64 --threshold-upper-boundary 0.99`. — [Bencher thresholds](https://bencher.dev/docs/explanation/thresholds); [track benchmarks](https://bencher.dev/docs/how-to/track-benchmarks)
- CodSpeed: default regression threshold 10% (0–50% configurable), per-benchmark overrides since 2025-10-31 because one global threshold yields either false positives on noisy benchmarks or misses on stable ones; commit impact is the geometric mean of benchmarks exceeding their threshold; CodSpeed claims a 7% gate would be needed for 1% false positives on GitHub-hosted runners with wall time (hence its instruction-count/simulation mode). — [changelog 2025-10-31](https://codspeed.io/changelog/2025-10-31-per-benchmark-regression-thresholds); [benchmarks in CI without noise](https://codspeed.io/blog/benchmarks-in-ci-without-noise); [metrics docs](https://codspeed.io/docs/features/understanding-the-metrics)
- twiggy (wasm code-size profiler) has had a `twiggy diff` subcommand since 0.2.0 and regex filtering since 0.3.0; diff output is per function, with no per-crate aggregation (open feature request). — [twiggy book](https://rustwasm.github.io/twiggy/print.html); [twiggy issue 705](https://github-redirect.dependabot.com/rustwasm/twiggy/issues/705); [Rust/wasm code-size guide](https://rustwasm.github.io/book/reference/code-size.html)
- llvm-diff: structural diff of two LLVM modules, focused on function definitions; ignores renamed locals and reordered globals; walks basic blocks from entry, so one control-flow change can hide later differences; no stable output format; often misses linkage/attribute changes; intended as a debugging aid for pass/front-end writers. — [llvm-diff docs](https://llvm.org/docs/CommandGuide/llvm-diff.html)
- LLVM optimisation remarks (`-fsave-optimization-record` → `.opt.yaml`) record passed/missed optimisations (inlining, vectorisation…); `opt-diff.py` produces a YAML of the *changes* between two remark sets, typical use "fixed compiler + new source vs fixed compiler + old source", rendered with `opt-viewer.py`. Ships in LLVM 21. — [LLVM Remarks docs](https://llvm.org/docs/Remarks.html); [opt-diff.py in llvm-toolchain-21](https://sources.debian.org/src/llvm-toolchain-21/1%3A21.1.4-5/llvm/tools/opt-viewer/opt-diff.py)

### Inferences
- Realistic in-compiler performance diffs, from cheapest:
  - **Size diff per function and per target**: lughac knows each emitted symbol (fixed prefixes `lugha_fn_`, `lugha_closure_`, generic instantiations printed by name), so it can sum object/wasm sizes per source function, per module and per *generic instantiation count* — better than twiggy/bloaty because it can attribute monomorphisation growth to the generic that caused it. Run per target (native vs wasm vs armv7 differ).
  - **Optimisation-remark diff**: LLVM 21 emits remarks through the pass manager; lughac can capture them in-process and report source-level deltas like "`parse` is no longer inlined into `main`", "loop in `sum` no longer vectorised", mapped back via spans. Essentially opt-diff.py with Lugha names.
  - **IR/asm diff per function**: normalised (rename-insensitive) diff of the optimised IR or assembly for changed functions only, Compiler-Explorer-style but scoped by the diff; llvm-diff's limits (control-flow sensitivity, no stable output) suggest doing own normalisation rather than shelling out.
  - **Runtime counters diff**: the C runtime already counts objects (`LUGHA_RC_REPORT`); adding counters for allocations, RC inc/dec, task spawns, channel ops, context switches per benchmark gives deterministic, noise-free "allocations +3 per call" diffs, which no external tool can produce as precisely.
  - **Instruction-count benchmarks**: wrap the existing `bench/` or `@test`-style benchmarks under Callgrind (Linux only) or a hardware counter (`perf_event_open`) for low-noise deltas; gate with a t-test (Bencher style) and per-benchmark thresholds (CodSpeed lesson). Wall-time diffs on CI runners need ~7%+ gates to be trustworthy.
- Valgrind-based counts exclude wasm and non-Linux targets; a portable alternative is compiler-inserted counters (basic-block counts) in an instrumented build.

### Gaps
- Go's `benchstat` (Mann-Whitney U, confidence intervals) was not confirmed by a fetched source in this session; widely known but uncited here.
- bloaty's diff mode (`bloaty new -- old`), cargo-bloat, size-limit (JS bundle budgets) not confirmed by sources fetched.
- No source found on tools diffing *allocation counts* between versions specifically (heaptrack/dhat have comparison features, unverified).

## Effect/property diffs a compiler could compute (panics, allocation, blocking, recursion, suspension, captures, complexity, purity, cycle risk)

### Takeaway
I found little prior art for *diffing* inferred effects across versions; the nearest tools prove a single property of one version (Rust's `no-panic`, which fails the link if a panic path survives optimisation) or diff API surfaces (cargo-semver-checks over rustdoc JSON). This is the area where a compiler has a unique advantage, because it already computes most of these facts during checking and codegen; the feature is to persist a per-function "fact sheet" and diff it.

### Cited Findings
- `no-panic` (dtolnay): an attribute that makes the build fail (linker error naming the function) if the optimiser can't remove all panic paths from a function; depends on optimisation level (may pass in release, fail in debug), needs unwinding, may need LTO across crates; users report unremovable panic paths in dependencies forcing manual assembly inspection. — [no-panic source](https://docs.rs/crate/no-panic/latest/source); [Rust internals thread](https://internals.rust-lang.org/t/prohibit-the-use-of-unwrap-and-increase-panics-privacy/20263?page=2)
- `panic-never` (japaric) guarantees a whole application has no panicking branches, by link failure. — [panic-never](https://github.com/japaric/panic-never)
- cargo-semver-checks lints API changes from rustdoc JSON (declarative lints; unstable JSON format; analyses only the target crate's JSON, so cross-crate items are missed; type-level changes to return types/fields only partially covered as of 2024–25 project goals). — [cargo-semver-checks](https://github.com/obi1kenobi/cargo-semver-checks); [2025h1 goal](https://rust-lang.github.io/rust-project-goals/2025h1/cargo-semver-checks.html)
- SymDiff's "differential assertion checking" checks whether a change introduces new assertion failures relative to the old version — a relational, panic-oriented property. — [SymDiff project page](https://www.microsoft.com/en-us/research/project/symdiff-differential-program-verifier/)

### Inferences
- A per-function **fact sheet** the compiler could compute and diff (each tagged "proved" or "may"):
  - **Can panic** (and from where: overflow, index, unwrap-style, explicit panic, C narrowing panic like `lugha_rt_panic_c_int`). Two flavours: before optimisation (from the checker, stable, source-explainable) and after LLVM -O2 (no-panic-style: does a call to the panic routine survive?). Diff: "`parse` can now panic: new index at line 42".
  - **Allocates** (calls `lugha_rt_alloc`/`lugha_rt_rc_alloc` reachable), and how many sites; "now allocates in loop".
  - **Blocks/suspends**: reaches channel receive, join, waits, sleep — the compiler already has an E0515 "reaches tasks/channels/waits/printing/$os/blocking C" analysis for wasm; the same call-graph closure yields "this function now may block / now not wasm-exportable".
  - **Touches the OS/host** (`$os`, printing, files, sockets) and **calls C** (`extern`); "newly calls C" is security-relevant given the `ffi` permission model.
  - **Recursion**: membership in a call-graph cycle (new recursion means stack-depth risk; C-stack overflow doesn't unwind).
  - **Closure captures**: set of captured variables and whether by shared reference; a growing capture set can change lifetime and cycle risk.
  - **Reference-cycle risk**: type-level — does a type become able to reach itself through `Ref`/owned fields or a channel holding its receiver (the language's known never-freed case)? Diffable as "type `Node` can now form a cycle".
  - **Purity / determinism**: no OS, no shared mutation, no time/random → "was pure, now reads the clock".
  - **Cross-task sharing**: values crossing task boundaries (what `LUGHA_RC_CHECK` checks dynamically) → statically "now sends `Buffer` to another task".
  - **Complexity**: only crude proxies are realistic (loop nesting depth, calls inside loops, recursion); asymptotic complexity inference is research-grade and should be out of scope.
- Fact diffs are cheap (pure analysis, no execution), deterministic, explainable with spans, and transitive (a callee change propagates "can now panic" to callers — the diff should show the root cause, not every caller).
- API/ABI diffs (cargo-semver-checks analogue) extend naturally to exports: `extern fun` C signatures, the generated `.h`, wasm export lists and JNI glue — a breaking change in a shared library's C ABI per target.

### Gaps
- Found no published tool that diffs inferred effect sets (panics/allocation/blocking) between two versions; treat as unconfirmed novelty rather than proven absence.
- Did not research effect systems (Koka, OCaml 5, Unison abilities) for diff tooling.

## Reproducible-build diffs (diffoscope)

### Takeaway
diffoscope recursively unpacks two build outputs (archives, ELF, wasm, etc.) into human-readable form and diffs them, to explain *why* two builds of the same source differ. For a compiler, the related feature is "same source, two builds: identical?" — determinism checks across machines/compiler versions, and explaining output differences per section/symbol.

### Cited Findings
- diffoscope (formerly debbindiff, from Debian's reproducible-builds effort): "in-depth comparison of files, archives, and directories", recursively unpacks archives and converts binary formats (including WebAssembly modules) to readable form; HTML/text/Markdown output; exit 0 same / 1 differ / 2 error; comparators rely on external tools (`--list-tools`); release ~295 on PyPI. — [PyPI diffoscope](https://pypi.org/project/diffoscope); [Arch man page](https://man.archlinux.org/man/diffoscope.1.en)

### Inferences
- What reproducible-build diffs typically reveal (timestamps, absolute paths, ordering, locale) maps to compiler features: a `--deterministic` self-check that builds twice (or on two hosts) and reports differing symbols; embedding no paths/times. For lughac, sources of nondeterminism would be hash-map iteration order in codegen, absolute paths in debug info/panic messages, the object cache, and zig/NDK toolchain versions.
- A compiler-aware equivalent of diffoscope can do better on its own outputs: compare per-symbol and per-section, and name the source function.
- Diffing compiler versions (old lughac vs new lughac, same program) is valuable for the compiler's own releases: "this release changes code for 12 functions in your program", reusing the IR/size diffs above.

### Gaps
- Did not check whether lughac's builds are currently bit-reproducible.

## Documentation and doc-example diffs

### Takeaway
No dedicated sources gathered. The nearest relevant tool is cargo-semver-checks (diffing rustdoc JSON, i.e. the documented API surface). A compiler that embeds `/** … */` doc comments and has an LSP already holds the data for an API-plus-docs diff.

### Cited Findings
- cargo-semver-checks reads the public API from rustdoc's JSON output (unstable format) and runs declarative lints over old vs new. — [cargo-semver-checks](https://github.com/obi1kenobi/cargo-semver-checks); [2024h2 goal](https://rust-lang.github.io/rust-project-goals/2024h2/cargo-semver-checks.html)

### Inferences
- Realistic doc diffs: public items added/removed/changed signature (semver verdict: patch/minor/major); doc comment text changed vs code changed without its doc changing ("behaviour changed, docs didn't" — a useful warning when a fact-sheet entry such as "can panic" changes but the doc comment was untouched); doc examples whose output changed when run against old vs new.

### Gaps
- Go's apidiff, Elm's enforced semver (`elm diff`), and doc-test diff tooling were not researched or sourced in this session.

## Overall feasibility ranking (my judgement, not sourced)
1. Cheap and certain (compiler data only): structural/normalised "pure refactor" verdict; API/ABI/export diff with semver verdict; per-function effect fact-sheet diff (panics, allocates, blocks, host/C, recursion, captures, cycle risk); per-function size diff per target; optimisation-remark diff mapped to source.
2. Moderate (needs builds and runs): run existing tests/programs on both versions and diff stdout/exit/panics/leaks; deterministic runtime counter diffs (allocations, RC ops, spawns); instruction-count benchmark diffs with statistical gating; build-reproducibility self-check.
3. Hard/research: type-directed differential fuzzing of changed functions (feasible for pure functions); bounded SMT equivalence with counterexamples (RVT/Alive2 style) limited to pure integer code; full equivalence over heap/concurrency is out of reach.
