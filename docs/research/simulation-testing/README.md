# Deterministic simulation testing: research before the design

Status: parked by the user on 2026-12-02, to pick up later. Nothing here is decided: it isn't in the v18 Draft, so the first step is a decision (DECISIONS.md, `open`) and then PRPs, one per step below.

The idea: run several "machines" of a real Lugha program in one test process, on a simulated network, disk and clock, with one seed deciding every choice that could vary (which task runs, every random number, every dropped packet, every crash). A failure prints its seed and replays exactly. FoundationDB and TigerBeetle test this way; Antithesis sells it as a hosted service. Lugha is unusually well placed for it, because every effect already goes through a capability interface (`Net`, `Dir`/`File`, `Clock`, `Entropy`), so a program needs no changes to run under simulation.

## What is in this folder

- `README.md` (this file): where the conversation landed, what Lugha has and lacks today, the plan, and the open questions.
- `report.md`: the full research report: Antithesis in depth; how FoundationDB, TigerBeetle, WarpStream, Polar Signals, Resonate, S2, madsim, turmoil, Shadow, Dropbox and sled simulate network, disk, clocks and scheduling; exploration strategies (BUGGIFY, swarm testing, PCT, choice logs, shrinking, guidance, liveness); API shapes and determinism leaks; recommendations and a 13-step build order. Its recommendations section is inference, and says so; its code is a sketch, not an API.
- `notes/`: the four research notes the report was written from, with every source and its date: `antithesis.md`, `prior_art.md`, `exploration.md`, `api_and_leaks.md`. Claims marked "prior knowledge, not re-fetched" there were not checked against a source.

## Where the discussion landed (2026-12-02)

1. **Not a hypervisor.** Antithesis makes a whole machine deterministic because ordinary programs read clocks, randomness and sockets from anywhere. Lugha's capabilities already close that for Lugha code; follow FoundationDB and TigerBeetle and make the runtime deterministic. What to borrow from Antithesis is its search: assertions that fail until reached (`sometimes`), randomness drawn per decision so each choice can be steered, workloads composed by role, faults stopped before liveness checks, and branching from interesting states.
2. **The keystone is one logged chooser in the runtime.** Every nondeterministic choice (next task, `select` arm, test `Entropy` draws, fault decisions) goes through one call that appends to a log. Replay, the run-twice check, shrinking, PCT scheduling and guided exploration all build on it, and every existing `--shuffle` test gains exact replay the day it lands.
3. **Three layers, and only the last is a library:**
   - the deterministic core (virtual-time clock, chooser, replay, run-twice check) belongs in the runtime and `lughac test`;
   - the assertions (`always`, `sometimes`, `reachable`, `unreachable`, `always_or_unreachable`) belong beside `assert`, because the compiler must list every call site so a `sometimes` never reached shows as failing;
   - the simulated world (network, crashable disk, machines) should start as an **official package** (`lugha-lang/sim`), not std: std is a promise kept forever, and this API will change while people learn what they need. It uses only public pieces (the capability interfaces, scopes, `Entropy` once it draws from the chooser), and can move into std later if it earns it. The report calls it `std.sim`; read that as "the package".
4. **Order against the C sandbox (SEC-06, already approved).** Sandboxed C (`sandbox = true`: C compiled through WebAssembly into bounds-checked native code, no system calls, only the capabilities passed) also removes the simulator's biggest blind spot: such C reaches the world only through capabilities, so in a test it reaches the simulated ones. Recommended order:
   1. simulation steps 1–3 below (small, each useful alone);
   2. the C sandbox, with security review;
   3. the rest of the simulator, now able to cover C.
   Swapping 1 and 2 (security first) is reasonable too; that was left to the user.
5. **The real risk isn't determinism but a simulator that passes every seed while exploring nothing.** Every team that built one says workload quality matters more than the simulator. So the coverage report of `sometimes` assertions never reached matters more than any clever scheduler.

## What Lugha has and lacks today (checked in the code on 2026-12-02)

Has:
- Plain tests run on virtual time: timers jump to the next one once every task waits (spec section 9, milestone 203).
- One worker thread in deterministic and shuffled runs; `lughac test --shuffle=SEED` picks ready tasks at random from a seed and prints `FAILED (seed N)`.
- A seeded test `Entropy` (splitmix64 from seed 0, `src/prelude/test_caps.la`), and SipHash keys fixed in deterministic runs (milestone 204).
- Capabilities as interfaces: any type can implement `Net`, `Dir`, `File`, `Clock`, `Entropy`, so fakes are ordinary values.
- A whole-program reach analysis in the checker (E0515 for WebAssembly exports, `src/check/hostless.rs`; E0482 for `realtime fun`, `src/check/realtime/`), reusable to refuse a simulated test that reaches extern C, `std.tls`/`std.crypto` or `Proc`.

Lacks:
- The test `Clock` is frozen at 2000-01-01 and its `monotonic_ms()` returns 0 (`src/prelude/test_caps.la`): it doesn't follow virtual time, so timeouts measured by the clock can't be tested.
- The shuffle is a seed, not a logged stream of choices, so a failure can't be replayed after the code changes, shrunk, or branched.
- The test `Net` is the real loopback network (not deterministic); the test `Fs` is a real temporary folder.
- `File` has no `sync` (and `Dir` none), so a program can't say "make this durable" and no simulated disk can say what a crash keeps. This gap matters in production too.
- Cancelling a scope runs `defer`s; a real crash runs nothing. The report's answer: a crash first marks the machine's simulated capabilities dead, then cancels its scope, so `defer`s run but can't write durable data or send anything.

## The plan, as PRP-sized steps

From the report's build order, adjusted for the package decision. Each step is useful on its own.

| # | Step | Where | Useful alone because |
| --- | --- | --- | --- |
| 1 | Test `Clock` on virtual time (`monotonic_ms` = virtual time; `now_ms` = the frozen epoch plus virtual time) | prelude test capabilities, runtime | timeouts and leases become testable in plain tests |
| 2 | One runtime chooser with sub-streams per kind and an in-memory choice log; `--shuffle`, `select` and the test `Entropy` routed through it; a failure prints a replay command | runtime, `lughac test` | every shuffled test gains exact replay |
| 3 | `--sim-check`: run each seed twice, compare event traces, print the first differing line | `lughac test` | catches determinism leaks in today's runtime |
| 4 | The assertions, catalogued by the compiler, with a coverage table across seeds | beside `assert` | a coverage signal for any concurrent test |
| 5 | `File.sync` and `Dir.sync` on every system, with the spec's contract: a failed sync is sticky, the unsynced data counts as lost | prelude, runtime | production programs can be durable |
| 6 | Simulated disk: durable and volatile images, crash keeping a seed-chosen prefix of unsynced writes, torn sectors, errors, a full disk | package | crash-consistency tests of one storage engine |
| 7 | Simulated `Net`: per-link queues by delivery time, delay, drop and duplicate (UDP), clog, partitions, resets and stalls (TCP) | package | deterministic network tests in place of loopback |
| 8 | Machines: declare, crash (sever, then cancel), restart on the same disk, pause; per-machine clock offset and drift | package | whole clusters in one test |
| 9 | Reach check: a simulated test reaching extern C, `std.tls`/`std.crypto`, `Proc` or a real capability is refused (or warned) | checker | blocks the main leak class at compile time |
| 10 | Seed sweeps (`--seeds=N`), swarm fault settings printed per seed, `buggify` sites, a corpus of interesting seeds | `lughac test`, package | turns the simulator into a bug finder |
| 11 | PCT and fair schedulers; a `heal()` then `eventually` liveness phase with a step budget | runtime, package | guarantees for shallow ordering bugs; livelocks |
| 12 | Choice-log shrinking and `--sim-replay=FILE` | `lughac test` | small, readable failures |
| 13 | Guided exploration: keep prefixes that first reach a `sometimes`, a new `buggify` site or new behaviour, and branch from them | `lughac test` | Antithesis-style search without a hypervisor |

Later and optional: a Porcupine-style linearizability checker written in Lugha (`Model { init, step }` over recorded calls and returns); an Elle-style isolation checker after that.

## Open questions for the decision

- Does the simulator join the Draft as planned work, and under which phase? (Needed before any PRP.)
- The order against the C sandbox (above): simulation steps 1–3 first, or security first.
- How a simulated test is marked (`@test(sim)`, or a test taking a `Sim` parameter) and how it gets its world.
- Whether the reach check (step 9) refuses or warns, and how `std.http` over a simulated `Net` handles OpenSSL (TLS is outside the simulation unless the C sandbox covers OpenSSL).
- Replay promises: the report recommends promising replay only on the same target and lughac version (pointer sizes and floating-point contraction differ between targets).
- Whether `always` never reached across a sweep is a warning (the report's recommendation) or passes silently (Antithesis's documented default; sources disagree).
- Whether in-memory effects of a crashed machine's `defer`s (on an actor outside the machine, say) are acceptable.

## Related ideas from the same conversation

- **An agent harness on capabilities** (not planned): tools whose authority is their signature, so a user approves a tool by its signature instead of reading its body; every tool call as a transaction over an overlay `Dir`; whole agent sessions recorded, replayed and forked through the capabilities, and tested with this simulator. Its limit is the same as the simulator's: a tool that starts another program falls back to the OS lockdown.
- **Antithesis** (antithesis.com) is the commercial reference point: language-agnostic, hypervisor-level, hosted, x86-64 Linux only, no local reproduction. A Lugha simulator would be narrower (Lugha code only) but free, local, on every target, and able to refuse escapes at compile time.
