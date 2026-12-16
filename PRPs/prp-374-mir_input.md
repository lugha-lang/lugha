## FEATURE: The experimental MIR runs programs given arguments and standard input: `main(args: string[], …)`, `console.read_line()` and `console.read_bytes()`.

This becomes milestone 358.

## OBJECTIVE
`tests/mir.rs` skipped every case with arguments or stdin, ten of them, and `main` taking its arguments was unsupported. Seven of the ten lower once the program's input reaches the interpreter. The other three stop at something else: an actor, `Fs`, `Console.read_bytes` inside an actor.

This program shows the whole of it:

```lugha
fun main(args: string[], console: Console) {
    console.println("{args.len - 1} arguments");
    loop {
        match console.read_line() {
            .Ok(.Some(line)) => console.println("[{line}]"),
            .Ok(.None) => { console.println("end"); return; }
            .Err(e) => console.println(e),
        }
    }
}
```

Given `a b` and the stdin `one\r\n\xff\nlast`, it prints this and exits with 0:

```
2 arguments
[one]
line 2 is not valid UTF-8
[last]
end
```

## CONTEXT
- **Spec §5, capabilities:** `main` may take `args: string[]`, the program's path first. `Console.read_line()` gives `Result<Option<string>, string>`, and `read_bytes()` gives `Result<u8[], string>`.
- **The runtime** (`runtime/text/bytes.c`):
  - A line drops its `\n` and a `\r` before it, and lines are numbered from 1.
  - The prelude makes a line that isn't UTF-8 the error `line N is not valid UTF-8`, and the next call reads on.
  - `read_bytes` gives everything left after the lines read.
- **Cases:** `tests/programs` gives a case arguments in `.args` (one per line) and stdin in `.stdin`.

## REQUIREMENTS
1. **The interpreter's input:**
   - `mir::run` takes an `Input` (`args`, the program's path first, and `stdin`).
   - `driver::interpret_with(path, input)` passes it on.
   - `interpret(path)` gives no arguments and an empty stdin.
2. **`main`'s arguments:** `main` may take `string[]`, handed the arguments. The array is kept for the run, as a constant's value is, and released at its end.
3. **The reads:** `console.read_line()` lowers to `rt.read_line()` and `console.read_bytes()` to `rt.read_bytes()`. Both are runtime calls giving the `Result` the prelude's methods give.
4. **`tests/mir.rs`** gives each case its arguments, after its own path, and its stdin. It still skips cases with environment variables, which no case lowering yet has.
5. **Out of scope:**
   - `Env`, `Clock` and `Entropy`: the cases using them stop at other things first, or print what differs between runs.
   - Read errors: an in-memory stdin never fails.

## DESIGN
- **`ops.rs`:** `ReadLine` and `ReadBytes`.
- **`lower_expr.rs`:** `stdin_op` maps `Console.read_line` and `Console.read_bytes` to the ops.
- **`lower.rs`:** `main`'s given parameters include `string[]`.
- **New `interp_input.rs`:**
  - `Input`.
  - `Stdin` (its bytes, how far read, the line count), held by the scheduler.
  - `main_args`, which builds the argument array and keeps it as the global `$args`.
  - `read_stdin`.
- **`interp.rs`:** `run` takes the `Input`. The heap is made before `main`'s arguments.

My calls, for review:
- **The reads are runtime ops giving the prelude's final `Result`,** with UTF-8 checked in the interpreter, rather than lowering the prelude's real `Console` bodies. The interpreter's `Console` is built in, as printing already is.
- **The argument array is held as a global** so the leak check stays exact: `main` borrows its parameters, as every body does.
- **`interpret` keeps its signature;** `interpret_with` is the new entry point. The tests that give no input are unchanged.

## TESTS
- **Unit** (`input_tests.rs`):
  - `main`'s arguments, its own path first;
  - lines dropping `\r\n`, a bad line numbered in turn, an empty line, a last line without `\n`;
  - `read_bytes` after a line, then empty;
  - printer pins for `rt.read_line()` and `rt.read_bytes()`.
- **`tests/mir.rs`:** the ten cases with arguments or stdin are now considered. The seven that lower match.

## ACCEPTANCE
- `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- `cargo test --lib mir::`, `--test mir` and `--test emit_mir` pass, and the branch's CI is green.
- Every MIR file stays at or under 500 lines.

## CHANGES DURING THE BUILD
- **`lower.rs`'s test that `main` taking its arguments is unsupported** now checks that it lowers.
- **`stdin_op` lives in `lower_builtins.rs`,** keeping `lower_expr.rs` under 500 lines.
- **Results:** 388 of 507 cases lower, up from 378 of 498 (nine more are considered now that input reaches them), and all 388 match. 159 MIR unit tests pass.
