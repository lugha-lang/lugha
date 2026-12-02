# Prior art: how deterministic simulation testing (DST) systems simulate the world

Researched 2026-12-02. Sources were fetched this session unless a bullet says "[prior knowledge, not re-fetched]". Those bullets name the usual primary source, but the report writer should treat them as lower confidence.

Systems fall into three families. This split matters for the design of std.sim:
1. **In-process, library-level simulation.** The code under test is written against an I/O abstraction, and a simulated implementation is swapped in. Examples: FoundationDB Flow/sim2, TigerBeetle VOPR, Dropbox Trinity, sled's guide, Resonate, turmoil, madsim, S2's mad-turmoil. **This is the family closest to Lugha's capability interfaces.**
2. **Whole-process interposition.** Real binaries run under a simulated kernel or runtime: Shadow (LD_PRELOAD plus seccomp), Polar Signals (Go compiled to WASM, a patched runtime).
3. **Hypervisor-level simulation.** Unmodified containers run inside a deterministic VM: Antithesis, which WarpStream uses.
4. Contrast: **Jepsen/Elle** runs real clusters with real faults. It is not deterministic, and its checking happens after the run, on histories.

## How is the network simulated?

### Takeaway
Every in-process simulator routes messages through an in-memory, per-link priority queue keyed by a randomly drawn delivery time. Reordering is not modelled separately; it emerges from that queue. Faults are drops, duplication/replay, partitions (including asymmetric ones), "clogging" (links that hold messages without dropping them), capacity-limited links, and connection failures. Most simulators work at the message or RPC level. Only Shadow and turmoil model TCP/UDP socket semantics, and only Shadow models a real TCP stack.

### Cited Findings
- **FoundationDB:** all network communication is abstracted. Many FDB server processes in one simulator process "communicate with each other through a simulated network in a single discrete-event simulation"; "the production implementation is a simple shim to the relevant system calls." — [FDB SIGMOD 2021 paper, §4](https://www.foundationdb.org/files/fdb-paper.pdf)
- FDB injects "a variety of network faults, partitions, and latency problems" and "randomizes event times." — [FDB paper §4](https://www.foundationdb.org/files/fdb-paper.pdf)
- FDB's "swizzle-clogging": pick a random subset of nodes, clog their network connections one by one over a few seconds, then unclog them in random order. It also simulates connection failures and delayed channels. — [FDB testing docs](https://apple.github.io/foundationdb/testing.html)
- **TigerBeetle's PacketSimulator:**
  - One-way delay is exponential with a mean (`one_way_delay_mean`) and floored at `one_way_delay_min`.
  - Each packet gets a `ready_at` time and goes into a per-path priority queue, so reordering is emergent, not a separate option.
  - `packet_loss_probability` drops a packet at delivery. `packet_replay_probability` resubmits a clone and still delivers the original, which gives duplication.
  - Partition modes are `uniform_size`, `uniform_partition` and `isolate_single`. `partition_symmetry` can be symmetric or asymmetric (traffic flows one way).
  - Partitions come and go by per-tick probabilities (`partition_probability`, `unpartition_probability`), with minimum durations (`partition_stability`, `unpartition_stability`). Clients are never partitioned.
  - `path_maximum_capacity`: when a path is full, a random queued packet is dropped.
  - `path_clog_probability` / `path_clog_duration_mean`: a clogged path holds its packets and delivers nothing until the clog ends.
  - Source: [tigerbeetle src/testing/packet_simulator.zig](https://raw.githubusercontent.com/tigerbeetle/tigerbeetle/main/src/testing/packet_simulator.zig)
- TigerBeetle summary: the VOPR "may drop and reorder packets, partition the network, or corrupt reads and writes to the 'disk'." — [VOPR internals doc](https://github.com/tigerbeetle/tigerbeetle/blob/main/docs/internals/vopr.md)
- **sled's simulation guide:**
  - Write each node as a state machine, `receive(msg, at) -> [(msg, destination)]`, plus `tick(at)`. The same code runs on the simulator and on real TCP.
  - Use an asynchronous network model where "any message can be arbitrarily delayed (maybe forever, dropped) or reordered." Each message gets a deterministic delivery time, or is dropped, and goes into a priority queue.
  - Source: [sled simulation guide](https://sled.rs/simulation.html)
- **Dropbox Trinity:** the network is a Rust mock backend that "can reorder, delay, or fail any RPC." It works at the RPC level, not at sockets. — [Dropbox, "Testing sync at Dropbox", 2020-04-20](https://dropbox.tech/infrastructure/-testing-our-new-sync-engine)
- **Resonate (TypeScript SDK DST):** from the seed, each message is "dropped, duplicated, or delayed." The real transport is not simulated; transport bugs are left to end-to-end suites. — [Resonate docs, "How Resonate is tested"](https://docs.resonatehq.io/evaluate/how-resonate-is-tested)
- **turmoil:** `turmoil-net` is "a deterministic simulated socket stack", a drop-in replacement for `tokio::net`. It can inject latency, drops and partitions, with multiple hosts in a single thread. — [turmoil README](https://github.com/tokio-rs/turmoil)
- turmoil has TCP (`TcpListener`/`TcpStream`) and UDP sockets, plus `hold`/`release` (park messages on a link) and `partition`/`repair`. [prior knowledge, not re-fetched; docs.rs/turmoil]
- **S2:** uses turmoil's `TcpListener`/`TcpStream` behind a compile-time feature in DST mode. — [S2 blog, 2025-04-02](https://s2.dev/blog/dst)
- **madsim:** its API can "kill a process, disconnect the network". It also provides patched madsim-tonic (gRPC), madsim-etcd-client, madsim-rdkafka and madsim-aws-sdk-s3, so simulation happens at the level of whole client libraries. — [madsim README](https://github.com/madsim-rs/madsim)
- **Shadow:** a simulated kernel handles "socket, pipe, timer… TCP/UDP packets, routing, queuing, and bandwidth limits". The network is "a private, simulated network environment that is completely isolated from the real network." — [Shadow design doc](https://shadow.github.io/docs/guide/design_2x.html)
- Shadow configures topology as a GML graph with latency, packet loss and bandwidth per edge. [prior knowledge, not re-fetched; shadow.github.io network graph docs]
- **WarpStream/Antithesis:** Antithesis "disrupts the network" between producer and Agent, and between Agent and control plane. It injects faults, latency, thread hangs and restarts. — [WarpStream blog, 2024-03-12](https://www.warpstream.com/blog/deterministic-simulation-testing-for-our-entire-saas)

### Inferences
- For Lugha's `Net` capability, the cheapest meaningful model is a per-(src,dst) link with a delay distribution, drop, duplicate, clog and partition, using one virtual-time priority queue. This matches TigerBeetle and sled.
- Stream (TCP-like) semantics add connection-level faults: refused connects, resets mid-stream, half-closes and byte-boundary splitting of reads. These are what turmoil and Shadow add over message-level simulators. If Lugha's Net exposes streams, std.sim must decide whether a "drop" means losing bytes (not TCP-like) or resetting the connection (TCP-like). Keeping in-order, reliable delivery per connection, and making faults show up as resets or stalls, matches what TCP programs actually see.
- Swarm-style randomization of the fault parameters per run (FDB) beats fixed rates.

### Gaps
- turmoil's exact TCP fault vocabulary (e.g. RST injection) was not confirmed this session; check docs.rs/turmoil.
- FDB sim2's per-packet latency distribution was not found in primary sources fetched here.

## How is the disk simulated, and what crash model is used?

### Takeaway
TigerBeetle has the richest in-process disk model:
- in-memory sectors with latency;
- read and write corruption confined to "faulty areas";
- misdirected writes;
- crash-time corruption of the targets of pending writes;
- a cluster-wide "fault atlas" that keeps faults within what the protocol can recover from.

FoundationDB models corruption of unsynced writes on reboot, plus disk speed and fullness. Dropbox Trinity uses an in-memory filesystem with error injection and reordering, but cannot test fsync durability. For any of this to mean something, the code under test must make durability explicit: write, then sync, then rename/dirsync. The simulator then discards or corrupts everything not covered by a completed sync.

### Cited Findings
- **TigerBeetle simulated Storage** (from its doc comments):
  - It injects "faults that a fully-connected cluster can (i.e. should be able to) recover from."
  - Read and write latency are exponential around a mean, with a minimum, counted in ticks.
  - `read_fault_probability` and `write_fault_probability` corrupt a sector only inside a faulty area.
  - A corrupted read flips one bit at a position derived from the pristine data, so retries see the same corruption. A fault persists until the sector is written again.
  - `write_misdirect_probability` sends a whole write to another offset in the same zone; at most one misdirect per Storage at a time.
  - Reads of never-written sectors return random bytes.
  - On crash, `reset()` cancels pending reads and drops pending writes. With `crash_fault_probability`, one random sector of each pending write's target is marked faulty. That is how torn writes are modelled: there is no partial application.
  - `transition_to_liveness_mode()` zeroes the fault rates.
  - Source: [tigerbeetle src/testing/storage.zig](https://raw.githubusercontent.com/tigerbeetle/tigerbeetle/main/src/testing/storage.zig)
- **ClusterFaultAtlas:** "each header/prepare/block must be valid (not faulty) at a majority of replicas." Each chunk is faulty at no more than `quorums.replication - 1` replicas. It will "never corrupt all chunks of a particular replica." Single-replica clusters get no WAL or grid faults, because they are unrecoverable. — [storage.zig](https://raw.githubusercontent.com/tigerbeetle/tigerbeetle/main/src/testing/storage.zig)
- **TigerBeetle production fault model:**
  - It assumes the disk "will fail": silent corruption, misdirected I/O, and gray failure (a slow disk).
  - Cited annual rates: silent corruption 0.031% of SSDs and 1.4% of enterprise HDDs; misdirected I/O 0.023% of SSDs and 0.466% of nearline HDDs.
  - Data is immutable, checksummed and hash-chained. It uses O_DIRECT and its own page cache. The cluster stays available "unless the data gets corrupted on every single replica."
  - The page calls fsync failure handling "particularly hard" but gives no details.
  - Source: [TigerBeetle safety docs](https://docs.tigerbeetle.com/concepts/safety/)
- VOPR checkers verify that replicas' data files are byte-for-byte identical across caught-up nodes. — [VOPR doc](https://github.com/tigerbeetle/tigerbeetle/blob/main/docs/internals/vopr.md)
- **FoundationDB:** the simulator injects "disk behavior (e.g. the corruption of unsynchronized writes when machines reboot)". — [FDB paper §4](https://www.foundationdb.org/files/fdb-paper.pdf)
- FDB also models drive performance and drive space, including "a drive filling up". — [FDB testing docs](https://apple.github.io/foundationdb/testing.html)
- FDB's paper warns that "several bugs have resulted from the true operating system contract being weaker than it was believed to be." The simulator only finds bugs the model encodes. — [FDB paper §4 Limitations](https://www.foundationdb.org/files/fdb-paper.pdf)
- **Dropbox Trinity:** an in-memory filesystem mock "can inject errors, reorder requests, and simulate crashes", giving about 10x more runs than native-filesystem mode. But "Trinity can't reboot the machine, so it can't test fsync durability." — [Dropbox 2020](https://dropbox.tech/infrastructure/-testing-our-new-sync-engine)
- **turmoil-fs:** a simulated filesystem, a drop-in replacement for `std::fs`/`tokio::fs`, with "torn writes" listed as injectable. `turmoil-io-uring` simulates io_uring on top of it. — [turmoil README](https://github.com/tokio-rs/turmoil)
- **Polar Signals:** the filesystem is not simulated yet; mocking it is listed as future work. — [Polar Signals 2024-05-28](https://www.polarsignals.com/blog/posts/2024/05/28/mostly-dst-in-go)
- **sled guide:** failure testing should cause "all IO to fail during testing" (i.e. inject I/O errors everywhere). — [sled simulation guide](https://sled.rs/simulation.html)
- **Crash-consistency background** [prior knowledge, not re-fetched]:
  - The ALICE paper (Pillai et al., "All File Systems Are Not Created Equal", OSDI 2014) shows file systems differ in which operations persist atomically and in order: appends, renames, and whether directory entries persist without a directory fsync. It found crash-consistency bugs in 11 widely used applications (LevelDB, SQLite, Git, etc.). — usenix.org/conference/osdi14/technical-sessions/presentation/pillai
  - "fsyncgate" (2018, PostgreSQL): on Linux, a failed fsync may clear the dirty/error state, so a retried fsync can "succeed" while data was lost. PostgreSQL's fix was to PANIC on fsync failure rather than retry. — wiki.postgresql.org/wiki/Fsync_Errors
  - Rebello et al., "Can Applications Recover from fsync Failures?" (USENIX ATC 2020) studies this across applications.

### Inferences
- A meaningful simulated `Dir/File` for Lugha needs:
  - (a) an explicit `sync` (and directory sync, or a rename-is-durable-only-after-dirsync rule);
  - (b) a per-file "durable image" and a "volatile image". A crash keeps the durable image plus an arbitrary, seed-chosen subset or prefix of unsynced writes, optionally with a torn sector (FDB, TigerBeetle, ALICE);
  - (c) fsync failure that is sticky and that loses the unsynced data (fsyncgate semantics), so programs that retry fsync are caught;
  - (d) optional bit-rot and misdirected writes, for programs that checksum.
- Faults should be bounded so the program can be expected to survive them (TigerBeetle's atlas). Otherwise every run fails on unrecoverable faults, and there is no signal.
- Disk-full (ENOSPC) and slow-disk latency are cheap to add and were found useful (FDB).

### Gaps
- FDB sim2's exact disk model (e.g. which unsynced writes survive, and in what order) was not found in a fetched primary source; it lives in the source (`fdbrpc/sim2.actor.cpp`, AsyncFileNonDurable). [prior knowledge]
- No fetched source detailed turmoil-fs's crash semantics beyond "torn writes".

## How are clocks handled?

### Takeaway
Every system uses virtual time that advances by discrete events: jump to the next timer when everything is idle. That gives speedups when CPU use is low. TigerBeetle additionally simulates per-replica clock *offsets*, so code that reads wall time is tested against skew. Coarse "advance only when all tasks are blocked" schemes (Go faketime, tokio paused clock) are simpler but can hang on busy loops.

### Cited Findings
- **FDB:** network, disk, time and PRNG are all abstracted (Figure 6: "Sim. Clock"). The paper says: "Discrete-event simulation can run arbitrarily faster than real-time if CPU utilization within the simulation is low, as the simulator can fast-forward clock to the next event." — [FDB paper §4](https://www.foundationdb.org/files/fdb-paper.pdf)
- FDB's testing docs say simulations run at "about a 10-1 factor of real-to-simulated time". — [FDB testing docs](https://apple.github.io/foundationdb/testing.html)
- **TigerBeetle:**
  - Packet and storage timing count ticks; tick time is `ticks * constants.tick_ms`. — [packet_simulator.zig](https://raw.githubusercontent.com/tigerbeetle/tigerbeetle/main/src/testing/packet_simulator.zig)
  - It does not rely on synchronized clocks or leader leases. It builds a fault-tolerant "cluster time" from all replicas' clocks. — [TigerBeetle safety docs](https://docs.tigerbeetle.com/concepts/safety/)
  - The VOPR "can speed up time arbitrarily". — [VOPR doc](https://github.com/tigerbeetle/tigerbeetle/blob/main/docs/internals/vopr.md)
  - Its simulated `Time` gives each replica a realtime offset that is linear drift, periodic, step jumps, or "non-ideal" (a mixture), while monotonic time stays tick-based. [prior knowledge, not re-fetched: `src/testing/time.zig` returned 404 at that path, so the file may have moved]
- **Dropbox Trinity:** "Timers are mockable, so Trinity can fast-forward time and fire timeouts on demand." — [Dropbox 2020](https://dropbox.tech/infrastructure/-testing-our-new-sync-engine)
- **Polar Signals:** uses Go's `-tags=faketime`, where time "starts at a fixed timestamp and advances only when all goroutines are blocked". The post calls this "very coarse-grained" and notes edge cases where a program can loop forever. — [Polar Signals 2024-05-28](https://www.polarsignals.com/blog/posts/2024/05/28/mostly-dst-in-go)
- **S2:**
  - Overrides libc `clock_gettime` to use turmoil's clock, scoped by a `SimClocksGuard`.
  - Tokio's single-threaded scheduler runs with a paused clock.
  - HTTP timestamps in packets were a surprising source of trace differences.
  - Source: [S2 blog 2025-04-02](https://s2.dev/blog/dst)
- **sled guide:** time is passed in explicitly as the `at` argument to `receive`/`tick`. — [sled guide](https://sled.rs/simulation.html)
- **WarpStream/Antithesis:** sleeps and timers are simulated, so the hypervisor "doesn't actually have to wait". — [WarpStream 2024](https://www.warpstream.com/blog/deterministic-simulation-testing-for-our-entire-saas)
- **Shadow:** time-related syscalls are answered in the shim from shared memory. — [Shadow design doc](https://shadow.github.io/docs/guide/design_2x.html)

### Inferences
- Lugha already runs tests on virtual time, so std.sim mainly needs one addition: a *per-node* wall-clock view, `Clock.now()` = virtual monotonic time plus a node offset that drifts or jumps, as in TigerBeetle. Monotonic time must stay monotonic per node.
- Timer firing should be one global event queue ordered by (time, sequence number) so ties break deterministically. Jitter on timer firing ("randomizes event times", FDB) is a useful knob.

### Gaps
- I did not confirm TigerBeetle's current time-simulation file path or its offset-model names this session.

## How is scheduling made deterministic? How are multiple nodes run in one process and crashed or restarted?

### Takeaway
All of them run single-threaded, with a seeded choice among runnable tasks. Each node is a set of actors/tasks plus its own simulated resources. A crash throws away the node's in-memory state, plus its volatile disk and in-flight I/O, and a restart re-runs its init against the surviving durable state. Approaches differ in how much code must be written against the abstraction:
- FDB, TigerBeetle, Dropbox and sled write the system against it from the start;
- madsim and turmoil replace the async runtime;
- Polar Signals and Antithesis force determinism from below.

### Cited Findings
- **FDB:**
  - "All database code is deterministic; accordingly multithreaded concurrency is avoided (instead, one database node is deployed per core)."
  - Flow is an actor model "scheduled by the Flow runtime library". The simulator spawns many FDB servers in one process.
  - Workloads (also written in Flow) include fault injection, mock applications, configuration changes and direct calls.
  - Fault injection covers "machine, rack, and data-center level fail-stop failures and reboots".
  - Source: [FDB paper §4](https://www.foundationdb.org/files/fdb-paper.pdf)
- FDB covers machines "coming back from the dead" and datacenter-level failures. — [FDB testing docs](https://apple.github.io/foundationdb/testing.html)
- **FDB BUGGIFY:**
  - "At many places in its code-base, the simulation is given the opportunity to inject some unusual (but not contract-breaking) behavior", e.g. returning an error from an operation that usually succeeds, injecting a delay, or choosing an unusual tuning-parameter value.
  - Swarm testing: each run uses "a random cluster size and configuration, random workloads, random fault injection parameters, random tuning parameters, and enables and disables a different random subset of buggification points."
  - Coverage macros (`TEST(buffer.is_full())`) count how many runs reached a condition.
  - Source: [FDB paper §4](https://www.foundationdb.org/files/fdb-paper.pdf)
- **TigerBeetle:** "all non-deterministic parts of the system are stubbed out. This includes the clock, network, and disk operations." Real replica code runs as a whole cluster with network, storage and process faults. — [VOPR doc](https://github.com/tigerbeetle/tigerbeetle/blob/main/docs/internals/vopr.md); [safety docs](https://docs.tigerbeetle.com/concepts/safety/)
- TigerBeetle's storage `reset()` on crash cancels pending reads and drops pending writes. — [storage.zig](https://raw.githubusercontent.com/tigerbeetle/tigerbeetle/main/src/testing/storage.zig)
- **Dropbox:**
  - Nucleus runs almost entirely on one control thread, with I/O and hashing offloaded, so tests can serialize the whole system.
  - Trinity is a custom Rust Future executor that alternates between its own actions and polling Nucleus.
  - Rust's random `HashMap` hashing was replaced with a deterministic hasher.
  - The commit hash is treated as a test input.
  - Source: [Dropbox 2020](https://dropbox.tech/infrastructure/-testing-our-new-sync-engine)
- **Dropbox CanopyCheck:** the planner is a pure function. It shuffles batches of operations to check that order doesn't matter, and does no real I/O. Failing inputs are minimized QuickCheck-style. — [Dropbox 2020](https://dropbox.tech/infrastructure/-testing-our-new-sync-engine)
- **turmoil:** "multiple concurrent hosts within a single thread", with crashes injectable. — [turmoil README](https://github.com/tokio-rs/turmoil)
- turmoil's `Sim` has `client`/`host` registration, plus `crash(host)` and `bounce(host)`, where bounce restarts the host's software. [prior knowledge, not re-fetched]
- **madsim:**
  - A tokio-like runtime enabled with `RUSTFLAGS="--cfg madsim"`. Projects swap in madsim-tokio and the other patched crates.
  - `[patch.crates-io]` forks quanta, getrandom, tokio-retry, tokio-postgres and tokio-stream, which behave identically in normal builds.
  - RisingWave uses madsim for deterministic testing.
  - Source: [madsim README](https://github.com/madsim-rs/madsim)
- **S2:** aimed for single-threaded execution, and confirmed that work ran on the main thread and that all traffic went over the simulated network. Tokio's internal RNG (for example for `select!`) can be seeded. — [S2 blog](https://s2.dev/blog/dst)
- **Polar Signals:**
  - GOMAXPROCS=1 isn't enough ("no limit to the number of threads that can be blocked in system calls").
  - Compiling to WASM (wasip1) forces one OS thread and disables non-cooperative preemption.
  - The Go runtime's scheduler randomization (as in race builds) is seeded from `GORANDSEED`; that patch is "less than 10 lines of code".
  - Source: [Polar Signals 2024-05-28](https://www.polarsignals.com/blog/posts/2024/05/28/mostly-dst-in-go)
- **Resonate:**
  - A seeded linear-congruential PRNG decides "which function runs at each step", the network faults, and when workers fail.
  - A default run has 3 simulated workers and 1 simulated server, and workers drop out and come back.
  - Each run is 10,000 steps.
  - Source: [Resonate docs](https://docs.resonatehq.io/evaluate/how-resonate-is-tested)
- **Shadow:** one thread per virtual host, no more parallel threads than cores, work stealing, and CPU pinning. Managed processes block while Shadow handles their syscalls. — [Shadow design doc](https://shadow.github.io/docs/guide/design_2x.html)
- **Antithesis (WarpStream):** "a bespoke hypervisor that deterministically simulates an entire set of Docker containers". It randomizes thread execution and snapshots state at rare behaviors, so it can branch from there. — [WarpStream 2024](https://www.warpstream.com/blog/deterministic-simulation-testing-for-our-entire-saas)

### Inferences
- Lugha's seeded single-threaded scheduler is already the FDB, TigerBeetle and Dropbox model. What remains is a *node* abstraction: a group of tasks plus its own capability instances (Net endpoint, Dir root, Clock offset, Entropy stream). The simulator can then kill the group (cancel all its tasks and drop volatile state) and restart its entry function with the same durable Dir.
- Lugha's structured scopes could give a natural "node = a scope" boundary for kill and restart.
- A BUGGIFY-style hook (`sim.maybe()` that is false outside simulation) and swarm randomization of parameters per seed are high-value and cheap.
- Seeding the hash maps, or making iteration order deterministic, matters. Both Dropbox and S2 hit randomized hashing.

### Gaps
- FDB's exact reboot mechanics (actor cancellation, recovering from AsyncFileNonDurable) were not fetched.

## How do they handle code that escapes the simulation, and how do they detect nondeterminism?

### Takeaway
Library-level systems either forbid escapes (FDB avoids dependencies, and its first-party code not written in Flow can't be tested) or patch them: madsim and S2 override libc symbols (`getrandom`, `getentropy`, `clock_gettime`) and fork crates. Whole-process approaches (Shadow, WASM, Antithesis) catch escapes by construction. Nondeterminism is detected the same way almost everywhere: run the same seed twice and compare logs or traces (S2, Resonate, Dropbox Trinity, madsim's check). Lugha's capability design, where all effects go through interfaces, removes most escape routes. Extern C and threads are the remaining holes.

### Cited Findings
- **FDB limitations:** simulation can't "reliably detect performance issues". It can't test "third-party libraries or dependencies, or even first-party code not implemented in Flow". So "we have largely avoided taking dependencies on external systems." — [FDB paper §4](https://www.foundationdb.org/files/fdb-paper.pdf)
- **S2's mad-turmoil:**
  - Overrides `getrandom`, `getentropy` and (on macOS) `CCRandomGenerateBytes`, drawing from the seeded RNG.
  - Overrides `clock_gettime`.
  - Remaining nondeterminism: time and randomness inside dependencies, and Rust's randomized `HashMap`.
  - A CI "meta test" reruns the same seed and compares `TRACE`-level logs; runs now match "down to the last bytes on the wire".
  - Source: [S2 blog 2025-04-02](https://s2.dev/blog/dst)
- **madsim:** patches getrandom and quanta and forks client libraries. — [madsim README](https://github.com/madsim-rs/madsim)
- madsim has a `check_determinism` mode that runs a test twice and panics on divergence, by comparing the RNG call sequence. It also intercepts libc time and random calls. [prior knowledge, not re-fetched; docs.rs/madsim]
- **Resonate:** "CI runs each seed twice and diffs the logs. Same seed, different output is a failing run." — [Resonate docs](https://docs.resonatehq.io/evaluate/how-resonate-is-tested)
- **Dropbox Trinity:** reruns with the same seed to check its own determinism. — [Dropbox 2020](https://dropbox.tech/infrastructure/-testing-our-new-sync-engine)
- **Polar Signals:** runs with the same seed are "occasionally not deterministic", for reasons not investigated (hence "Mostly"). Hermit was considered but discarded because it is no longer actively developed. — [Polar Signals 2024-05-28](https://www.polarsignals.com/blog/posts/2024/05/28/mostly-dst-in-go)
- **Shadow:**
  - Interposes libc via `LD_PRELOAD` and traps the rest (static binaries, raw `syscall` instructions) with seccomp.
  - `getrandom()` and `/dev/*random` reads come from a seeded PRNG.
  - Source: [Shadow design doc](https://shadow.github.io/docs/guide/design_2x.html)
- **TigerBeetle:** a failure reproduces from the seed and the Git commit. — [VOPR doc](https://github.com/tigerbeetle/tigerbeetle/blob/main/docs/internals/vopr.md)
- **Dropbox:** a failure also needs the commit hash as an input. — [Dropbox 2020](https://dropbox.tech/infrastructure/-testing-our-new-sync-engine)
- **Jepsen/Elle as contrast** [prior knowledge, not re-fetched]:
  - Jepsen runs real binaries on real (or containerized) nodes. It injects faults with iptables, process kills, clock tools (libfaketime, clock bumps) and the `lazyfs` filesystem, which loses unsynced writes.
  - Elle (Kingsbury & Alvaro, VLDB 2020, arXiv 2003.10554) checks recorded histories for isolation anomalies by finding cycles in the dependency graph.
  - Failures are not reproducible by seed, but the testing is black-box and needs no code changes.

### Inferences
- In Lugha, `Entropy`, `Clock`, `Net` and `Dir` as capabilities mean std.sim can enforce "no escape" by type. A program receives only simulated capabilities and has no ambient way to reach the real OS. The holes are extern C (the `ffi` permission) and anything the runtime does on its own: hash seeds, worker threads, allocator addresses that leak into ordering. std.sim should probably refuse or flag extern calls during simulation, and force `LUGHA_WORKERS=1`-style execution.
- A built-in "run seed twice, compare trace hash" mode is standard practice and cheap: hash every scheduler decision and every simulated I/O event.

### Gaps
- I did not confirm the exact current API of madsim's determinism check.

## Reported results: bugs found, speedups, runs per day

### Takeaway
Results are strong but rarely given as bug counts. Speedups range from about 10x (FDB) to "1000x" (TigerBeetle) to roughly 47x (WarpStream on Antithesis). Scale ranges from 24/7 on 1024 cores (TigerBeetle) and tens of millions of runs a night (Dropbox) to a run every 20 minutes (Resonate).

### Cited Findings
- **FDB:** simulations run at "about a 10-1 factor of real-to-simulated time"; "tens of thousands of simulations" run nightly; and an estimated "roughly one trillion CPU-hours" of simulation in total. — [FDB testing docs](https://apple.github.io/foundationdb/testing.html)
- FDB: "every bug found this way can be reproduced, diagnosed, and fixed"; developers "burst" the amount of testing before major releases. — [FDB paper §4](https://www.foundationdb.org/files/fdb-paper.pdf)
- **TigerBeetle:** the VOPR runs "at 1000x speed", "24/7 on 1024 cores". — [TigerBeetle safety docs](https://docs.tigerbeetle.com/concepts/safety/)
- TigerBeetle: "One minute of VOPR time is equivalent to days of real-world testing." — [VOPR doc](https://github.com/tigerbeetle/tigerbeetle/blob/main/docs/internals/vopr.md)
- **Dropbox:** "Every night we run tens of millions of randomized test runs."
  - The native-filesystem mode is about 10x slower than the mocked one.
  - Heirloom, which runs against a real server, is about 100x slower.
  - CanopyCheck found a directory cycle (Archives/Drafts/January) arising from a local move combined with a remote move.
  - Source: [Dropbox 2020](https://dropbox.tech/infrastructure/-testing-our-new-sync-engine)
- **WarpStream (Antithesis):**
  - 6 wall-clock hours covered about 280 application hours, and new behaviors stopped appearing at about 160 application hours.
  - It found a data race in a metrics library within the first 233 seconds; the race had been present since the project's first month.
  - It found a rare data-loss bug in speculative S3 flush retries, which occurred "roughly once per wall clock hour" under Antithesis.
  - Source: [WarpStream 2024-03-12](https://www.warpstream.com/blog/deterministic-simulation-testing-for-our-entire-saas)
- **Polar Signals:** found 3 data-loss bugs and 2 data-duplication bugs (PRs #864, #866, #871, #874). — [Polar Signals 2024-05-28](https://www.polarsignals.com/blog/posts/2024/05/28/mostly-dst-in-go)
- **S2:** 17 notable bugs so far, including subtleties of external APIs and internal protocols, and plain deadlocks. — [S2 blog 2025-04-02](https://s2.dev/blog/dst)
- **Resonate:** runs every 20 minutes on Ubuntu, Windows and macOS with Node 18/20/22. A failure automatically files an issue with the seed, the commit and the repro command (e.g. issue #414). No bug count is given. — [Resonate docs](https://docs.resonatehq.io/evaluate/how-resonate-is-tested)

### Inferences
- Speedup depends on idle time. Lugha's virtual-time tests already capture the main win (skipping sleeps and timeouts). Throughput then comes from running many seeds in parallel processes, which is embarrassingly parallel (FDB).
- Reproducibility needs the seed **plus the compiler and program version**: commit hashes in TigerBeetle and Dropbox. For Lugha, that means the lughac version plus a source hash.

### Gaps
- Primary sources did not give a bug count for FDB, TigerBeetle or RisingWave/madsim.
- I did not fetch RisingWave's own posts on madsim, the Will Wilson Strange Loop 2014 talk, or TigerBeetle's "simulation testing for liveness" post. Their details are absent here.
- Resonate's journal post (blog.resonatehq.io now redirects to journal.resonatehq.io) was not fetched; the docs page was used instead.
