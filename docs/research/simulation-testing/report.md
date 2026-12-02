# Build std.sim on Lugha's capability seams

Lugha should build deterministic simulation testing the way FoundationDB and TigerBeetle did, not the way Antithesis did. It should make the runtime deterministic, not the machine. Antithesis built a deterministic hypervisor because ordinary software reads clocks, kernel randomness and real sockets from anywhere. Lugha already routes every effect through capability values passed to `main` and to tests, and `lughac test` already runs on virtual time, on one worker, with a seeded task chooser. That removes most of the reason the hypervisor exists. What Lugha still lacks is the substance of a simulator: an in-memory `Net` with partitions and clogs, a disk with explicit `sync` and crash semantics, a `Clock` on virtual time with per-machine skew, a "machine" you can crash and restart, an assertion catalogue (`always`/`sometimes`/`reachable`/`unreachable`), and one recorded stream of choices that supports replay, shrinking and later guided branching. The prior art agrees on the cheap, high-value parts: BUGGIFY-style fault sites, swarm randomization per seed, PCT scheduling, a run-twice determinism check and a separate liveness phase. Guided exploration in the Antithesis style is the expensive part and should come last. The honest limit is coverage. An in-language simulator only sees Lugha code and the Lugha runtime. Extern C, OpenSSL (`std.tls`/`std.crypto`), child processes and real kernel behaviour stay outside it. It also only finds bugs its fault model encodes, a warning FoundationDB states in its own paper.

## Antithesis made the whole computer deterministic, at a price Lugha need not pay

### The Determinator turns every outside input into a branch point

Antithesis's hypervisor, "the Determinator", is a heavily cut-down fork of FreeBSD's bhyve. The team first removed most normal hypervisor features, then added deterministic behaviour back one piece at a time. It runs on Intel server CPUs with VMX ([Antithesis, deterministic hypervisor](https://antithesis.com/blog/deterministic_hypervisor/)). Guest reads of the TSC or HPET return **virtual time computed from the retired-instruction count**. That count is not perfect: the post says roughly one in a trillion instructions is miscounted, and overflow interrupts land "dozens of instructions" late. Every input the platform feeds the guest goes through VMCALL and is a **branch point**, so execution forms a tree of inputs. Network and storage are simulated, because connecting a deterministic machine to real I/O "renders the whole thing nondeterministic" ([same post](https://antithesis.com/blog/deterministic_hypervisor/)). **Each VM is pinned to one physical core**, and a 48- or 96-core host runs that many VMs side by side. So the guest sees a single linear history, and its concurrency comes only from the guest kernel's scheduler, which Antithesis controls. Finding nondeterminism in the hypervisor itself took a logging system that captured about 50 GiB per 20-minute run.

Inside, the guest sees a Skylake-era x86-64 machine with Linux 6.x and **10 GB of memory shared by all containers**. Files sit on tmpfs, where `O_DIRECT` fails. There is no outside network; containers find each other through an injected `/etc/hosts`. `/dev/urandom` gives platform-controlled entropy, and RDRAND and RDTSC are trapped and emulated, which makes them slow ([Antithesis environment docs](https://antithesis.com/docs/environment/the_antithesis_environment/)). Idle time is fast-forwarded, so busy-waiting "prevents us from ever fast-forwarding the simulation" ([optimizing docs](https://www.antithesis.com/docs/best_practices/optimizing)). Before building the hypervisor, the team tried a userspace approach like Facebook's Hermit and found it did not work well. The only source for that is a mirror of Will Wilson's Hacker News comments, so treat it as medium confidence ([mirror](https://amd02.sysadm.cloudns.ch/threads?id=wwilson)).

The single-core design matters for Lugha (this is an inference). Antithesis never explores true hardware parallelism or weak memory ordering. It explores interleavings chosen by a scheduler. A Lugha simulator that runs every task on one OS thread, with each "who runs next" decision drawn from a controlled chooser, explores the same kind of nondeterminism Antithesis explores.

### Faults are coarse, set by level, and live outside the program

Antithesis injects network latency, dropped packets, partitions and "clogs" (`Slowed`, `Jammed`, `Stopped`, possibly one-directional). It also pauses, throttles and kills nodes, skips clocks forward and back, pauses threads and strobes CPU speed ([fault injection docs](https://antithesis.com/docs/environment/fault_injection/)). Customers do not pick individual faults. They pick a level. `resilient` allows intermittent drops but no link that drops packets persistently. `high_availability` adds partitions, `Stopped` clogs and node termination. Customers can exclude containers by regex and stop faults mid-run with the `ANTITHESIS_STOP_FAULTS` binary. Thread pausing works only in instrumented code. The model never reaches inside the program; there is no hook like FoundationDB's BUGGIFY for "make this code path fail". An in-language tester can offer both levels of fault cheaply.

### Exploration is a tree search steered by assertions, and the algorithm is secret

Every injected event "potentially starts a new timeline", and an "intelligent guidance component", described only as using reinforcement learning, "drives the platform to seek out new and interesting states" ([How Antithesis works](https://antithesis.com/docs/introduction/how_antithesis_works/)). The company's GitHub overview says that when the platform sees rare behaviour it copies the state and explores many futures from it. Paths that add coverage or print rare log lines get more effort, and this branching happens thousands of times per run ([antithesishq](https://github.com/antithesishq)). Jane Street, a customer, describes the explorer as recognizing "an interesting or rare state", spending more time near it, and able to "effectively rewind time and try a new approach" ([Jane Street](https://blog.janestreet.com/getting-from-tested-to-battle-tested/)). The `SetupComplete` call is the snapshot point: after it, the platform snapshots and starts faults ([Go lifecycle docs](https://pkg.go.dev/github.com/antithesishq/antithesis-sdk-go/lifecycle)).

The most concrete public detail comes from video-game demos. Given only Mario's X and Y memory addresses and the level number, Antithesis **beat Super Mario Bros. in about 45 minutes** on a 2018-era workstation CPU ([sdtalk post](https://antithesis.com/blog/sdtalk/)). The Metroid post describes `SOMETIMES_EACH`: it takes a tuple of values and "equalizes exploration for each unique value of the tuple that's been seen". Each bucket keeps its best representative state. A connectivity graph of states, with the best known transition costs, propagates improvements such as a newly found wall clip. The post also says the guidance policy must never become the bottleneck; the hypervisors must stay saturated ([Metroid post](https://antithesis.com/blog/2025/metroid/)). The selection policy, the reinforcement-learning formulation and the snapshot frequency are not published. Calling it Go-Explore-like quality-diversity search is an analogy, not a description.

### Assertions double as properties and search targets

The SDK's assertions are keyed by their message string and come in two families. Safety assertions are `Always`, `AlwaysOrUnreachable` and `Unreachable`. Coverage assertions are `Sometimes` (true at least once) and `Reachable` (hit at least once); they **count as failing until satisfied** ([assertions docs](https://antithesis.com/docs/properties_assertions/assertions/); [Go SDK](https://pkg.go.dev/github.com/antithesishq/antithesis-sdk-go/assert)). Numeric forms such as `AlwaysGreaterThan` and boolean groups (`AlwaysSome`, `SometimesAll`) give the explorer a gradient rather than a single bit. The sources disagree on one detail: the docs page lets `always` pass with zero hits, while the Go SDK requires at least one hit. A build-time instrumentor catalogues `Always`, `Sometimes` and `Reachable` call sites so that never-hit ones still show up. Randomness carries the most transferable rule. `GetRandom` values are to be "used immediately", never stored or used to seed a PRNG. `RandomChoice` tells the platform a structured choice is being made, so the platform can steer each decision individually ([Go random](https://pkg.go.dev/github.com/antithesishq/antithesis-sdk-go/random)). Seed a PRNG once, and the explorer can only resample whole runs.

Workloads are executables whose filename prefixes form a small concurrency grammar ([Test Composer reference](https://antithesis.com/docs/test_templates/test_composer_reference/)):

| Prefix | When it runs |
| --- | --- |
| `first_` | Once, at setup, with no faults |
| `parallel_driver_` | Several copies at once, with faults |
| `serial_driver_` | On its own, with faults |
| `singleton_driver_` | Exactly once per timeline |
| `anytime_` | Invariant checks, at any point |
| `eventually_` | Kills the drivers, stops faults, then checks liveness with retries |
| `finally_` | Only on timelines where every command completed |

**Multiverse debugging** rests on the same snapshots. A user can rewind to "5 seconds from the end", open a shell in the past, attach a debugger, decide after the fact that packets "were captured all along", turn faults off in the past to test a hypothesis, and measure how often a bug recurs from different rewind points ([Multiverse debugging](https://www.antithesis.com/blog/multiverse_debugging/)). Jane Street rewound one second before a crash and ran tcpdump ([Jane Street](https://blog.janestreet.com/getting-from-tested-to-battle-tested/)).

### The limits are commercial and architectural

Antithesis is hosted and proprietary. It is priced by reserved CPU cores per year with a minimum, and Polar Signals built its own simulator after finding the price didn't work for them ([Pragmatic Engineer](https://newsletter.pragmaticengineer.com/p/antithesis)). It runs x86-64 Linux containers only: no ARM, no macOS, no Windows, no nested virtualization, 10 GB of RAM. Failures reproduce inside the platform, and I found no local runner. Its value depends on the quality of the workload and the assertions. Phil Eaton's caveats, quoted there, say you must understand the system to instrument it, and heavy mocking of third parties limits the value. The lineage matters too. Antithesis was founded in 2018 by FoundationDB alumni. Wilson calls FoundationDB's deterministic simulator "the best decision we made in the whole history of the company". He also says the approach worked partly because FoundationDB was a new codebase with no outside dependencies, and an approach that "requires everybody to rewrite everything from scratch isn't going to get very far" ([Is something bugging you?](https://antithesis.com/blog/is_something_bugging_you/)). Lugha is in FoundationDB's position by construction: its programs are written against capabilities from the first line.

## Every in-process simulator converges on the same four models

The prior art falls into three families. The first simulates in-process, at library level: FoundationDB, TigerBeetle's VOPR, Dropbox Trinity, sled's guide, Resonate, turmoil, madsim and S2. The second interposes on whole processes: Shadow through LD_PRELOAD and seccomp, and Polar Signals by compiling Go to WASM. The third is Antithesis's hypervisor, which WarpStream uses. Jepsen and Elle are the contrast: real clusters, real faults, checking done on histories after the run, and nothing reproducible by seed. Lugha's capability interfaces put it squarely in the first family.

| System | Network | Disk | Clock | Scheduling / nodes |
| --- | --- | --- | --- | --- |
| FoundationDB | Simulated messages, swizzle-clogging, partitions | Corrupts unsynced writes on reboot; speed, full drive | Discrete-event, about 10:1 speedup | One thread; many servers per process; BUGGIFY |
| TigerBeetle VOPR | Per-path priority queue; drop, replay, clog, partitions | Sector faults, misdirected writes, torn pending writes | Ticks; per-replica offsets | Whole cluster in one process; crash drops pending I/O |
| Dropbox Trinity | Mock RPC: reorder, delay, fail | In-memory filesystem; cannot test fsync | Mock timers | Custom executor; deterministic hasher |
| turmoil / S2 | Simulated TCP and UDP sockets; hold, partition | turmoil-fs with torn writes | Paused tokio clock; S2 overrides `clock_gettime` | Hosts in one thread; crash, bounce |
| madsim | Simulated net plus patched gRPC, etcd, Kafka, S3 clients | `fs`; kill loses unflushed data | Overrides libc clock | Nodes with `init`, kill, restart, pause |
| Polar Signals | Not simulated | Not simulated | Go faketime | Go compiled to WASM; seeded runtime RNG |
| Shadow | Simulated kernel TCP/UDP with bandwidth | Real | Answered in the shim | One thread per host |

### The network is a priority queue keyed by delivery time

Every in-process simulator routes messages through an in-memory queue ordered by a randomly drawn delivery time. Reordering is never a separate option; it falls out of the queue. TigerBeetle's `PacketSimulator` is the most fully specified ([packet_simulator.zig](https://raw.githubusercontent.com/tigerbeetle/tigerbeetle/main/src/testing/packet_simulator.zig)). One-way delay is **exponential around a mean with a floor**. Packets wait in a per-path priority queue. A packet is lost on delivery with `packet_loss_probability`. With `packet_replay_probability` a clone is also delivered, which gives duplication. Partitions come in three modes (`uniform_size`, `uniform_partition`, `isolate_single`), can be symmetric or asymmetric, and start and heal by per-tick probabilities with minimum durations. Clients are never partitioned. A full path drops a random queued packet. A clogged path holds every packet until the clog ends. FoundationDB adds **swizzle-clogging**: clog a random subset of nodes one at a time over a few seconds, then unclog them in random order ([FDB testing](https://apple.github.io/foundationdb/testing.html)). sled's guide gives the same model in its simplest form: "any message can be arbitrarily delayed (maybe forever, dropped) or reordered" ([sled](https://sled.rs/simulation.html)).

Most of these simulators work at the message or RPC level. Only turmoil and Shadow model sockets; turmoil's `turmoil-net` is a drop-in replacement for `tokio::net` ([turmoil](https://github.com/tokio-rs/turmoil)), and S2 uses it behind a compile-time feature ([S2](https://s2.dev/blog/dst)). This matters for Lugha, whose `Net` exposes `Listener`, `Conn` and `Udp` (an inference): a simulated `Conn` should keep TCP's in-order, reliable delivery, and faults should surface as refused connects, resets, stalls and short reads, not as silently lost bytes. `Udp` gets the full drop, duplicate and reorder treatment.

### Disk simulation only means something once durability is explicit

TigerBeetle has the richest in-process disk model ([storage.zig](https://raw.githubusercontent.com/tigerbeetle/tigerbeetle/main/src/testing/storage.zig)). Its main features:

- **Latency.** Read and write latency are exponential around a mean.
- **Corruption inside faulty areas.** A corrupted read flips one bit at a position derived from the original data, so a retry sees the same corruption.
- **Misdirected writes.** A whole write can land elsewhere in its zone.
- **Uninitialized reads.** Never-written sectors read as random bytes.
- **Crash behaviour.** `reset()` cancels pending reads and drops pending writes. With `crash_fault_probability`, one random sector of each pending write's target is marked faulty. **That is how it models torn writes; nothing is ever half applied.**

A cluster-wide "fault atlas" keeps every chunk valid on a majority of replicas, and single-replica clusters get no WAL faults at all. The simulator injects only faults the system "should be able to recover from"; otherwise every run fails and the signal disappears. FoundationDB simulates "the corruption of unsynchronized writes when machines reboot", plus drive speed and a full drive ([FDB paper §4](https://www.foundationdb.org/files/fdb-paper.pdf)). Dropbox's Trinity is the cautionary case. Its in-memory filesystem "can inject errors, reorder requests, and simulate crashes", but "Trinity can't reboot the machine, so it can't test fsync durability" ([Dropbox](https://dropbox.tech/infrastructure/-testing-our-new-sync-engine)). Polar Signals never simulated the filesystem at all ([Polar Signals](https://www.polarsignals.com/blog/posts/2024/05/28/mostly-dst-in-go)).

Two pieces of background, not re-fetched this session, set the bar for crash semantics. The ALICE study found file systems differ on which operations persist atomically and in order, including whether a new directory entry survives a crash without a directory fsync. It found crash-consistency bugs in 11 widely used applications ([OSDI 2014](https://www.usenix.org/conference/osdi14/technical-sessions/presentation/pillai)). PostgreSQL's "fsyncgate" showed that on Linux a failed fsync can clear the error, so a retry "succeeds" after data was lost; PostgreSQL now panics instead of retrying ([PostgreSQL wiki](https://wiki.postgresql.org/wiki/Fsync_Errors)). FoundationDB's paper warns that "several bugs have resulted from the true operating system contract being weaker than it was believed to be" ([FDB paper](https://www.foundationdb.org/files/fdb-paper.pdf)). The simulator's disk contract should therefore be the *weakest* realistic one, not the friendliest.

### Clocks are virtual, and skew is per machine

Every system advances virtual time by events and jumps to the next timer when nothing can run. "Discrete-event simulation can run arbitrarily faster than real-time if CPU utilization within the simulation is low" ([FDB paper](https://www.foundationdb.org/files/fdb-paper.pdf)). TigerBeetle counts ticks and does not rely on synchronized clocks. It builds a fault-tolerant cluster time from all replicas' clocks ([TigerBeetle safety](https://docs.tigerbeetle.com/concepts/safety/)). Its simulator reportedly gives each replica a wall-clock offset that drifts, oscillates or jumps while monotonic time stays tied to ticks; that detail is from memory, because the source file had moved. Coarse schemes that advance time only when every goroutine is blocked are "very coarse-grained" and can loop forever on valid programs (Polar Signals). S2 found HTTP timestamps leaking wall time into packet bytes ([S2](https://s2.dev/blog/dst)).

### Nodes are groups of tasks with their own resources, killed by dropping volatile state

Every system runs on one thread with a seeded choice of the next runnable task. FoundationDB: "All database code is deterministic; accordingly multithreaded concurrency is avoided" ([FDB paper](https://www.foundationdb.org/files/fdb-paper.pdf)). Dropbox runs Nucleus on one control thread and replaced Rust's randomized `HashMap` hasher ([Dropbox](https://dropbox.tech/infrastructure/-testing-our-new-sync-engine)). Polar Signals found that `GOMAXPROCS=1` is not enough, because threads blocked in system calls are unlimited, and forced one thread by compiling to WASM. madsim's API is the clearest node model ([madsim runtime](https://raw.githubusercontent.com/madsim-rs/madsim/main/madsim/src/sim/runtime/mod.rs)). `create_node()` takes a name, an IP and an `init` task, and that task "will be respawned when calling `restart`". `kill` means "all data that has not been flushed to the disk will be lost". `pause` and `resume` exist too. When no task can run, `block_on` panics instead of blocking, so a deadlock becomes a test failure. Resonate's default run is 3 simulated workers plus 1 server over 10,000 steps, with workers dropping out and coming back ([Resonate](https://docs.resonatehq.io/evaluate/how-resonate-is-tested)).

The reported results show why the investment pays.

- **TigerBeetle** runs the VOPR "at 1000x speed", "24/7 on 1024 cores" ([TigerBeetle safety](https://docs.tigerbeetle.com/concepts/safety/)).
- **Dropbox** runs "tens of millions of randomized test runs" every night.
- **FoundationDB** estimates about one trillion CPU-hours of simulation in total ([FDB testing](https://apple.github.io/foundationdb/testing.html)).
- **WarpStream** covered about 280 application hours in 6 wall-clock hours on Antithesis. It found a metrics-library data race within 233 seconds and a rare data-loss bug in S3 flush retries ([WarpStream](https://www.warpstream.com/blog/deterministic-simulation-testing-for-our-entire-saas)).
- **Polar Signals**, with only "mostly" deterministic Go, found 3 data-loss bugs and 2 data-duplication bugs in FrostDB.
- **S2** reports 17 notable bugs ([S2](https://s2.dev/blog/dst)).

## Cheap heuristics beat a new random seed; guidance is the expensive last step

Choosing uniformly at every step with a fresh seed per run is the baseline. The literature offers a clear ladder of improvements, ordered here by cost.

| Technique | Guarantee | Build cost | Evidence |
| --- | --- | --- | --- |
| Swarm (random feature and fault subsets per seed) | Heuristic | Very low | +42% distinct compiler crashes |
| BUGGIFY sites | Heuristic | Low | Qualitative (FoundationDB) |
| PCT scheduler | ≥ 1/(n·k^(d−1)) per run | Low | ASPLOS 2010; shipped in shuttle and Coyote |
| POS | Improved bound | Low to moderate | SpiderMonkey bugs |
| Choice log and replay | Enables the rest | Moderate | Hypothesis, shuttle, loom |
| Choice-sequence shrinking | n/a | Moderate | ECOOP 2020 |
| Liveness phase and `sometimes` | Bounded | Low to moderate | Two TigerBeetle livelocks |
| Coverage/feedback guidance | Heuristic | High | Mallory +54% states vs Jepsen |

### BUGGIFY and swarm testing are the same idea at two levels

`BUGGIFY` is a macro left in production code that is true only in simulation. The first time a site is evaluated, it is switched on or off for the whole run; a site that is on fires **25% of the time**, and `BUGGIFY_WITH_PROB(p)` overrides that. Sites force rare error paths, lengthen delays, make code do the minimum (query a minimal quorum), and randomize tuning knobs; FoundationDB had 748 knobs at the time of writing ([transactional.blog](https://transactional.blog/simulation/buggify)). The author calls BUGGIFY "the main tool that differentiates FDB's simulation testing from other black box solutions", but gives no numbers. FoundationDB's client-side knobs confirm the 25%/25% defaults ([FDB client testing](https://apple.github.io/foundationdb/client-testing.html)). Swarm testing applies the same move to the generator. Each run randomly *leaves out* some features, because some features suppress behaviours (pops keep a stack from overflowing) and features compete for depth within one test. In the paper's stack example, a 32-element overflow bug goes from about 1 in 370,000 tests to about 1 in 16. With Csmith, swarm testing found **104 distinct compiler crashes in a week against 73** for the tuned default ([Groce et al., ISSTA 2012](https://users.cs.utah.edu/~regehr/papers/swarm12.pdf)). FoundationDB randomizes cluster size, workloads, fault parameters, knobs and the set of enabled BUGGIFY sites per run ([FDB paper](https://www.foundationdb.org/files/fdb-paper.pdf)), and TigerBeetle cites swarm testing as an inspiration ([TigerBeetle liveness post](https://tigerbeetle.com/blog/2023-07-06-simulation-testing-for-liveness/)).

### PCT is the one scheduler with a proof, and it fits a one-thread runtime

For n threads and k steps, each PCT run finds a bug of depth d, the minimum number of ordering constraints needed to expose it, with probability **at least 1/(n·k^(d−1))** ([Burckhardt et al., ASPLOS 2010](https://www.microsoft.com/en-us/research/publication/a-randomized-scheduler-with-probabilistic-guarantees-of-finding-bugs/)). The algorithm, from background knowledge since the PDF was unreadable, works like this. Give each task a random distinct priority. Always run the highest-priority ready task. At d−1 randomly chosen steps, drop the running task below everyone else. The whole schedule is a handful of numbers, so it is easy to log and to shrink. AWS's shuttle ships `check_pct` beside random, uniform-random-walk, exhaustive-DFS and replay schedulers, plus a `PortfolioRunner` that runs several schedulers at once ([shuttle](https://docs.rs/shuttle/latest/shuttle/scheduler/index.html)). POS improves on PCT by sampling partial orders, so it wastes no runs on reorderings of independent steps ([POS, CAV 2018](https://www.cs.columbia.edu/~junfeng/papers/pos-cav18.pdf)). RFF, a greybox fuzzer that treats new reads-from pairs as new behaviour, "consistently finds bugs in more programs than any other approach" in its evaluation, but has no guarantee ([RFF, ASPLOS 2024](https://www.comp.nus.edu.sg/~umathur/publications/2024-asplos-wolff-rff-greybox-concurrency-fuzzing/)). PCT is unfair: a low-priority task can starve, so it suits safety checks, not liveness. Coyote's recommended `portfolio` mixes fair random, a PCT-style prioritizer and a "fair-prioritization" that switches to fair scheduling partway through a run ([Coyote liveness](https://microsoft.github.io/coyote/how-to/liveness-checking)). Exhaustive tools such as loom cover every interleaving with partial-order reduction, and their docs say a preemption bound of 2 or 3 "is enough to catch most bugs". They are practical only for small models ([loom](https://docs.rs/loom/latest/loom/)).

### A choice log turns replay, shrinking and branching into one mechanism

Hypothesis's central idea is to treat a run as the sequence of choices it consumed, not as a seed. "In order to shrink outputs it almost always suffices to shrink inputs" ([Hypothesis](https://hypothesis.works/articles/compositional-shrinking/)), and the ECOOP 2020 paper defines reduction as an ordering over choice sequences, evaluated against C-Reduce and delta debugging ([MacIver & Donaldson](https://drops.dagstuhl.de/entities/document/10.4230/LIPIcs.ECOOP.2020.13)). shuttle prints a failing schedule as a short string to paste into `replay`, and Coyote writes a `.trace` file that `coyote replay` runs under a debugger ([Using Coyote](https://microsoft.github.io/coyote/get-started/using-coyote/)). Seeds are fragile: "A seed may stop reproducing a bug once code changes" ([Phil Eaton](https://notes.eatonphil.com/2024-08-20-deterministic-simulation-testing.html)). A log of (kind, bound, value) entries survives small edits better, and it is the thing shrinking works on. The following points are inferences, not sourced. Branching from a state without snapshots means replaying a recorded prefix and then drawing fresh choices. That is how a library can afford Antithesis-style branching: re-execution stands in for the hypervisor's snapshots, at the cost of rerunning the prefix. Sub-streams per choice kind (schedule, faults, user randomness, BUGGIFY activation keyed by site) stop one kind's extra draws from shifting the others. I found no published schedule shrinking for shuttle or Coyote, and no public account of how FoundationDB or TigerBeetle minimize failing seeds.

### Guidance has the best evidence and the highest cost

Mallory abstracts runs into happens-before summaries and learns a fault-injection policy with Q-learning. In 24 hours it explored **54% more distinct states than Jepsen**, found bugs 1.87× faster, and found 22 zero-day bugs with 6 CVEs ([Mallory, CCS 2023](https://arxiv.org/abs/2305.02601)). The open-source Rust framework moonpool snapshots and branches when a `sometimes` assertion is first satisfied ([moonpool book](https://pierrez.github.io/moonpool/part3-building/13-assertion-concepts.html)). Every guided approach needs three things: a feedback signal, a corpus of interesting prefixes, and the ability to branch from a prefix. The cheap signals for a language runtime are first hits of `sometimes`, BUGGIFY sites that fired, new (task, channel-operation) or reads-from pairs, and new panic sites. This is the most valuable step and the last one to build.

### Liveness needs a phase change, not just a longer run

TigerBeetle's liveness mode starts with random faults. It then picks a quorum as the "core", keeps that core fully available, and makes faults outside it permanent. The core must then make progress within a bound. This found a livelock from a permanent asymmetric partition and a "repair resonance", where repair requests always went to the wrong peer, **both missed by safety mode** ([TigerBeetle](https://tigerbeetle.com/blog/2023-07-06-simulation-testing-for-liveness/)). FoundationDB speeds up the simulation after 300 simulated seconds and cuts disruptive BUGGIFY sites to tiny probabilities so the system can recover ([transactional.blog](https://transactional.blog/simulation/buggify)). Coyote's monitors have hot and cold states. A fair run that stays hot for more than 5N of its 10N steps is reported as a liveness bug, and unfair schedulers are used only for safety ([Coyote](https://microsoft.github.io/coyote/how-to/liveness-checking)). Antithesis's `eventually_` commands do the same: stop faults, then check with retries.

## Determinism leaks come from below the program, and everyone detects them by running twice

### Three API shapes, one recurring structure

The tools split into runtime swaps (madsim, turmoil, shuttle), composable workloads (FoundationDB) and assertion catalogues (Antithesis). turmoil's whole API is a builder, named host closures and one client closure that is the test, with `partition`, `repair`, `hold` and `release` for manual control ([turmoil docs](https://docs.rs/turmoil/latest/turmoil/)). FoundationDB writes a test as a TOML list of workloads that run together. **Faults are just more workloads**: `RandomClogging` and `Attrition`, with `machinesToKill`, `machinesToLeave` and `reboot`, sit beside the `Cycle` workload. Cycle keeps keys in a ring, so a broken ring exposes an isolation violation ([CycleTest.toml](https://raw.githubusercontent.com/apple/foundationdb/main/tests/fast/CycleTest.toml)). Hypothesis's stateful testing adds `@invariant()`, which "runs after every step" ([Hypothesis](https://hypothesis.readthedocs.io/en/latest/stateful.html)). sled checks safety after every delivered message ([sled](https://sled.rs/simulation.html)). Phil Eaton reduces the whole pattern to `main()` calling `start(clock, seed)` with real values while the simulator passes controlled ones ([Eaton](https://notes.eatonphil.com/2024-08-20-deterministic-simulation-testing.html)). That is exactly Lugha's capability-passing `main`. For checking histories, Porcupine needs only a `Model` with `Init` and `Step` over call and return events ([Porcupine](https://github.com/anishathalye/porcupine)). Elle checks isolation in roughly linear time over hundreds of thousands of operations, where Knossos often stops at "a few hundred operations per history" ([Elle](https://github.com/jepsen-io/elle)).

### Leaks hide in dependencies, runtimes and bytes on the wire

S2 controlled its own code and still found leaks. "CI failures did not reproduce on Macs", and wall-clock timestamps ended up inside HTTP packets. Their fix was a CI meta test that reruns each seed and **compares full TRACE logs, not hashes**. Runs now match "down to the bytes on the wire" ([S2](https://s2.dev/blog/dst)). To get there they overrode `getrandom`, `getentropy` and `clock_gettime` in libc. The mad-turmoil source notes that fastrand mixes the current time into its hasher even when seeded. madsim forbids spawning system threads by default "because it may cause non-determinism". Its `check_determinism` runs a test twice and compares the logged random values ([madsim runtime](https://raw.githubusercontent.com/madsim-rs/madsim/main/madsim/src/sim/runtime/mod.rs)). Resonate's CI "runs each seed twice and diffs the logs" ([Resonate](https://docs.resonatehq.io/evaluate/how-resonate-is-tested)). FoundationDB draws one last random number at the end of each run, its "unseed", and compares it across repeats. Wilson called that "useful but not foolproof" ([talk notes](https://alex-ii.github.io/notes/2018/04/29/distributed_systems_with_deterministic_simulation.html)). Polar Signals saw occasional divergence they never explained, hence "mostly" ([Polar Signals](https://www.polarsignals.com/blog/posts/2024/05/28/mostly-dst-in-go)). shuttle's own nondeterminism check carries an explicit caveat: passing it guarantees nothing ([shuttle](https://docs.rs/shuttle/latest/shuttle/scheduler/index.html)).

Practitioners repeat the same lessons. Results depend more on the workload than on the simulator, and "branch coverage is a weak signal" ([Eaton](https://notes.eatonphil.com/2024-08-20-deterministic-simulation-testing.html)). Every failure should print one replay token; TigerBeetle reproduces from "a seed number and the Git commit" ([VOPR](https://github.com/tigerbeetle/tigerbeetle/blob/main/docs/internals/vopr.md)). DST needs a non-deterministic companion for real binaries and clients: TigerBeetle's Vortex runs release builds behind a fault-injecting TCP proxy and caught client-binding bugs DST cannot reach ([Vortex](https://tigerbeetle.com/blog/2025-02-13-a-descent-into-the-vortex/)). S2 runs simulations on every PR plus "thousands of nightly trials"; FoundationDB runs tens of thousands nightly.

No source addressed floating-point differences across CPUs (FMA contraction, ARM against x86-64), and none covered allocation-address ordering in a DST context. Both matter for Lugha, as the next section explains.

## What std.sim should be, and the order to build it in

Everything in this section is design inference. It applies the sourced findings above to the Lugha facts given in the brief. The code below is illustrative and is not a settled API; each piece needs its own discovery and PRP.

### Lugha starts closer than FoundationDB did

Lugha already has several of the hard parts:

- Capabilities make fakes ordinary values, which no other language's simulator gets for free. madsim and S2 patch libc and fork crates for this.
- Plain tests run on virtual time, on one worker, with a seeded ready-task chooser (`--shuffle=SEED`).
- The test `Entropy` is seeded, and SipHash keys are fixed in deterministic runs.
- Reference counting frees objects at points fixed by the program, not by a collector's timing.
- The checker's whole-program reach analysis (E0515, E0482) can prove a test never reaches extern C.

The gaps are just as concrete. `monotonic_ms` returns 0 instead of virtual time. The test `Net` is the real loopback network, and the test `Fs` is a real temporary folder. `File` has no `sync`. The shuffle seed is a seed, not a logged stream of choices. And cancelling a scope runs `defer`s, which a real crash never does.

### Prerequisites in the language and runtime

**A clock on virtual time.** In tests, `monotonic_ms` should return the virtual-time counter, and `now_ms` should return the frozen epoch plus virtual time. Then timeouts, retries and leases behave as they will in production. Under std.sim, each machine's `now_ms` adds its own offset, which can drift or jump while staying monotonic per machine (TigerBeetle's model). This is useful on its own: today any test of a monotonic deadline is meaningless, because the clock never moves.

**One runtime-owned chooser with a log.** Every nondeterministic decision should go through one runtime call, `choose(kind, bound) -> u64`, and be appended to an in-memory log. That covers which ready task runs, which ready `select` arm wins, test `Entropy` draws, fault decisions and BUGGIFY activation. Sub-streams derived from the seed per kind keep extra draws of one kind from shifting the others. Following Antithesis's randomness rule, user-level randomness in a simulation should draw per decision from this chooser, never seed a private PRNG once.

**`File.sync` and `Dir.sync`.** Without an explicit durability point, no simulated disk can say what a crash keeps. Trinity hit exactly this wall. These are worth having in production regardless: `fsync`, plus a directory sync so renames and new files become durable. The spec should state the contract plainly. A failed `sync` is sticky: the unsynced data counts as lost, and a later `sync` must not report success for it (fsyncgate).

**Crash is not cancellation.** Cancelling a scope unwinds and runs `defer`s. A real crash runs nothing. Rather than add a new unwinding mode to the runtime, std.sim can **sever first, then cancel**. When a machine crashes, it first marks that machine's simulated capabilities dead: its disk handles stop affecting the durable image, and its sockets reset. Only then does it cancel the machine's scope. `defer`s still run, but they can't write durable state or send anything, so the outside world sees a crash. This needs a capability-level "dead" flag, not a runtime change. Whether in-memory side effects of those `defer`s (an actor outside the machine, say) are acceptable is a judgement call for the PRP.

**A guard against code the simulator cannot see.** Reuse the reach analysis: a `@test(sim)` whose code reaches `extern fun`, `std.tls`/`std.crypto` (OpenSSL's own RNG and clock), `Proc`, or the real `Fs`/`Net` gets a new error code, or at least a warning listing the path, in the style of E0515. This is stronger than anything madsim or S2 can offer. They interpose libc after the fact; Lugha can refuse at compile time.

### The simulated world

**Net.** One virtual-time event queue ordered by (delivery time, sequence number), with per-(source, destination) links. Link parameters follow TigerBeetle: exponential delay with a floor, a drop probability, a duplicate probability for `Udp`, capacity, clog with a duration, and partitions (symmetric or one-way, with minimum durations). `Conn` keeps TCP's contract: bytes arrive in order or not at all, and faults appear as refused connects, resets mid-stream, stalls (clogs), half-closes and reads split at random byte boundaries. Name resolution is a table inside the simulation. Since `std.http` takes a `Net`, it should run unchanged over this network, as long as `Date` headers read the `Clock` capability (S2's leak).

**Disk.** Each machine gets an in-memory `Dir`. Each file has a durable image and a volatile list of unsynced operations, and the directory has unsynced entries (created, renamed, removed). `sync` moves a file's operations to its durable image; `Dir.sync` does the same for entries. On a crash, the chooser keeps the durable image plus a seed-chosen *prefix* of the unsynced operations. With a configured probability, one sector of a pending write is torn or corrupted (TigerBeetle). Further faults are on by configuration: I/O errors, sticky `sync` failure, `ENOSPC`, latency on virtual time, and, for programs that checksum, bit flips and misdirected writes. Following TigerBeetle's atlas, fault budgets should be bounded so a correct program can survive them. Machines with only one copy of their data get no corruption by default.

**Machines.** A machine is a name, an init function and its own capability bundle: a `Net` endpoint, a `Dir`, a `Clock` with an offset and an `Entropy` sub-stream. Its tasks live in one scope owned by the simulator. Its init function is re-run on restart against the same durable `Dir`, matching madsim's `init` and `restart`. A sketch:

```lugha
@test(sim)
fun replicas_agree(sim: Sim) {
    for i in 0..3 {
        sim.machine("r{i}", fun(caps: MachineCaps) { replica_main(caps.net, caps.dir, caps.clock) });
    }
    let client = sim.client("c");           // the test body acts as a client host
    sim.faults(sim.Faults.swarm());         // per-seed random subset of fault kinds and rates
    sim.during(60_000, fun() { workload(client) });   // chaos phase, virtual ms
    sim.heal();                             // stop faults, fair scheduling
    sim.eventually(10_000, fun() { check_converged(client) });
}
```

Fault injectors are ordinary tasks holding a control handle, as in FoundationDB's "faults are workloads". `sim.crash(m)`, `sim.restart(m)`, `sim.pause(m)`, `sim.partition(a, b)`, `sim.clog(a, b, ms)` and `sim.skew(m, ms)` cover both hand-written scenarios and random schedules.

### The assertion set

The std.sim assertions should be `always(cond, "msg")`, `sometimes(cond, "msg")`, `reachable("msg")`, `unreachable("msg")` and `always_or_unreachable(cond, "msg")`. Numeric forms such as `sometimes_greater(x, y, "msg")` come later, once guidance can use them. The compiler sees every call, so it can **catalogue every assertion site at build time**. That replaces Antithesis's instrumentor, and a never-reached `sometimes` shows up as failing instead of invisible. I recommend the stricter Go SDK reading for `always`: an `always` never reached across a sweep is reported, as a warning, not silently passed. `sometimes` and `reachable` are aggregated across all seeds of a sweep and printed as a coverage table ("never reached: leader change during commit"). That table answers Wilson's "is my DST working?". `always` and `unreachable` fail the run at once and print the replay token. Liveness is `sim.eventually(deadline_ms, check)`: retry on virtual time after `heal()` under a fair scheduler, with a step budget that also catches busy loops which never let virtual time advance. Making the message a string literal keeps identity stable, which is a reasonable discovery call. The assertions are no-ops outside simulation, so they can stay in production code like BUGGIFY. That includes `buggify("site") -> bool`, which is activated per run from a sub-stream keyed by the site and fires 25% of the time by default.

### Seeds, logs, replay and shrinking in `lughac test`

A failure prints one command, for example `lughac test --filter replicas_agree --sim-seed=0x9f3a…`, with the lughac version and a source hash alongside, as TigerBeetle pairs its seed with the commit. The full choice log is written to a file and accepted by `--sim-replay=FILE`. When the replayed program asks for a choice past the end of the log, it takes the default choice, as Hypothesis-style shrinkers expect. The shrinker repeatedly does one of these and keeps the edit if the same assertion fails at the same place:

- delete a fault;
- replace a scheduling choice with "keep running the current task";
- lower a number;
- shorten a phase.

`--seeds=N` sweeps seeds in parallel processes, since the work is embarrassingly parallel. A per-test corpus file of seeds that once failed or first hit a `sometimes` is replayed on every run, which turns Eaton's "turn failing seeds into tests" into tooling. `--sim-check` runs each seed twice and compares the event traces (scheduling picks, sends, deliveries, drops, crashes, clock jumps, assertion hits), printing the **first differing line**, not just a mismatched hash, as S2 learned. CI should run it on a sample of seeds on every push.

### Leaks specific to Lugha's runtime

Most leaks are closed by construction: capabilities, one worker, fixed SipHash keys, the seeded `Entropy`. Three need attention. First, anything that orders by allocation address: printing a pointer, a cycle collector or free list that iterates in address order, or a map keyed by identity. Reference counting makes free *timing* deterministic, but addresses depend on the allocator and the platform. Second, cross-target replay. 32-bit ARM's 4-byte pointers change layouts and growth thresholds, and FMA contraction can change floating-point results. Seeds should be promised to replay on the same target and lughac version, not across targets, unless a later PRP proves otherwise. Third, anything the runtime does outside the chooser, for example the order of timer callbacks at equal virtual times. Break those ties by sequence number. The run-twice check is the safety net for all three.

### Where Lugha will stay weaker than Antithesis

An in-language simulator sees only Lugha code and the Lugha runtime. Antithesis tests unmodified binaries in any language, across many containers, with real kernels. Lugha's simulator will not cover C libraries, OpenSSL, real TCP stacks, child processes, the multi-worker runtime's own races (simulation runs on one worker), or performance problems (FoundationDB's paper says simulation can't reliably find them). It has no snapshots, so branching costs a replay of the prefix. Its fault model is only as good as the contract it encodes. Its advantages are real too. It is free and local. A failure reproduces on the developer's machine from one command. It runs on every target lughac supports, where Antithesis runs only on x86-64. And it can refuse escapes at compile time. A TigerBeetle-style Vortex layer, real builds of a program behind a faulty proxy, stays useful beside it.

### Build order: thirteen PRP-sized steps, each useful alone

| # | Step | Useful alone because |
| --- | --- | --- |
| 1 | Test `Clock` on virtual time (`monotonic_ms`, epoch plus virtual `now_ms`) | Timeouts and leases become testable in plain tests |
| 2 | Runtime chooser with sub-streams and an in-memory choice log; `--shuffle` and `select` routed through it; failures print a replay command | Every existing shuffled test gains exact replay |
| 3 | `--sim-check`: run twice, compare traces, print the first divergence | Catches leaks in today's runtime before std.sim exists |
| 4 | `std.sim` assertions (`always`, `sometimes`, `reachable`, `unreachable`) with a compile-time catalogue and a coverage report across seeds | Coverage signal for any concurrent test |
| 5 | `File.sync` and `Dir.sync` on real systems, with the sticky-failure contract in the spec | Production programs can be durable |
| 6 | Simulated disk: durable and volatile images, crash with prefix survival, torn sectors, errors, `ENOSPC` | Crash-consistency tests of a single storage engine |
| 7 | Simulated `Net`: link queue, delay, drop and duplicate (UDP), clog, partition, resets (TCP) | Deterministic network tests in place of loopback |
| 8 | Machines: declare, crash (sever, then cancel), restart, pause; per-machine clock skew | Whole clusters in one test |
| 9 | Reach check: sim tests reaching extern C, `std.tls`/`std.crypto`, `Proc` or real capabilities are refused | Blocks the main leak class at compile time |
| 10 | `--seeds=N` sweeps, swarm fault configuration printed per seed, `buggify` sites, a seed corpus file | Turns a simulator into a bug finder |
| 11 | PCT and fair schedulers, with a portfolio; `heal()` and `eventually` liveness phase with a step budget | Bounded guarantees for shallow ordering bugs; livelocks |
| 12 | Choice-log shrinking and `--sim-replay=FILE` | Small, readable failures |
| 13 | Guided exploration: archive prefixes that first hit a `sometimes`, a new `buggify` site or a new (task, channel) pair; replay and branch from them | Antithesis-style search without a hypervisor |

A later, optional step is a Porcupine-style linearizability checker written in Lugha (`Model { init, step }` over recorded call and return events). An Elle-style isolation checker is larger and can come after that.

## Conclusion

The research changes the framing of the question. Antithesis is not the template for Lugha. It is the expensive answer to a problem that capability passing already solves for code written in Lugha. Antithesis's lasting contributions, beyond what FoundationDB already did, are about *search*, not determinism. They are: assertions that count as failing until reached, randomness drawn per decision so each choice can be steered, workloads composed by role, faults stopped before liveness checks, and branching from interesting states. Each of those carries over to a language runtime once every decision flows through one logged chooser. That makes the chooser, step 2, the keystone. Replay, the determinism check, shrinking, PCT and guidance all build on it, and it improves every existing `--shuffle` test the day it lands.

The real risk for std.sim is not determinism; Lugha's design makes that tractable and run-twice checking polices it. The risk is a simulator that runs fast, passes every seed and explores nothing. Every mature team says so in some form: workload quality matters more than the simulator, the fault model encodes only what you believed about the OS, and real binaries need a non-deterministic companion. So the `sometimes` coverage report (step 4) and the weakest-realistic disk contract (steps 5 and 6) matter more than any clever scheduler. A Lugha simulator that clearly tells its users which scenarios their seeds never reached will be worth more than one that searches cleverly without saying what it missed.
