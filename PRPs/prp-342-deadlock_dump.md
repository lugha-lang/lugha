## FEATURE: a deadlock report names every waiting task, where it waits, what on, and where it was spawned; milestone 326

## OBJECTIVE

When every green thread waits, the program panics with `panic: deadlock: every green thread is waiting` and lists each task waiting **on a channel**, naming where the channel was made. Tasks waiting on anything else are left out, and no line says where in the code a task is stuck or where it was spawned. The report now lists every task waiting on another task or channel, the line where each one waits, and where each one was spawned.

```lugha
fun pass(rx: Receiver<i64>, tx: Sender<i64>) {
    match rx.recv() {
        .Some(n) => tx.send(n),
        .None => {},
    }
}

fun main(root: Scope) {
    let (a_tx, a_rx) = Chan<i64>.new(0);
    let (b_tx, b_rx) = Chan<i64>.new(0);
    let first = root.spawn(pass(a_rx, b_tx));
    let second = root.spawn(pass(b_rx, a_tx));
    let _ = first.join();
}
```

Today:

```
panic: deadlock: every green thread is waiting
  `pass` waits to receive on the channel made at loop.la:10:24
  `pass` waits to receive on the channel made at loop.la:9:24
```

`main`, stuck in `join`, is missing; the two `pass` lines can't be told apart, and neither says which `recv` it is stuck in. After:

```
panic: deadlock: every green thread is waiting
  `main` waits at loop.la:13:13 for `pass` (task 2) to finish
  `pass` (task 2, spawned at loop.la:11:17) waits at loop.la:2:11 to receive on the channel made at loop.la:9:24
  `pass` (task 3, spawned at loop.la:12:18) waits at loop.la:2:11 to receive on the channel made at loop.la:10:24
```

## CONTEXT

- Read first:
  - `runtime/channels/actors.c`: `report_waits`, the report today.
  - `runtime/tasks/waiting.c`: `deadlock()`.
  - `runtime/tasks/tasks.c`: `Fiber`'s `waits_on`, `wait_kind` and `number` fields.
  - Each wait that parks a task:
    - `runtime/tasks/spawn.c`: `lugha_rt_task_join`;
    - `runtime/tasks/scope_policy.c`: `lugha_rt_task_join_status`, and `scope_room` (a scope's `limit`);
    - `runtime/tasks/scopes.c`: `scope_wait_until`, the end of a scope's body;
    - `runtime/channels/actors.c`: `lugha_rt_actor_call` waiting for its answer, and waiting for room in a full mailbox;
    - `runtime/channels/chans.c` and `select.c`: the channel waits.
  - Codegen: `src/codegen/tasks.rs` (spawn, `lugha_rt_task_name`), `task_handles.rs` (join), `task_scopes.rs` (a scope's end), `channels.rs` (`recv`, `select`).
- Creates `runtime/tasks/deadlock.c`, a fragment holding the report, moved out of `actors.c` and grown.
  - It is joined after the fragments whose records it reads.
- Changes:
  - those runtime waits, which now note what they wait on;
  - the runtime calls that gain a source position, listed under DESIGN;
  - codegen, which passes the positions;
  - `src/link/runtime_symbols.rs`, if it lists their signatures;
  - the three `deadlock.stderr` files under `tests/programs/concurrency/`.
- Spec:
  - section 6's "Deadlock" bullet, the report's lines;
  - section 8's table rows for the calls that change;
  - a §11 row and a "Changes since v16" line.
  - No language rule changes.
- Decisions: none open applies. The research plan (`docs/research/compiler-tooling/`, tool 4, "deadlock and task dump"). Known issue "a deadlock ends the program with every task still waiting" stays as it is: the program still ends; it now says why.

## REQUIREMENTS

### Must Do

- **One line per waiting task, `main` first, then in the order the tasks started** (their numbers), so the report is the same from run to run.
- **Every line names who waits:**
  - `` `main` ``;
  - a task as `` `name` (task N, spawned at file:line:col) ``;
  - an actor as `` actor `Name` (task N, spawned at file:line:col) ``.
- **Every line says where it waits** (`waits at file:line:col`): the position of the `recv`, `send`, `select`, `join`, actor call, or `spawn` waiting for room. A scope's end waits at the scope's closing `}`.
- **Every wait that a deadlock can hold is named:**

  | Wait | Line |
  |---|---|
  | receive, send, select (as today) | `` … waits at P to receive on the channel made at Q `` (`to send on`, `in a select, on`) |
  | `t.join()` | `` … waits at P for `name` (task N) to finish `` |
  | a scope's end | `` … waits at P for N tasks of its scope to end `` (`1 task`) |
  | `spawn` in a scope at its `limit` | `` … waits at P for room in its scope (limit N) `` |
  | an actor call | `` … waits at P for actor `Name` (task N) to answer `` |
  | a full mailbox | `` … waits at P for room in actor `Name`'s mailbox `` |

  A task named in another's line (`task N`) is the same task as the line that starts with it. So a cycle can be read: who waits for whom.
- An actor idle with an empty mailbox isn't listed. Waiting for mail never holds a deadlock up: nobody waits on an idle actor.
- `lughac test` shows the report as it shows any panic's message: under the failed test, as it does today; a test case proves it. There the test's own thread, which runs as `main`, is named after the test: ``test `t.stuck` `` (added while building: `main` read wrongly inside a test).

### Must NOT Do

- **No "no live task holds a sender" line.**
  - The runtime doesn't know who holds a channel's ends: a `Sender` is copied freely.
  - Tracking each copy would cost every send and every copy, in programs that never deadlock.
- No change to when a deadlock is declared, nor to its first line, its exit code (101), or a `select` with `after` or `default` (it never waits forever).
- No report for a program that hangs without deadlocking. That includes a task sleeping, waiting on a socket, or waiting on C. Those keep the deadlock from being declared, as they do today.
- No cost while the program runs beyond storing what a wait is on and its position, which the wait stores already (the channel and kind) or will (three words).

## DESIGN

**Runtime records.**
- `Fiber` gains:
  - the position it waits at (`wait_file`, `wait_line`, `wait_col`);
  - what it waits on: `waits_on` becomes a pointer to a channel, task, scope or actor, as `wait_kind` says.
- `wait_kind` gains `WAIT_JOIN`, `WAIT_SCOPE`, `WAIT_LIMIT`, `WAIT_ANSWER` and `WAIT_ROOM`. Each wait sets the kind and target before it parks and clears them when it wakes, as channel waits do today.
- `LughaTask` gains its spawn position.
- The report runs only after every worker has parked. Nothing changes under it then; it still takes the live list's lock.

**Runtime calls that change** (section 8's table follows):

| Call | Gains |
|---|---|
| `lugha_rt_chan_recv(c, out)` | `file, line, col` |
| `lugha_rt_select(…)` | `file, line, col` |
| `lugha_rt_task_join(task)`, `lugha_rt_task_join_status(task, …)` | `file, line, col` |
| `lugha_rt_scope_end(record)` | `file, line, col`: the body's closing `}` |
| `lugha_rt_task_spawn_in(…)` | `file, line, col`: the `spawn`'s position, kept as the task's spawn site and used by its wait for room under `limit` |

- `lugha_rt_chan_send` and `lugha_rt_actor_call` already take a position; their waits now record it.
- `lugha_rt_task_name` is unchanged. An actor's task gets its spawn site through the same `lugha_rt_task_spawn_in` call as any task's.
- Settled while building: `lugha_rt_task_spawn_in` had no position, so it gained one. Waits for room under a scope's `limit` happen inside it, before the new task exists, and use that position.
- `lugha_rt_task_join` keeps its signature: generated code calls it only once the task is done. A C harness's wait there is reported without a position.
- A scope left early (`lugha_rt_scope_leave`), a pad's cleanup and `main`'s wait for the root scope's tasks have no position: their lines read `waits for N tasks of its scope to end`.
- Positions are `const char *` constants and `i64`s, as `lugha_rt_chan_send`'s are. Every path comes from the compiler, never from input.

**Size.** `actors.c` is at 462 lines. The report moves to `runtime/tasks/deadlock.c`, which reads the task, scope, actor and channel records, so it is joined after `actors.c`.

**Calls my judgement settled (for review):**
- **Task numbers in the report.** Two tasks spawned from one line in a loop would otherwise print the same line. The number is the one the owner check already uses: `main` is 1, then tasks in the order they start.
- **`main` first, then by number,** rather than the live list's newest-first order. The existing `.stderr` files' order changes with it.
- **The wording:** `waits at P` comes before what it waits on, for every kind. One shape lets a reader scan the positions.
- **Idle actors left out** (see Must Do).
- **The C scope's close** (`c_scopes.c`) is left out. While C may still call, no deadlock is declared at all.

**Security.** No `unsafe` Rust, no new dependency, no external input: the runtime prints positions the compiler wrote. None of the listed security areas is touched.

## TESTS

- [x] `tests/programs/concurrency/deadlock/` (a new feature folder; the three existing `deadlock` cases move here from `channels/`, `actors/` and `green_threads/` as `channels`, `actors` and `main_only`, their `.stderr` updated to the new lines; the lists naming them in `tests/workers.rs`, `tests/leaks.rs`, `tests/arm.rs`, `tests/arm32.rs` and `tests/musl.rs` follow):
  - [x] `channels.la`: receive and send waits, with each wait's and spawn's position;
  - [x] `join_cycle.la`: the OBJECTIVE's program: `main`'s `join`, and two tasks spawned from different lines;
  - [x] `same_line.la`: two tasks spawned by one line in a loop, told apart by their numbers;
  - [x] `select.la`: a `select` with no `after` or `default`;
  - [x] `scope_end.la`: a scope's body ending while its task waits, naming the closing `}`;
  - [x] `limit.la`: a `spawn` waiting for room under `limit 1`;
  - [x] `actors.la`: `main` waiting for an actor's answer, the actor waiting on a channel (today's actor case, now with `main`'s line);
  - [x] `mailbox.la`: a caller waiting for room in a full mailbox;
  - [x] `idle_actor.la`: a deadlock with an idle actor alive, which isn't listed.
- [x] `tests/test_deadlock.rs` (new: `tests/test_runner.rs` is at 486 lines): a test that deadlocks shows the report's lines under `FAILED`, its thread named after the test.
- [x] `tests/tasks_runtime.rs`, `spawn_stress.rs`, `scheduler_stress.rs`, `workers.rs`: the C harnesses pass the new positions; the harness's deadlock case expects its `waits at`.
- [x] Run under `LUGHA_WORKERS=1`, as `tests/programs/` runs, and five times with four workers: the same report.

## ACCEPTANCE

- [x] The OBJECTIVE's program prints the report shown, exit 101 (`join_cycle.la`, with a comment line above it).
- [x] Every row of the waits table has a case whose `.stderr` matches exactly.
- [x] A program that doesn't deadlock runs as before; `python3 bench/run.py chanping --lang lugha`: 0.451s on `main`, 0.450s on the branch (same machine, median of 5).
- [x] `cargo test --lib` for the touched codegen modules and the touched integration tests pass; `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean; runtime fragments stay at or under 500 lines.
- [x] Spec (section 6's Deadlock bullet, section 8's rows, §11 row 326, "Changes since v16"), CHANGELOG, the skill's concurrency page (what a deadlock report says, and `skill/SKILL.md`'s `milestone:`), and TODO updated.
