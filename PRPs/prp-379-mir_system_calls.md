## FEATURE: The experimental MIR lowers the capabilities and their `$os` calls, but its interpreter does not run them.

This becomes milestone 363.

## OBJECTIVE
The MIR covers 445 of 507 programs. 28 of the rest stop at a capability: `Fs` (14), `Net` (8), `Entropy` (4) and `Clock` (2).

Lowering them is easy and safe. Running them in the interpreter is not:
- A compiled program runs under lockdown, limited to the capabilities `main` took (spec section 6). The interpreter has no lockdown, so it would have to build its own, and that is security work that needs the user's review.
- Fake capabilities would print something different from the compiled program, and the sweep compares the two.

So this PRP lowers them but does not run them. The interpreter refuses a program that would touch the system before it runs any of it, and the sweep counts such programs as lowered but not run.

This program:

```lugha
fun main(console: Console, fs: Fs) {
    match fs.cwd().read_file("notes.txt") {
        .Ok(text) => console.println(text.len()),
        .Err(e) => console.println("no notes: {e}"),
    }
}
```

`lughac build --emit=mir` prints its MIR:
- `main` takes `fs` as an `Fs` interface value;
- `fs.cwd()` is a `call dyn`;
- the body of `$Fs as Fs`'s `cwd` holds `os dir_cwd()`;
- `$Dir`'s `read_file` holds `os dir_read_text(_1.h, _2)`.

`interpret` answers `NeedsSystem("`main` taking an `Fs`")` and prints nothing. The sweep prints, for example, "445 of 507 programs lower and run; 28 lower but need the system".

## CONTEXT
- Read first:
  - `src/mir/lower_interfaces.rs`: `CAPABILITIES` and `capability`, the refusal this removes;
  - `src/mir/lower_types.rs`: `convert`;
  - `src/mir/lower_tasks.rs`: `runtime_call`, which lowers the shield's `$os` calls today;
  - `src/mir/lower.rs`: the check on `main`'s parameters;
  - `src/check/float_ops.rs`: `os_signature`, the `$os` calls' types;
  - `src/codegen/os.rs`: `os_call`;
  - `src/codegen/rc.rs`: why `$Resource` handles are counted;
  - `src/prelude/capabilities_real.la` and `net_real.la`;
  - `src/driver/mir_run.rs`: `Interpreted`;
  - `tests/mir.rs`.
- New files:
  - `src/mir/lower_os.rs`: `$os` calls into `Rvalue::Os`;
  - `src/mir/os_tests.rs`: its unit tests.
- Spec section 6 (capabilities and lockdown). The MIR has no section in the spec: its rows in §11 and the "Changes" line are updated.
- Decisions: none open. Nothing on the build path changes: the MIR stays experimental, and only `--emit=mir` and `tests/mir.rs` use it.

## REQUIREMENTS

### Must Do
- **Capabilities become ordinary interface values.**
  - Remove the `CAPABILITIES` refusal.
  - `Fs`, `Dir`, `ReadDir`, `File`, `Clock`, `Env`, `Proc`, `Entropy`, `Net`, `Listener`, `Conn` and `Udp` lower like any other interface: boxed with a table, called with `call dyn`.
  - Their real implementations (`$Fs`, `$Dir`, …) lower from the prelude like any other code.
- **`$os.name(args)` becomes `Rvalue::Os(name, args)`, printed `os name(args)`.**
  - It covers every call `os_signature` names.
  - Its type comes from `os_signature`. `start` gives its `(i32, u8[], u8[])` result, as the checker does.
  - The shield's two calls stay the ops they are today.
- **`$Resource` handles become `Ty::Resource`.**
  - The counting pass treats it as counted, as codegen's `rc.rs` does.
- **`main` may take any capability,** besides a `Console`, the root scope and `string[]`.
- **The interpreter refuses a program that would touch the system before it runs any of it.**
  - It answers `Interpreted::NeedsSystem(what)` when `main` takes a capability other than `Console`, or when the lowered program holds an `Rvalue::Os` anywhere.
  - `what` names the first one found.
  - The program prints nothing.
- **The verifier checks `Rvalue::Os`:** its operands against `os_signature`'s parameters, and its result against the destination.
- **`tests/mir.rs` counts the programs that need the system on their own line,** and they no longer count as gaps.

### Must NOT Do
- Never run an `$os` call in the interpreter, and never fake one. The first would bypass lockdown; the second would print something other than what the compiled program prints.
- Never change codegen, the runtime or lockdown. Nothing on the build path reads `mir/`.
- Never lower `std.tls`'s or `std.crypto`'s OpenSSL calls: they stay unsupported, since no case in the suite reaches them through the MIR.

## DESIGN
- **Judgement calls, for review:**
  1. **Refuse up front, not at the first `$os` call.** A program refused halfway would have printed part of its output already, and the sweep would have to tell that apart from a wrong answer. Looking at `main`'s parameters and the lowered bodies is enough: lowering only lowers what is reached.
  2. **`main`'s capabilities stay parameters in the MIR, as `Console` is.** The compiled program's start makes `$Fs {}` and the rest; the MIR doesn't spell that out, since the interpreter never runs such a `main`.
  3. **One `Rvalue::Os` with the call's name, not an op for each.** There are some 40 calls; codegen's `os_call` already dispatches on the name, and MIR→LLVM will do the same.
  4. **`Clock` and `Entropy` get no virtual clock or seeded entropy.** Tasks' virtual clock fits sleeps, which only change order. Wall-clock times and random bytes would print differently from the compiled program.
  5. **The sweep shows "need the system" as its own count,** so the remaining gap list shows only what the MIR can't lower.
- **Security:** nothing new reaches the system. The interpreter refuses before running, and no `unsafe`, dependency or runtime change is added.

## TESTS
- [ ] `os_tests.rs`: an `Fs` program's printed MIR has `os dir_cwd()` in `$Fs as Fs`'s `cwd`, and `os dir_read_text(` in `$Dir`'s `read_file` (printer pins).
- [ ] `os_tests.rs`: `Net`'s `$Listener` holds a `$Resource` field, which the counting pass counts (a retain on copy, a release at the end).
- [ ] `os_tests.rs`: `Proc`'s `os start(…)` has the `(i32, u8[], u8[])` result.
- [ ] `os_tests.rs`: the verifier rejects an `Rvalue::Os` with the wrong number or types of operands.
- [ ] `tests/mir.rs`: `interpret` on a program whose `main` takes `fs: Fs` answers `NeedsSystem` and prints nothing.
- [ ] `tests/mir.rs`: a program using `std.http`'s `now_ms` through a library function, with only `Console` in `main`, answers `NeedsSystem` too.
- [ ] `tests/mir.rs`: the sweep counts the 28 programs as needing the system, and `Fs`, `Net`, `Entropy` and `Clock` leave the gap list.
- [ ] `tests/emit_mir.rs`: `--emit=mir` on an `Fs` program exits 0.

## ACCEPTANCE
- [ ] The sweep: 445 programs lower and run and all match; about 28 lower but need the system; no capability is left in the gap list.
- [ ] The interpreter never runs an `$os` call other than the shield's.
- [ ] `cargo test --lib mir` and `--test mir --test emit_mir --test comments` pass; `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- [ ] Every `pub` item documented; the spec's §11 row and "Changes" line, CHANGELOG, TODO and `skill/SKILL.md`'s `milestone:` updated.

## CHANGES DURING THE BUILD
- **An op, not an rvalue.** A system call is `Op::Os(name)` among the runtime's calls, printed `call os.dir_cwd()`, not `Rvalue::Os`. A call ending its block is where a task may wait, as a socket's `accept` does, and the runtime's calls already lower, count and unwind that way.
- **`main`'s capabilities make their tables.** A capability `main` takes would otherwise never be boxed in the program, so none of the real bodies would lower. Lowering `main` now makes `$Fs as Fs` and kin, as the compiled program's start boxes them, and their bodies follow. `table` takes a span instead of an expression for this.
- **One new file, `src/mir/system.rs`,** holding both the capability tables and `needs_system`, instead of `lower_os.rs`; the `$os` call itself is three lines in `runtime_call`.
- **The verifier checks a call's name and its number of operands,** not each operand's type: the runtime's other calls aren't typed by the verifier either. It answers `Invalid::System`.
- **No `std.http` test.** A library reaching the system without a capability from `main` is tested by `needs_system` on a lowered program changed by hand (`os_tests.rs`); every library call to the system goes through a capability in the suite.
- **The sweep:** 446 of 507 cases lower and run, all matching (one more than before: a case that reached a capability only on a path it never took), and 29 lower but need the system. The commonest gaps left are extern C calls (`c_malloc`, `puts`, `strlen`, `abs`, `raise`) and interface values made from queues, actors and functions.
