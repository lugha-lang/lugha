# Concurrency testing, runtime introspection and memory/profiling tools a runtime-owning language could build

Research date: 2026-12-04. Sources are dated where the source gives a date. Context: Lugha owns a C runtime (RC with a cycle collector for Ref boxes, M:N tasks on worker threads, channels, structured scopes, unwinding panics), and its test runner already gives virtual time, one process per test, and `--shuffle`. Existing switches: LUGHA_RC_REPORT, LUGHA_RC_POISON, LUGHA_RC_CHECK.

## Q1. Deterministic simulation testing and schedule exploration: which strategies find the most bugs per CPU-hour, and how do they record and replay a failing schedule?

### Takeaway
The best evidence says randomized schedulers with priority changes (PCT, d about 3) find the most bugs per run, and even plain random scheduling beats exhaustive search with schedule bounds. Exhaustive tools (loom, CHESS) are for small, critical code. Every successful system replays a failure the same way: one seed (plus the code version) fully decides the run, because all nondeterminism (scheduler, clock, randomness, I/O) goes through code the tool controls. A language that owns its scheduler can build this into the runtime itself. Go did exactly that with `testing/synctest`.

### Cited Findings
**Strategy effectiveness (empirical)**
- SCTBench (Thomson, Donaldson, Betts; PPoPP 2014, extended in ACM TOPC 2016): an empirical study of controlled schedulers on 49–52 buggy concurrent programs taken from public code. In it, PCT with d=3 was the most effective technique. It found every bug the other techniques found, plus three more, and missed only one. — [TOPC 2016 PDF](https://www.doc.ic.ac.uk/~afd/papers/2016/TOPC.pdf); [project page](https://multicore.doc.ic.ac.uk/publications/topc-16.html)
- In the same work (PPoPP 2014), a naive random scheduler was at least as effective as schedule bounding and almost always found bugs faster. Delay bounding beat preemption bounding, and schedule bounding beat unbounded depth-first search. Most bugs need a schedule bound of only 1–2, though one needs 5. — [PPoPP 2014 PDF](https://www.doc.ic.ac.uk/~afd/papers/2014/PPoPP.pdf); [summary](https://multicore.doc.ic.ac.uk/publications/ppopp-14.html)
- A later study (REINS, arXiv 2025) reused SCTBench and reported detection counts for 52 programs: REINS 48, SURW 46, RFF 47, PCT-3 44, PCT-10 43, plain random walk 35. Note: that result calls its set "a curated 42-program version" yet reports counts out of 52, so the counts are inconsistent as summarized. — [arXiv 2610.13421](https://arxiv.org/pdf/2610.13421)
- PCT (Burckhardt, Kothari, Musuvathi, Nagarakatte; ASPLOS 2010): bug *depth* is the fewest ordering constraints needed to expose a bug. With n threads and k steps, one run finds a depth-d bug with probability at least 1/(n·k^(d−1)), and depth-1 bugs tend to appear in the first few runs. — [paper PDF](https://people.cs.rutgers.edu/%7Esn349/papers/asplos2010.pdf); [MSR page](https://www.microsoft.com/en-us/research/?p=158870)
- PCT's guarantee assumes sequential consistency and does not carry over to weak-memory programs (PCTWM, ASPLOS 2023). — [PCTWM PDF](https://www.st.ewi.tudelft.nl/sschakraborty/papers/ASPLOS23-PCTWM.pdf)

**Exhaustive and bounded tools**
- CHESS (Musuvathi et al., OSDI 2008, "Finding and Reproducing Heisenbugs in Concurrent Programs") takes over thread scheduling and explores schedules with fewer preemptions first. It was applied to Dryad and Singularity and found "numerous bugs" in systems that had already been well tested. — [USENIX OSDI 2008](https://www.usenix.org/legacy/event/osdi08/tech/full_papers/musuvathi/musuvathi_html/index.html)
- Iterative context bounding (Musuvathi & Qadeer, the follow-up) reportedly found 7 previously unknown errors in APE and Dryad, at least one with a single context switch. This figure is secondhand, from a patent filing. — [USPTO 7926035](https://image-ppubs.uspto.gov/dirsearch-public/print/downloadPdf/7926035)
- Rust **loom** is exhaustive by default. `LOOM_MAX_PREEMPTIONS=n` checks every execution with at most n preemptions, and its docs say 2–3 catches most bugs. Long runs can save their progress to `LOOM_CHECKPOINT_FILE`. — [loom model.rs](https://docs.rs/crate/loom/0.7.0/source/src/model.rs)
- Cost: Tokio's thread-pool loom tests took about 6 hours in CI, and Tokio cut max preemptions to 1 (tokio issue #5709). — [tokio#5709](https://redirect.github.com/tokio-rs/tokio/issues/5709)
- AWS **shuttle** uses randomized exploration (including PCT) instead of loom's exhaustive search. It is "not sound" but scales to much larger tests. S3's ShardStore team uses loom on small critical code and shuttle on larger harnesses, and runs tens of millions of random test sequences before each deployment. ShardStore's lightweight formal methods found 16 bugs in total (SOSP 2021), with no breakdown per tool. — [shuttle GitHub](https://github.com/awslabs/shuttle); [ShardStore SOSP'21](https://www.cs.utexas.edu/%7Ebornholt/papers/shardstore-sosp21.pdf); [AWS blog](https://aws.amazon.com/blogs/storage/how-automated-reasoning-helps-us-innovate-at-s3-scale)
- A practitioner report says nearly all bugs shuttle catches appear within a few hundred iterations. This is anecdotal. — [grantslatton.com/shuttle](https://grantslatton.com/shuttle)
- **Coyote** (Microsoft, .NET, successor to P#) systematically explores concurrency and nondeterminism and can reproduce what it finds. It is used by Azure Batch, Azure Blockchain and other Azure services. One example: it found two leaders elected at once in a Raft implementation. The earlier FAST 2016 work applied the same approach to three Azure storage systems and found "numerous bugs". No bug totals were found. — [Coyote project](https://www.microsoft.com/en-us/research/project/coyote/); [MSR blog](https://www.microsoft.com/en-us/research/blog/coyote-making-it-easier-for-developers-to-build-reliable-asynchronous-software/); [FAST paper page](https://www.microsoft.com/en-us/research/?p=215421)
- **jcstress** (OpenJDK) stress-tests JVM, class-library and hardware concurrency. Shipilev's 2021 workshop has a section "Real JVM/JDK bugs discovered", e.g. JDK-8003135 (a busy-wait hang). — [Shipilev workshop slides](https://shipilev.net/talks/hydraconf-June2021-jcstress-workshop.pdf); [jmm-dev thread](https://mail.openjdk.org/pipermail/jmm-dev/2015-January/000182.html)

**Whole-system deterministic simulation**
- **FoundationDB** runs the whole cluster in one thread from a random seed, so every run is fully deterministic. `BUGGIFY` fault-injection points are true only in simulation, and when enabled each fires 25% of the time by default. The team reports roughly a trillion CPU-hours of simulation in total. — [FDB testing docs](https://apple.github.io/foundationdb/testing.html); [FDB book](https://pierrez.github.io/fdb-book/meet_fdb/correctess.html)
- **TigerBeetle VOPR**: deterministic given a seed plus the git commit, with clock, network and disk stubbed out, and run by `vopr <seed>`. Its CHANGELOG credits fixes to it, e.g. WAL sector corruption on a crash during write, and a "resonance" liveness bug between repair and load balancing. It has a separate liveness mode (blog, 2023-07-06). Jepsen's analysis of 0.16.11 found only two safety issues. — [VOPR docs](https://docs.tigerbeetle.com/about/vopr); [liveness blog](https://tigerbeetle.com/blog/2023-07-06-simulation-testing-for-liveness/); [Jepsen 0.16.11](https://jepsen.io/analyses/tigerbeetle-0.16.11)
- **Antithesis** (commercial, founded by FoundationDB alumni) runs the whole system on one CPU core inside a deterministic bhyve-based hypervisor ("the Determinator"), and gets parallelism from many VMs. Snapshots let a replay start mid-run ("multiverse debugging"), and fault injection is guided rather than blind. Claimed results: on etcd it found all the known bugs it was tested for plus new ones, including a watch bug present in every stable release (CNCF, 2025-09-25). These are vendor-adjacent claims. — [Antithesis product](https://antithesis.com/product/); [FreeBSD Foundation](https://freebsdfoundation.org/?p=16108); [multiverse debugging](https://www.antithesis.com/blog/multiverse_debugging/); [CNCF etcd](https://www.cncf.io/blog/2025/09/25/autonomous-testing-of-etcds-robustness/)
- **Turmoil** (Tokio) runs many simulated hosts in one thread, with simulated net and fs. **madsim** (used by RisingWave) makes runs deterministic by overriding libc calls (`gettimeofday`, `clock_gettime`, `getrandom`, `sysconf`). The common recipe: a single-threaded executor, seeded RNGs, no physical clocks. — [turmoil](https://github.com/tokio-rs/turmoil); [madsim](https://github.com/madsim-rs/madsim); [RisingWave part 2](https://www.risingwave.com/blog/applying-deterministic-simulation-the-risingwave-story-part-2-of-2); [s2.dev DST blog](https://s2.dev/blog/dst)

**Go's testing/synctest (the closest model for Lugha)**
- Experimental in Go 1.24 (`GOEXPERIMENT=synctest`, `synctest.Run`), generally available in Go 1.25 (`synctest.Test(t, f)`). A "bubble" has its own fake clock starting at 2000-01-01 UTC. Time advances only when every goroutine in the bubble is durably blocked. `synctest.Wait()` blocks until all the others are durably blocked. If the bubble's goroutines deadlock, the test fails. Using a bubble's channels or timers from outside it panics. Network I/O does not count as durable blocking, so tests use `net.Pipe`. — [pkg.go.dev synctest](https://pkg.go.dev/testing/synctest); [Go blog "Testing Time", Aug 2025](https://go.dev/blog/testing-time)

### Inferences
- Lugha already has the hardest part of Go-style synctest: plain tests run on virtual time, one process each. The next step a runtime owner can take is a **seeded scheduler mode for tests** (`LUGHA_WORKERS=1` plus a seeded run queue that picks which ready task runs next at each yield, channel operation or scope join). Strategies in increasing value: random walk, then PCT (random priorities plus d−1 priority-change points), with the seed printed on failure and a `--seed` flag to replay. Evidence (SCTBench) says PCT/random beats bounded exhaustive search per CPU-hour, and it costs far less to build than a loom-style DPOR explorer.
- Because Lugha's tasks only switch at runtime calls (cooperative switch points), the "steps" k in PCT's bound are only the switch points, not memory accesses. Bugs in Lugha programs are mostly ordering bugs over channels, scopes and timeouts, which is the ground PCT covers. Data races inside a worker would need TSan-style detection instead (Q2). This scope limit is an inference.
- Replay needs every source of nondeterminism to go through the runtime: the scheduler choice, the clock (already virtual), random numbers (std random seeded from the test seed), and I/O (simulated or refused inside the bubble). This is the FDB/VOPR/madsim lesson.
- A BUGGIFY-style hook (std functions such as file and socket calls failing with low probability under the seeded mode) would extend this to error-path testing for nearly nothing.
- Exhaustive DPOR à la loom is likely not worth building first, given loom's cost (6-hour Tokio CI runs) and the SCTBench results.

### Gaps
- No source gives bug yield per CPU-hour normalized across FDB, VOPR or Antithesis. Only qualitative and case evidence exists.
- No source broke down ShardStore's 16 bugs by loom vs shuttle.
- No Coyote bug totals and no OSDI Coyote paper were found. Coyote's mature artifacts (e.g. Nekara, a 2021 paper) were not checked this session.
- The exact Dryad bug list from the CHESS OSDI 2008 paper was not retrieved.
- Go 1.26 and 1.27 synctest additions were seen in search listings but not read.

## Q2. Deadlock and race detection, and runtime introspection (task dumps, observers)

### Takeaway
Race detectors in the TSan style find many real bugs (Uber: over 2,000 races in about six months), but cost 2–20x time and 5–10x memory, so they run daily or nightly, not on every PR. The newest and most relevant idea is Go 1.26's goroutine leak profile: it reuses the GC's marking to report goroutines blocked on primitives no runnable goroutine can reach. A cycle collector could do the same for tasks blocked on channels. Async task dumps (Tokio) are useful but costly to take.

### Cited Findings
- The Go race detector is built on the ThreadSanitizer runtime (already used on Google's internal code and Chromium). It typically costs 5–10x memory and 2–20x execution time, and it finds only races on paths that actually run. — [Go race detector doc](https://go.dev/doc/articles/race_detector); [Go blog](https://go.dev/blog/race-detector)
- Uber (PLDI 2022, "A Study of Real-World Data Races in Golang"): the detector, rolled out from April 2021, found over 2,000 races in about six months. 1,011 were fixed in 790 patches by 210 engineers. The largest causes were missing or partial locking (470), concurrent slice access (391), thread-safe APIs used against their contract (369), parallel table-driven tests (139), and capture-by-reference in goroutines (121; 48 were loop variables). Deployment: **not in CI**. PR blocking was rejected as nondeterministic, slow, and noisy about existing races. Instead, all unit tests ran daily with race detection, and each unique race was filed to an owner. — [arXiv 2204.00764](https://ar5iv.labs.arxiv.org/html/2204.00764)
- Go 1.26 `goroutineleak` profile: experimental (`GOEXPERIMENT=goroutineleakprofile`), though the release notes call the implementation production-ready. Rule: a goroutine blocked on a concurrency primitive that no runnable goroutine can reach can never wake, so it has leaked. It uses the GC's marking phase, runs on demand, costs nothing when unused, and is served at `/debug/pprof/goroutineleak`. Go blog post dated 2026-09-02. — [Go 1.26 release notes](https://go.dev/doc/go1.26); [design 74609](https://go.googlesource.com/proposal/+show/0be13090fdb0cbae0d71641bb676d924bc1c94de/design/74609-goroutine-leak-detection-gc.md); [Go blog: Goroutine Leak Profiles](https://go.dev/blog/goroutine-leak-profiles)
- Go 1.25 `runtime/trace.FlightRecorder` keeps the last few seconds of the execution trace in a ring buffer in memory (10 MiB by default) and writes a snapshot on a trigger, e.g. a slow request, for `go tool trace`. Only one can be active per process. (Go blog, Sept 2025.) — [Go blog: Flight Recorder](https://go.dev/blog/flight-recorder); [source](https://go.dev/src/runtime/trace/flightrecorder.go)
- Tokio task dumps (`Handle::dump`, behind `tokio_unstable` and the `taskdump` feature) pause and synchronize all workers, then re-poll every task in a tracing mode. The docs say to request them rarely. `async-backtrace` costs about 48 bytes per future plus small per-poll work. — [tokio dump.rs](https://docs.rs/tokio/1.52.2/src/tokio/runtime/dump.rs.html); [async-backtrace](https://docs.rs/async-backtrace); [jswrenn design notes](https://hackmd.io/@jswrenn/SkldX98Ci)
- synctest also turns a deadlock inside a bubble into a test failure, not a hang. — [pkg.go.dev synctest](https://pkg.go.dev/testing/synctest)

### Inferences
- **Task leak / stuck-task report for Lugha**: the cycle collector and scheduler already know every task and every channel. At exit, on a deadlock, or on a signal, Lugha can print each live task's state (blocked on which channel or scope, spawned where, and its stack). If a channel's other end is unreachable, the task can be named "leaked" (the Go 1.26 idea). This is cheap because the runtime owns the data. It directly improves the "deadlock ends the program with every task still waiting" known issue by explaining *which* tasks wait on *what*.
- LUGHA_RC_CHECK already covers part of data-race detection for Lugha's model (an unshared object reaching a second task). A full TSan build mode (`-fsanitize=thread` on the runtime plus LLVM's TSan pass on generated code) is probably cheap to wire through LLVM, but must teach TSan the runtime's own synchronization (channels, the cross-thread compare-and-swap free list) through annotations. Uber's lesson applies: run it nightly, not per PR.
- A flight recorder (a ring buffer of scheduler events: spawn, block, wake, channel send/recv, panic) dumped on panic or deadlock would complement the seeded scheduler and cost little when off.
- Tokio console and Erlang observer/recon are the "live" end. They need a wire protocol and a UI, which is more effort for less value than dumps at exit or deadlock.

### Gaps
- No overhead numbers were found for tokio-console instrumentation.
- Erlang observer/recon were not researched this session (no sources gathered).
- No sources were gathered on TSan's support for custom fiber/task schedulers (TSan has a fiber API, `__tsan_create_fiber`/`__tsan_switch_to_fiber`, but this was not verified this session).

## Q3. Reference counting and memory tools (leaks, cycles, allocation profiles per call site)

### Takeaway
RC languages offer two kinds of tool: (a) snapshot graph tools that show cycles and who holds what (Xcode Memory Graph, CPython gc and objgraph), and (b) allocation-site profilers that record a stack per allocation (tracemalloc, DHAT, dhat-rs, heaptrack). A runtime that owns `lugha_rt_rc_alloc` and the cycle collector can do both cheaply: record a call site (or a small stack) per object when an env switch is on, and have the cycle collector report each cycle it frees (or would free), with allocation sites.

### Cited Findings
- Xcode's Memory Graph Debugger takes a snapshot of every allocation and the references between them, and is "very effective" at finding strong reference cycles. The Leaks instrument lists leaked blocks with the stack trace of where each was allocated. Neither finds "abandoned" memory (reachable but unused), and closure cycles can render poorly. — [WWDC24 session 10173](https://developer.apple.com/videos/play/wwdc2024/10173?time=65); [Apple forums](https://developer.apple.com/forums/thread/770061); [Kodeco tutorial](https://www.kodeco.com/16126261-instruments-tutorial-with-swift-ge?page=4); [Swift server guide on leaks](https://swift.org/documentation/server/guides/memory-leaks-and-usage.html)
- CPython `tracemalloc` traces each allocation's traceback (1 frame by default, more via `PYTHONTRACEMALLOC=N` / `-X tracemalloc=N`) and compares snapshots to find leaks. A CPython tracker thread measured the hook at about 1.7 ns on a tiny allocation microbenchmark, and cut the overhead to about 1% when off. — [tracemalloc docs](https://docs.python.org/3.13/library/tracemalloc.html); [bpo msg328361](https://bugs.python.org/msg328361)
- A python-dev report: a profiler based on `gc.get_objects()` missed a large leak (of int objects not tracked by gc) that only `sys.getobjects()` in a debug build revealed. In other words, graph tools see only the objects the collector tracks. — [python-dev thread](https://mail.python.org/archives/list/python-dev@python.org/thread/4VERMFZSW7LL2NWYNCREOWICR7KUDD5D/)
- Nim ORC: the same RC as ARC plus a trial-deletion cycle collector. The recommended debugging setup is `-d:useMalloc` with Valgrind or ASan. A practical trick: a leak under `--mm:arc` that vanishes under `--mm:orc` is a cycle (seen in a nim-chronos issue). The cycle collector is not thread-safe. — [Nim mm docs](https://nim-lang.org/docs/mm.html); [Introducing ORC](https://nim-lang.org/blog/2020/12/08/introducing-orc.html); [nim-chronos#496](https://www.github.com/status-im/nim-chronos/issues/496)
- dhat-rs: a global-allocator wrapper that writes `dhat-heap.json` for DHAT's viewer, with an ad hoc profiling mode. It is slower than the normal allocator, so it is on only while profiling, and it is marked experimental. — [dhat-rs](https://github.com/nnethercote/dhat-rs); [docs.rs dhat](https://docs.rs/dhat/)

### Inferences
- **Cycle report mapped to source**: when LUGHA_RC_REPORT is on, record each Ref box's allocation site (codegen can pass a source-location id to `lugha_rt_rc_alloc` behind a switch, or the runtime can capture a return address). Then, at exit or when the cycle collector frees a cycle, print each cycle as "Ref allocated at a.la:12 → field next → Ref at a.la:30 → back". This matches the Nim arc-vs-orc diagnosis in one step, and goes beyond Xcode's graph because Lugha knows field names from types. Cost: one word per object while the switch is on (it could go in a side table to keep the 16-byte header).
- **Allocation profile per call site**: sampled (e.g. every N bytes, the pprof approach) or full (the DHAT approach) counting in `lugha_rt_alloc`, written as pprof protobuf or DHAT JSON so existing viewers (pprof, DHAT viewer, Perfetto) work with no UI work. Lugha's existing `-d:useMalloc`-equivalent question: does Lugha build under ASan/Valgrind with its size-class free lists turned off? A switch that routes every allocation to malloc would make Valgrind, heaptrack and ASan precise, as Nim does.
- LUGHA_RC_POISON already covers use-after-free. The cheap extension is to print the free site and the allocation site in the panic (ASan-style).

### Gaps
- No sources were gathered on Perfetto memory (heapprofd), heaptrack, or Valgrind Massif specifics this session.
- `gc.DEBUG_SAVEALL`/objgraph docs were not retrieved. Their behavior (DEBUG_SAVEALL keeps unreachable objects in `gc.garbage`, and objgraph draws back-reference chains) is known but not verified here.
- `nimDumpCycles` (a flag named in the question) could not be confirmed to exist.

## Q4. Profilers built into toolchains and benchmark harnesses

### Takeaway
The pattern that works is a profile flag on the test or bench runner that writes a standard format (pprof, Chrome or Perfetto trace, DHAT JSON) read by existing viewers, plus instruction-count benchmarks for noise-free CI. Sources verified this session are thin here. Several well-known facts below are marked as unverified.

### Cited Findings
- iai-callgrind, now renamed **Gungraun**, runs benchmarks under Valgrind's Callgrind and Cachegrind (and DHAT), counting instructions instead of wall time, so results stay stable on virtualized CI and comparable across machines. — [iai-callgrind docs](https://docs.rs/crate/iai-callgrind); [gungraun](https://docs.rs/crate/gungraun/0.19.3)
- Go's flight recorder and `go tool trace` show a runtime-owned trace format with a built-in viewer. — [Go blog: Flight Recorder](https://go.dev/blog/flight-recorder)
- Go 1.26 exposes the leak profile through the same pprof machinery (`runtime/pprof`, `net/http/pprof`), so one profile format serves CPU, heap, goroutine and leak profiles. — [Go 1.26 release notes](https://go.dev/doc/go1.26)

### Inferences
- For Lugha: `lughac test --cpuprofile/--memprofile` and `lughac run --profile` writing pprof protobuf (or Perfetto/Chrome JSON for task timelines) reuses mature viewers. CPU sampling could start with SIGPROF plus frame-pointer unwinding in the runtime (the OS layer exists per system). Because Lugha emits frames itself, symbol names (`lugha_fn_…`) map back to source.
- Instruction-count benchmarks (a Callgrind or `perf_event` instruction counter) fit the project's existing `bench/run.py`, which is "never in CI" today. Instruction counts would make a CI regression gate feasible.

### Gaps
- Not verified this session (no sources fetched): `go test -cpuprofile/-memprofile/-blockprofile/-mutexprofile` flags and pprof heap sampling rate (512 KiB default); cargo-flamegraph; Zig's Tracy integration; `deno bench`; Perfetto heapprofd. These are well known but must be cited before use in the report.
- No source quantifies the "bugs found" value of profilers. Their value is performance work, not correctness.

---

### Candidate ranking inputs (effort vs evidence), synthesized from the above
Lugha-specific effort estimates are inferences, not sourced.
1. **Seeded scheduler for tests (random then PCT) plus seed replay**. Evidence: SCTBench, PCT, shuttle, FDB, VOPR. Effort: moderate (a hook in the run queue, an RNG, a `--seed` flag; virtual time already exists).
2. **Task dump and leak/deadlock explanation** (who waits on what, spawned where; Go 1.26-style unreachable-channel leaks via the cycle collector). Evidence: Go 1.26 goroutineleak, synctest deadlock failures. Effort: low to moderate.
3. **Cycle and leak report with allocation sites and field paths** (extends LUGHA_RC_REPORT). Evidence: Xcode Memory Graph, tracemalloc, Nim arc/orc diagnosis. Effort: low to moderate.
4. **Allocation profile per site in pprof/DHAT format**. Evidence: tracemalloc, dhat-rs. Effort: moderate.
5. **Fault injection (BUGGIFY) in std under seeded mode**. Evidence: FDB. Effort: low once item 1 exists.
6. **Flight recorder of scheduler events**. Evidence: Go 1.25. Effort: moderate.
7. **TSan build mode**. Evidence: Uber's 2,000 races, but those were in shared-memory Go. Lugha's ownership check (RC_CHECK) already covers much. Effort: moderate to high (annotating the runtime's synchronization). Run nightly.
8. **Exhaustive DPOR (loom-like)**. Evidence: loom is costly (6-hour Tokio CI), and SCTBench shows bounded search losing to PCT. Low priority.
