## FEATURE: The experimental MIR lowers rings, a scope's `independent(f)` handler, and `console.flush()`.

This becomes milestone 362.

## OBJECTIVE
Three concurrency cases stopped at "a ring", one at "a scope's `independent(…)`", and one at `Console.flush`.

A ring is a channel of fixed places whose writing end only tries to send. The interpreter already had channels, `try_send` and `close`, so a ring needed a new way in, not a new kind of object.

A handler runs in the failing task, before it ends. The interpreter can do that as it runs an actor's message: by pushing a frame on the task's own stack.

This program shows the handler:

```lugha
struct Oops { n: i64 }

impl Display for Oops { fun show(self): string = "oops {self.n}"; }

impl Error for Oops {}

fun bad(n: i64): Result<i64, string> = Err("bad {n}");

fun worse(n: i64): Result<i64, Oops> = Err(Oops { n: n });

fun boom(): i64 {
    panic("boom")
}

fun main(console: Console) {
    let (seen, failures) = Chan<string>.new(8);
    let r = scope s independent(fun(f: Failure) {
        let how = match f.kind {
            .Error(e) => "{e}",
            .Panic(_) => "panicked",
            _ => "other",
        };
        seen.send("{f.task}: {how}");
    }) {
        let t = s.spawn(bad(1));
        t.name("first");
        s.spawn(bad(2));
        s.spawn(boom());
        let ok = s.spawn(bad(3));
        console.println(ok.join().is_err());
        3
    };
    let typed = scope<Oops> s independent(fun(f: Failure<Oops>) {
        match f.kind {
            .Error(e) => seen.send("typed {e.n}"),
            _ => seen.send("other"),
        }
    }) {
        s.spawn(worse(4));
        "done"
    };
    let loud = scope s independent(fun(f: Failure) {
        panic("handler {f.task}");
    }) {
        s.spawn(boom());
        5
    };
    seen.close();
    let mut lines: string[] = [];
    while let .Some(l) = failures.recv() {
        lines.push(l);
    }
    console.println(lines.sort().debug());
    let failed = match loud {
        .Err(f) => f.task,
        .Ok(_) => "none",
    };
    console.println("{r.debug()} {typed.debug()} {failed}");
}
```

Compiled and interpreted, it prints this and exits with 0:

```
true
["bad: bad 2", "bad: bad 3", "boom: panicked", "first: bad 1", "typed 4"]
Ok(3) Ok("done") boom
```

## CONTEXT
- **Spec §6, Rings:**
  - `Ring<T>.new(n)` gives `(RingSender<T>, Receiver<T>)`, with `n` places; `n < 1` panics with `a ring holds at least one value`.
  - The `RingSender` has `try_send`, `close` and `is`, and never waits.
  - Its reader is an ordinary `Receiver`.
- **Spec §4, Settings:**
  - `independent(f)`: each failure goes to `f`, a `fun(Failure<E>)`, run in the failing task.
  - The scope runs on.
- **Compiled code, as the oracle:**
  - A panic inside the handler fails the scope even though it is independent, as `loud` shows.
  - `console.flush()` writes out what is buffered. The interpreter buffers nothing of its own.

## REQUIREMENTS
1. **Rings:**
   - `Ring<T>.new(n)` lowers to `rt.ring_new(n)`.
   - The `RingSender<T>` is a `Sender<T>` in the MIR.
   - `try_send` and `close` on it are the channel's.
   - The interpreter makes a channel of `n` places, and panics for `n < 1`.
2. **`independent(f)`:**
   - `f` is evaluated in written order with the other settings, and passed last to `rt.scope_enter<s independent(f)>`, which keeps it for the scope.
   - A task of the scope that fails (an `Err` from a call returning a `Result`, or a panic) runs `f` with its `Failure` in its own task, then ends as it would have.
   - A panic in `f` fails the scope.
   - The scope lets go of `f` as it ends.
3. **`console.flush()`:** nothing; printing in the interpreter goes out at once.
4. **Out of scope:**
   - A program's own `Console` (an `impl Console for T`) passed as one. Calls on a `Console` lower to the built-in printing and reading, so it is reported unsupported rather than run wrong.
   - Functions, actors and queues as interface values.
   - The OS capabilities.

## DESIGN
- **`ops.rs`:**
  - `Op::RingNew`.
  - `ScopeEnter` gains `handler: bool`, printed as `independent(f)`.
- **`lower_tasks.rs`:**
  - `RING_NEW` lowers to `RingNew`.
  - `End::Ring` shares the sender's `try_send` and `close`.
  - `independent(f)` lowers `f` into the scope's arguments.
- **`lower_types.rs`:** `RingSender<T>` converts to `Ty::Sender`.
- **`interp_chans.rs`:** `RingNew` makes the channel, with its own panic.
- **`interp_scopes.rs`:** `ScopeRec.handler`, kept at entry and released by `scope_pop`, which now returns `Result`.
- **New `interp_handler.rs`:**
  - `run_handler` pushes the handler's frame and sets the outcome aside, with what the frame was lent.
  - `handled` takes the outcome back as the frame ends, lets go of what it lent, and fails the scope if the handler panicked.
  - `task_done` calls them first.
- **`lower_builtins.rs`:** `console_call` takes the reads and `flush` out of `lower_expr.rs`, which is near 500 lines.

My calls, for review:
- **No ring type in the MIR:** a ring's writing end does a subset of a sender's, and the checker rejects the rest (E0415). The one difference, at least one place, is in the op.
- **The handler runs as a frame pushed onto the failing task,** as an actor's message body does. No new task is made, so `t.name(…)`'s name and the task's place in its scope stay as they are.
- **What the handler is lent is released when its frame ends.** Arguments are borrowed in the MIR, and nobody else holds the `Failure`.
- **A program's own `Console` is now reported unsupported.** With `flush` lowered, `console_fs/fake.la` reached the interpreter, which printed the fake's lines itself and leaked its box. Dispatching each console call on the value is a change of its own.

## TESTS
- **Unit** (`rings_tests.rs`):
  - `basics.la`, compared with compiled output;
  - `unread.la`, a ring holding its own writing end, let go of;
  - a ring of no places panics.
- **Unit** (`handler_tests.rs`):
  - the OBJECTIVE program, compared with compiled output;
  - a printer pin for `rt.scope_enter<s independent(f)>` and `<s independent(f) typed>`.
- **Unit** (`input_tests.rs`):
  - `flush` writes nothing more;
  - a program's own `Console` is unsupported.
- **The sweep:** every case that lowers matches. The count goes up from 440.

## ACCEPTANCE
- `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- `cargo test --lib mir::`, `--test mir` and `--test emit_mir` pass, and the branch's CI is green.
- Every MIR file stays at or under 500 lines.

## CHANGES DURING THE BUILD
- **A handler's panic fails the scope:** compiled code does this; the first version kept only the task's own outcome.
- **Compiled code leaks the `Failure` of a panicking handler:** the two strings stay alive at exit. That is codegen's bug, not the MIR's. It is recorded in BUGS.md, and the tests avoid it.
- **`flush` exposed a program's own `Console`** (see My calls). `fake.la` is a gap again, reported by name.
- **Results:**
  - 445 of 507 cases lower, up from 440, and all 445 match.
  - What remains: the OS capabilities (`Fs` 14, `Net` 8, `Entropy` 4, `Clock` 2), `c_malloc` (2), four kinds of value as interface values, a program's own `Console`, and `Ref`'s debug form.
  - 176 MIR unit tests pass.
