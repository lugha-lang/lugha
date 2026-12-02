# Exploration strategies for deterministic simulation and randomized concurrency testing

Context: a simulator in a language's standard library where every nondeterministic choice (scheduling, faults, random numbers) comes from one seeded stream. Question: what makes each seeded run find more bugs than "pick a new seed, choose uniformly at every step"?

Note on sourcing: about 20 tool calls. Several primary PDFs (PCT ASPLOS 2010, RFF ASPLOS 2024, POS CAV 2018) could not be read as text (binary dump, 403 or slides only); claims taken from them rest on abstracts and author pages. Points I could not verify this session are in Inferences (labelled "background knowledge") or Gaps, never in Cited Findings.

## 1. BUGGIFY (FoundationDB): fault-injection points in the code

### Takeaway
BUGGIFY is a macro placed in production code. It is true only in simulation. Each site is switched on or off once per run, and a site that is on fires 25% of the time by default. So each run tests a random subset of the fault sites, which is swarm testing applied to faults placed in the code. It is cheap to build (a per-site flag drawn from the seeded stream on first use). Its strength comes from developers placing sites at the right spots, not from a guarantee.

### Cited Findings
- `BUGGIFY` only evaluates to true in simulation; that guarantee is what lets the test code ship in the production binary. — [transactional.blog, "Deterministic Simulation Testing: BUGGIFY"](https://transactional.blog/simulation/buggify)
- The first time a site is evaluated, it is enabled or disabled for the whole simulation run; an enabled site fires with 25% probability per evaluation. 25% was picked arbitrarily as "frequent but not too frequent." `BUGGIFY_WITH_PROB(p)` sets a site's own probability (e.g. 0.001). — [transactional.blog](https://transactional.blog/simulation/buggify)
- Each site is a potential fault type, and each run injects only a random subset, so the system can still make progress. — [transactional.blog](https://transactional.blog/simulation/buggify)
- Uses: make code do minimal work (query only a minimal quorum of coordinators); force rare error paths (`|| BUGGIFY_WITH_PROB(0.01)` on an error condition); add or lengthen delays to emphasise concurrency (`delay()` itself carries a low-chance BUGGIFY); randomize tuning knobs (748 knobs at the time of writing), per instance or per object. — [transactional.blog](https://transactional.blog/simulation/buggify)
- "Damage control": after 300 simulated seconds FoundationDB calls `g_simulator.speedUpSimulation`, and disruptive sites use tiny probabilities (`BUGGIFY_WITH_PROB(0.0001)`), so the late part of a run moves toward recovery. This is a built-in liveness phase. — [transactional.blog](https://transactional.blog/simulation/buggify)
- Rationale: for higher-level systems, random low-level faults alone give a "poor ratio of testing time to coverage"; the author calls BUGGIFY "the main tool that differentiates FDB's simulation testing from other black box solutions." No numbers given. — [transactional.blog](https://transactional.blog/simulation/buggify)
- FoundationDB's client-side BUGGIFY has two knobs, `client_buggify_section_activated_probability` and `client_buggify_section_fired_probability`, both 0–100 and both 25 by default; it is off by default and turned on with the `buggify_enable` network option. — [FoundationDB docs, client testing](https://apple.github.io/foundationdb/client-testing.html)
- Rust ports copy the two-phase model: moonpool-sim (25% fire, activation configurable per simulation); circus_simulation fires at 5% by default (the "5%" figure sometimes quoted is from that crate, not FoundationDB); madsim documents 25%. — [search summary of moonpool-sim/circus_simulation/madsim docs](https://docs.rs/moonpool-sim/0.4.0/src/moonpool_sim/chaos/buggify.rs.html), [circus_simulation](https://docs.rs/crate/circus_simulation/latest/source/src/buggify.rs)

### Inferences
- In a single seeded stream, "enabled on first evaluation" means the on/off draw happens at a point that depends on the schedule. That is still deterministic for a given seed, but changing the code reshuffles which sites are on for a given seed. Drawing all site flags up front (per site ID, from a sub-stream keyed by site) keeps seeds more stable across edits.
- A standard-library version needs: a site identity (source location is enough), a per-run enabled set, a per-site probability, and a guarantee that it is a no-op outside simulation.

### Gaps
- No published numbers on how many FoundationDB bugs BUGGIFY found compared with plain fault injection.
- Did not check the FoundationDB server source for the server-side activation probability (the 25% activation figure is confirmed only for the client knobs).

## 2. Swarm testing (Groce, Zhang, Eide, Chen, Regehr, ISSTA 2012)

### Takeaway
Instead of one "all features on" configuration, each run picks a random subset of features (API calls, fault types) and leaves the rest out. Evidence: 42% more distinct compiler crashes in a week (104 vs 73) with Csmith. It is a heuristic with no guarantee. It costs almost nothing to build: one random bitmask per seed.

### Cited Findings
- Definition: a test configuration is a set of features; swarm testing uses a large "swarm" of randomly generated configurations, each omitting some features, with equal resources. — [Groce et al., Swarm Testing, ISSTA 2012](https://users.cs.utah.edu/~regehr/papers/swarm12.pdf)
- Two mechanisms explain why leaving features out helps. (1) Some features actively suppress behaviours (e.g. "pop" calls stop a stack from reaching its overflow logic). (2) Features compete for space within one test, which limits how deep the test can go into the logic of any one feature. — [Swarm Testing](https://users.cs.utah.edu/~regehr/papers/swarm12.pdf)
- Stack example: with push and pop equally likely, about 1 in 370,000 tests triggers a 32-element overflow bug; with swarm (a third of tests push-only), about 1 in 16. — [Swarm Testing, Fig. 1](https://users.cs.utah.edu/~regehr/papers/swarm12.pdf)
- Csmith on production C compilers: in one week the swarm machine found 104 distinct crash causes and the default (all features, heavily tuned) machine found 73, which is over 40% more. — [Swarm Testing](https://users.cs.utah.edu/~regehr/papers/swarm12.pdf)
- Also cited as cutting the human effort of tuning a random tester. — [Swarm Testing](https://users.cs.utah.edu/~regehr/papers/swarm12.pdf)
- TigerBeetle cites swarm testing as an inspiration for its simulator work. — [TigerBeetle, Simulation Testing for Liveness](https://tigerbeetle.com/blog/2023-07-06-simulation-testing-for-liveness/). A third-party write-up describes VOPR as having a "swarm" option profile aimed at broad fault combinations, as opposed to a "lite" profile, and VOPR prints the full option set (fault probabilities, delays, partition probabilities) derived from a seed. — [marionette "tigerbeetle lessons" (third party)](https://sb2bg.github.io/marionette/tigerbeetle-lessons/); [TigerBeetle docs: VOPR](https://docs.tigerbeetle.com/about/vopr)

### Inferences
- For a seeded simulator: draw the "swarm config" first from the seed (which fault kinds are on, each one's rate, which task-spawn or API features are on, BUGGIFY sites on/off). Then run the workload. Printing the derived config makes a failing seed readable.
- Swarm testing and BUGGIFY's per-run activation are the same idea, applied to generator features and to fault sites respectively.

### Gaps
- I did not read the paper's later sections, which cover the YAFFS2 and other case studies and the coverage numbers. The usual 50% omission probability per feature is background knowledge and was not verified in the pages I read.
- No source gives TigerBeetle's exact swarm probability formulas (they live in `src/vopr.zig` / `src/testing/`).

## 3. PCT and follow-ups (PPCT, POS, RFF): scheduling with guarantees on bug depth

### Takeaway
PCT is the one technique here with a proven guarantee. For a program with n threads and k steps, one run finds a bug of depth d with probability at least 1/(n·k^(d−1)). Here d is the smallest number of ordering constraints that exposes the bug, so for small d this is far better than uniform random scheduling. It works best on a scheduler that runs one task at a time, which a seeded single-threaded simulator is. It is cheap to build: priorities plus d−1 change points. POS improves on PCT by not wasting runs on schedules that differ only in the order of independent steps. RFF, a greybox fuzzer, beats both in experiments but has no guarantee.

### Cited Findings
- PCT guarantee: for a program with n threads that executes k steps, each run finds a bug of depth d with probability at least 1/(n·k^(d−1)). Depth = the minimum number of scheduling constraints required to expose the bug. The authors hypothesise that common bugs (ordering errors, atomicity violations, deadlocks) have small depth. PCT found known and unknown bugs in production-scale programs. — [Burckhardt, Kothari, Musuvathi, Nagarakatte, "A Randomized Scheduler with Probabilistic Guarantees of Finding Bugs", ASPLOS 2010 (MSR page)](https://www.microsoft.com/en-us/research/publication/a-randomized-scheduler-with-probabilistic-guarantees-of-finding-bugs/)
- AWS shuttle ships `PctScheduler::new(max_depth, max_iterations)` and `check_pct(f, iterations, depth)`, alongside `RandomScheduler`, `UrwRandomScheduler` (uniform random walk), `DfsScheduler` (exhaustive), `RoundRobinScheduler`, `ReplayScheduler` (replays a schedule serialized as a string), and `UncontrolledNondeterminismCheckScheduler` (replays each schedule once and checks the runnable set matches at each step). `SHUTTLE_RANDOM_SEED` fixes the seed. — [shuttle scheduler docs](https://docs.rs/shuttle/latest/shuttle/scheduler/index.html); [check_pct](https://docs.rs/shuttle/latest/shuttle/fn.check_pct.html); [pct.rs source](https://docs.rs/crate/shuttle/latest/source/src/scheduler/pct.rs)
- shuttle's nondeterminism check comes with an explicit caveat: passing it gives no guarantee that the program has no uncontrolled nondeterminism. — [shuttle scheduler docs](https://docs.rs/shuttle/latest/shuttle/scheduler/index.html)
- POS ("Partial Order Aware Concurrency Sampling", Yuan, Yang, Gu, CAV 2018): a priority-based scheduler that reassigns priorities as it runs, so that it samples partial orders rather than raw interleavings. PCT wastes effort on schedules that are equivalent under partial order; POS claims a better probabilistic guarantee than prior sampling approaches (it also improves on RAPOS), and found bugs in real programs including Firefox's SpiderMonkey. Morpheus applies POS to Erlang distributed systems. — [POS paper PDF](https://www.cs.columbia.edu/~junfeng/papers/pos-cav18.pdf); [Springer](https://link.springer.com/chapter/10.1007/978-3-319-96142-2_20)
- RFF ("Greybox Fuzzing for Concurrency Testing", Wolff, Zheng, Duck, Mathur, Roychoudhury, ASPLOS 2024): a biased random search that uses the reads-from relation (which write each read observes) as the notion of "new behaviour", to prune and steer the search over interleavings. It is reported as significantly more efficient at finding bugs per schedule than other state-of-the-art tools. It "consistently finds bugs in more programs than any other approach" and typically in fewer schedules. POS and the GenMC model checker are among the baselines, and the artifact includes PCT and Q-learning implementations. — [author page](https://www.comp.nus.edu.sg/~umathur/publications/2024-asplos-wolff-rff-greybox-concurrency-fuzzing/); [artifact](https://github.com/dylanjwolff/RFF)
- Distributed-systems relative: "Effective Concurrency Testing for Distributed Systems" (ASPLOS 2020) adapts PCT-style ideas to message-passing systems. — [ASPLOS 2020 abstract](https://asplos.hosting2.acm.org/wp/wp-content/uploads/2020/abstracts/paper_12_0.html)

### Inferences
- Background knowledge (not verified in fetched text this session): PCT gives each task a random distinct initial priority, always runs the highest-priority runnable task, and picks d−1 random "change points" among the k steps. At the i-th change point it lowers the running task's priority to i (below all initial ones). The bound needs k (or an estimate of it) in advance; implementations such as shuttle estimate it from previous iterations.
- For a single-threaded seeded scheduler PCT fits directly. The seed picks the priorities and change points, and the scheduler is a priority queue instead of a uniform choice. "Steps" should be scheduling points (yields, channel operations, waits), not instructions.
- The PCT bound counts threads and steps, and for message-passing actors the "depth" usually means message orderings. The ASPLOS 2020 adaptation and POS target exactly this.
- PCT is unfair: a low-priority task can starve. Liveness checks therefore need a fair phase (see Coyote below).

### Gaps
- Could not read the PCT PDF (only a slide deck was retrievable) to confirm the exact algorithm and empirical numbers. PPCT (the parallel extension, Nagarakatte et al., PLDI 2012) was not researched this session.
- No exact RFF vs PCT/POS numbers retrieved (the paper PDF returned 403).

## 4. Coverage- and feedback-guided exploration (Antithesis, Mallory, Coyote, loom)

### Takeaway
Guidance means keeping states or prefixes that produced something new (coverage, rare logs, satisfied "sometimes" assertions, new happens-before patterns) and exploring more from them. The best published evidence is from greybox fuzzers: Mallory explores 54% more states than Jepsen, and RFF finds more bugs per schedule. Antithesis does this commercially, by snapshotting and branching, but has not published numbers. Coyote's practical answer is a portfolio of fair and unfair schedulers. loom is exhaustive (with partial-order reduction and an optional preemption bound) and is only practical for small models. Guidance costs far more to build than PCT or swarm: it needs a feedback signal, a corpus, and the ability to branch from a prefix.

### Cited Findings
- Antithesis: when the system sees rare or interesting behaviour it saves a copy of the state and explores many possible futures from that point; paths that increase code coverage or produce rare log messages are explored more intensely; branching happens "many thousands of times in each test run"; the environment is fully deterministic, so any state can be reached again. — [Antithesis GitHub org overview](https://github.com/antithesishq); [Antithesis blog: deterministic hypervisor](https://antithesis.com/blog/deterministic_hypervisor/)
- Antithesis assertions "provide hints to our platform about which states should be explored"; a "sometimes" assertion checks that something is true at least once, is listed as failing until a passing encounter, and is used for reachability and test quality, typically in rare or tricky code. — [Antithesis docs: assertions](https://antithesis.com/docs/properties_assertions/assertions/); [sometimes assertions](https://antithesis.com/docs/best_practices/sometimes_assertions/)
- moonpool (an open-source Rust reimplementation inspired by FoundationDB and Antithesis) describes its explorer as snapshotting the simulation and branching when a sometimes assertion is first satisfied. This describes moonpool, not Antithesis. — [moonpool book: Invariants vs Discovery vs Guidance](https://pierrez.github.io/moonpool/part3-building/13-assertion-concepts.html)
- Mallory (Meng, Pîrlea, Roychoudhury, Sergey, CCS 2023): builds Lamport timelines of the system's behaviour, abstracts them into happens-before summaries used as feedback, and learns a fault-injection policy with Q-learning. Against Jepsen it explored 54.27% more distinct states in 24 h, was 2.24× faster, and found bugs 1.87× faster. It found 22 zero-day bugs (18 confirmed) and got 6 CVEs (Braft, Dqlite, Redis). — [arXiv 2305.02601](https://arxiv.org/abs/2305.02601)
- Coyote: the recommended `portfolio` strategy combines fair random, `prioritization` (a PCT-style priority scheduler, unfair, good for safety bugs) and `fair-prioritization` (prioritization for a prefix of each run, then fair random). — [Coyote: Find liveness bugs effectively](https://microsoft.github.io/coyote/how-to/liveness-checking)
- loom: by default checks all interleavings under the C11 memory model, using "equivalent execution elimination" (from CDSChecker) to skip executions that can't change the outcome. `LOOM_MAX_PREEMPTIONS` bounds forced switches; "in practice, setting the thread pre-emption bound to 2 or 3 is enough to catch most bugs". Costs: exponential in thread count (a `MAX_THREADS` cap), slow (use `--release`), not fair (spin loops need `yield_now`), and it only sees operations made through loom's types. It has checkpoint files to replay a failing permutation. — [loom docs](https://docs.rs/loom/latest/loom/)

### Inferences
- With one seeded stream, "branching from a state" can be done without snapshots: replay the recorded choice prefix (deterministic), then draw fresh choices. This is what makes coverage guidance affordable in a library, because re-execution replaces a snapshotting hypervisor. The cost is re-running the prefix each time.
- Cheap feedback signals for a language runtime: the set of "sometimes" assertions hit, the set of (task, channel op) pairs or reads-from pairs seen, the BUGGIFY sites that fired, and distinct sequences of panic or error codes.
- Exhaustive bounded search (loom/DFS) fits unit-sized concurrency tests. Random, PCT and swarm fit whole-system simulations.

### Gaps
- Antithesis has not published how its guidance works or quantitative evidence. All available material is high level or marketing.
- Did not reach Coyote's own strategy reference page (it returned 404) to confirm Q-learning or other strategies. P/P# testing was not researched separately (Coyote is the successor of P#).

## 5. Choice-log approaches: record the decisions, mutate or branch from a prefix

### Takeaway
Treat a run as the sequence of choices it consumed, not as a seed. Then a failing run can be replayed exactly, mutated, branched from a prefix, and shrunk, all with the same machinery. Hypothesis is the main example, with a published paper (ECOOP 2020). The simulator needs to log each choice (value plus bound), and a "replay this log, then continue from the seed" mode.

### Cited Findings
- Hypothesis bases all generation on "a single unified intermediate representation". A strategy is a function from that representation to a value, and "In order to shrink outputs it almost always suffices to shrink inputs", so composed or mapped generators shrink without inverse functions. — [Hypothesis: compositional shrinking](https://hypothesis.works/articles/compositional-shrinking/)
- MacIver & Donaldson, "Test-Case Reduction via Test-Case Generation: Insights from the Hypothesis Reducer" (ECOOP 2020): internal reduction applies reduction to the random choices made during generation. It treats a generator as a parser of choice sequences and defines reduction as an ordering over choice sequences. It was evaluated against C-Reduce and delta debugging on Python formatting, C compilers and SymPy. — [LIPIcs ECOOP 2020](https://drops.dagstuhl.de/entities/document/10.4230/LIPIcs.ECOOP.2020.13); [PDF](https://www.doc.ic.ac.uk/~afd/papers/2020/ECOOP_Hypothesis.pdf)
- shuttle serialises a failing schedule to a string for `ReplayScheduler`/`replay`; loom writes checkpoint files of the execution path. — [shuttle](https://docs.rs/shuttle/latest/shuttle/scheduler/index.html); [loom](https://docs.rs/loom/latest/loom/)
- TigerBeetle reproduces failures with seed plus git commit. The simulator is deterministic given those, with clock, network and disk stubbed. — [TigerBeetle VOPR internals](https://github.com/tigerbeetle/tigerbeetle/blob/main/docs/internals/vopr.md)

### Inferences
- A seed alone is fragile. Any code change that adds a draw shifts every later choice, so an old failing seed stops reproducing. A choice log (each entry: kind such as schedule, fault or rand, the bound, and the value) survives better and is what shrinking works on. Keeping the seed as the compact name of a run and the log as the artifact of a failure gets both.
- Sub-streams per choice kind (scheduler, faults, user randomness), each derived from the master seed, reduce the coupling where one kind's draws shift another's.

### Gaps
- I found no TigerBeetle source on prefix-branching or choice-log mutation.

## 6. Shrinking and minimising failing runs

### Takeaway
Shrinking the choice sequence (Hypothesis) is the general method, and it carries over to schedules: a choice log with fewer preemptions, fewer faults or smaller values that still fails is a simpler failure. Delta debugging is the older baseline. Among concurrency tools I found replay but no published schedule shrinking for shuttle or Coyote, and no public account of how TigerBeetle or FoundationDB minimise failing seeds.

### Cited Findings
- Hypothesis's internal reduction (ordering over choice sequences) was compared with C-Reduce and delta debugging. — [ECOOP 2020](https://drops.dagstuhl.de/entities/document/10.4230/LIPIcs.ECOOP.2020.13)
- Shrinking the inputs (choices) shrinks outputs for any generator built on the shared representation. — [Hypothesis: compositional shrinking](https://hypothesis.works/articles/compositional-shrinking/)
- loom's preemption bound has a minimising effect: it finds counterexamples with few preemptions first. — [loom docs](https://docs.rs/loom/latest/loom/)

### Inferences
- Shrink passes that make sense for a simulator's choice log: delete a fault injection; replace a scheduling choice with the "default" one (e.g. index 0, run the current task); lower numeric random values; shorten the workload. After each edit, replay with "past the end of the log, take the default choice" and keep the edit if the same failure (same assertion and location) reproduces.
- A PCT-style log is naturally small: d−1 change points plus initial priorities. Shrinking can lower d or move change points.

### Gaps
- No source found on schedule shrinking in shuttle (only replay was found) or in Coyote.
- No public source found on FoundationDB's or TigerBeetle's practice for reducing failing seeds.

## 7. Liveness in simulation, and "sometimes" assertions

### Takeaway
Simulation can check liveness only with bounds. The common recipe: inject faults first, then switch to a phase where faults stop or become permanent but bounded, and require progress within a step or time budget. Use a fair scheduler in that phase, because PCT-style schedulers starve tasks. "Sometimes" assertions make reachability a pass/fail property, and can steer exploration.

### Cited Findings
- TigerBeetle liveness mode: start in safety mode with random faults. Then pick a quorum as the "core", keep it fully available (restart down core replicas, heal partitions among them), and make failures involving non-core replicas permanent. The core must then process all transactions within a while. Found a livelock from a permanent asymmetric partition and a "repair resonance" where repair requests always went to the wrong peer. Safety mode's temporary faults missed both. — [TigerBeetle, Simulation Testing for Liveness](https://tigerbeetle.com/blog/2023-07-06-simulation-testing-for-liveness/)
- FoundationDB's analogue is to speed up the simulation after 300 simulated seconds and cut disruptive BUGGIFY sites to tiny probabilities so the system can recover. — [transactional.blog](https://transactional.blog/simulation/buggify)
- Coyote: monitors have hot, warm and cold states. A run must not end in a hot state, and must not stay hot forever. Temperature rises on hot and resets on cold. With `--max-steps N`, fair runs go up to 10N steps, and staying hot for more than 5N steps is flagged as a liveness bug. Unfair runs stop at N. Unfair `prioritization` is for safety only. Coyote also has lasso-detection heuristics (FMCAD 2017). — [Coyote liveness checking](https://microsoft.github.io/coyote/how-to/liveness-checking)
- Antithesis "sometimes" assertions: must be satisfied at least once, count as failing until then, and serve as guidance for exploration. — [Antithesis docs](https://antithesis.com/docs/properties_assertions/assertions/)

### Inferences
- For a standard-library simulator: a two-phase run (chaos, then heal with a fair scheduler and a progress deadline in virtual time) is cheap and catches stuck states that safety-only runs miss. A deadlock detector that reports when every task waits is the zero-cost base case.
- `sometimes(cond, "name")` gathered across many seeds gives a coverage report ("never reached: leader-change-during-commit"). That shows when the swarm or fault configuration needs tuning, even without guidance.

### Gaps
- TigerBeetle's exact timeout values and how it picks the moment to switch modes were not found.

## Cost/benefit summary (synthesis, drawn from the findings above)

| Technique | Guarantee? | Build cost in a seeded simulator | Evidence |
|---|---|---|---|
| Swarm (per-seed feature/fault subsets) | Heuristic | Very low (a bitmask from the seed) | +42% compiler crashes (Csmith) |
| BUGGIFY sites | Heuristic | Low (site ID, per-run enable flag, probability) | Qualitative (FoundationDB) |
| PCT | Yes: ≥ 1/(n·k^(d−1)) per run | Low (priorities, d−1 change points) | ASPLOS 2010; shipped in shuttle and Coyote |
| POS | Yes (improved bound, CAV 2018) | Low to moderate | SpiderMonkey bugs |
| Choice log + replay | n/a (enables the others) | Moderate (log every draw with its bound) | Hypothesis, shuttle, loom |
| Choice-sequence shrinking | n/a | Moderate (replay with defaults + passes) | ECOOP 2020 |
| Coverage/feedback guidance (RFF, Mallory, Antithesis-style) | Heuristic | High (feedback signal, corpus, prefix branching) | Mallory +54% states vs Jepsen; RFF more bugs/schedule |
| Exhaustive DPOR / bounded (loom, DFS) | Complete within bound | High runtime; small models only | loom: bound 2–3 catches most bugs (docs claim) |
| Liveness phase + "sometimes" | Bounded check | Low to moderate | TigerBeetle found 2 livelocks safety mode missed |
