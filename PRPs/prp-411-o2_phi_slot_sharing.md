## FEATURE: `-O2` frames as small as `-O0`'s when LLVM joins match arms through `phi`s, so deep recursion that fits at `-O0` fits at `-O2`.

This becomes milestone 395. It fixes the BUGS.md entry "At -O2, `popover_depth`'s recursion overflows the stack in the default build".

## OBJECTIVE
`tests/programs/runtime/slot_sharing/popover_depth.la` prints `600` at `-O0`. At `-O2`, the default build ends in `panic: stack overflow` (exit 101). Its recursive `walk` takes a 16.7 KB frame there, against 12.1 KB at `-O0`, and 600 of them pass a task's 8 MiB stack.

**Why:** at `-O2`, slots are shared after LLVM's optimiser (`codegen::frames`), which had joined the ends of `match` arms. In `walk`, six 1 KB slots then failed to share:
1. **Element addresses counted as uses.** `-O2` hoists a slot's element addresses (GEPs) into `entry` or a block shared by two arms. Counting each GEP's position as a use made the slot look live there, though a GEP neither reads nor writes it.
2. **`phi` merges compared whole blocks.** `walk(a, Some(c))` and `walk(a, Some(d))` pass their `Some(…)` slots in one block, one after the other. The pass that merges the slots a `phi` picks among compared live *blocks*, and refused. The main pass compares instruction ranges.
3. **`phi` shapes the merge didn't know:**
   - **SROA splits a `phi` of two slots** into 131 `phi`s of their fields' addresses.
   - **Two `phi`s pick among the same pair of slots**, so each escapes through the other.
   - **A `phi` picks between two fields of one slot.**

   A slot reached through any of these "escaped" and kept its own space.

**Measured before writing,** with a patch (reverted):

| | `walk`'s frame | `popover_depth` at `-O2` |
|---|---|---|
| before | 16.7 KB | stack overflow |
| after | 12.2 KB | prints `600`, 1,203 objects made and freed |

- **kivuli** (`examples/browser.la` at `-O2`, 617 functions):
  - frames: none grows; three shrink (`ui/tab_bars/lined` from 1,416 B to 696 B); 215,120 B in all, against 214,368 B before;
  - peak memory: 573 MB either way;
  - build time: level (101.5 s and 113.8 s before, 102.0 s and 104.7 s after; load 1 to 2).
- **The suite at `-O2`, default build** (452 programs with no stdin, args, environment or scratch folder):
  - 448 match their expected output and exit code, against 447 before; the difference is `popover_depth`.
  - The 4 that differ both before and after do so by design: three call `debug(…)`, refused at `-O2` (E0465); `segv_from_c` crashes with exit 139 before its output is flushed.
- **The compiled MIR sweep:** 495 of 495 match, at `-O0` and `-O2`.
- **`run_programs_agree_at_o0_and_o2`** and the `codegen::frames` unit tests pass.

**Alternatives measured and rejected:**
- **Sharing slots before `-O2` too** fixes `walk`, but kivuli's build then peaks at 783 MB, against 574 MB. That is the compile cost the current order avoids.
- **The same, only in functions over 8 KB:** the same 783 MB, since the cost is in exactly those functions.
- **LLVM lifetime markers:** about 1% compile cost, but LLVM's colouring shares less than this pass. kivuli's frames come to 248 KB in all, and its largest grows from 23.8 KB to 31.5 KB.

## CONTEXT
- **Read first:**
  - `src/codegen/frames.rs`: `share_slots`, `uses_of`, `Graph::ranges`, `Taken`;
  - `src/codegen/frames_phi.rs`: `merge_phi_groups`, `merge`;
  - `src/codegen/emit.rs`: `write_object`, where sharing runs after `-O2`.
- **Changes:**
  - **`frames.rs`:**
    - `uses_of` follows a GEP without recording its position as a use.
    - `uses_of` follows a `phi` whose every incoming value is the slot, an element address inside it, or the `phi` itself, as another address inside the slot.
    - `uses_of`'s `skip` becomes a list, so a group of `phi`s can be skipped.
    - `use_blocks`, `Graph::live` and `Blocks::meets` go, if nothing else uses them.
  - **`frames_phi.rs`:**
    - **`lift_offsets`** (new): runs before the graph is built. A `phi` whose every incoming value is the same constant element address of an entry-block slot becomes that element of a `phi` of the slots, one per set of edges. It uses only safe inkwell calls: clone the GEP, set its base, insert it.
    - **`merge`** takes the group: the `phi`, and every other `phi` picking only among the same slots and the group's `phi`s. It checks the slots' instruction ranges, and the ends of the blocks the `phi`s take each slot from, with `Taken`, as `share_slots` does. On success it replaces the whole group with the merged slot. `merge_phi_groups` skips `phi`s already replaced.
  - **`frames_phi_tests.rs`** (new): the phi tests, the moved ones and the new ones. Keeping them in `frames_phi.rs` would pass 500 lines.
- **Spec:** no language change. Spec §12's promise (frames cost their largest arm) is now kept at `-O2` too. The spec gets a §11 row 395 and a "Changes" line.
- **Decisions:** none needed. Sharing still runs after `-O2`.
- **Security:** none. No `unsafe`; the runtime and the driver don't change.

## REQUIREMENTS

### Must Do
- `popover_depth` built with `-O2` prints `600` and exits 0, in the default build and from the MIR.
- No function's frame in kivuli's `browser` example grows at `-O2`, and its build's peak memory stays within 2%.
- Programs behave exactly as before at `-O0` and `-O2`.

### Must NOT Do
- No sharing before `-O2`, and no lifetime markers.
- No `unsafe` (inkwell's `build_gep` is unsafe; a cloned GEP isn't).
- No change at `-O0`, beyond what the GEP rule allows there too.

## DESIGN
- **Judgement calls, for review:**
  1. **A GEP isn't a use.** A slot is live from what writes it to what reads it, through any element address. This also lets `-O0` share a little more, safely.
  2. **One merge per group of `phi`s.** When the merge fails, every slot in the group keeps its own space, as now.
  3. **A field-wise `phi` is lifted only when every edge picks the same element of an entry-block slot.** Anything else is left alone, and its slots keep their own space, as now.
  4. **`popover_depth` joins `run_programs_agree_at_o0_and_o2`**: its folder `runtime/slot_sharing` goes in the sweep's list. That way CI runs a deep recursion at `-O2`.

## TESTS
- [ ] Unit tests, on hand-written IR run through the pass:
  - an element address computed in `entry` doesn't keep two slots used in different arms apart;
  - a `phi` of two slots, whose uses follow one another in one block, merges them;
  - field-wise `phi`s over two slots are lifted and the slots merged;
  - two `phi`s over the same pair of slots merge them together;
  - a `phi` between two fields of one slot doesn't make it escape;
  - a pair still overlapping keeps two slots (the existing "`b` written while `a` is held" case, kept).
- [ ] `runtime/slot_sharing` added to `run_programs_agree_at_o0_and_o2`.

## ACCEPTANCE
- [ ] These pass:
  - `cargo test --lib codegen::frames`;
  - `--test codegen`;
  - the compiled MIR sweep;
  - `cargo fmt --check` and clippy are clean.
- [ ] Checked by hand:
  - `popover_depth` at `-O2` prints `600`;
  - kivuli's `browser` example: frames not larger, peak memory within 2%.
- [ ] Records updated:
  - the spec's §11 row 395 and "Changes" line;
  - CHANGELOG;
  - the BUGS.md entry removed;
  - `skill/SKILL.md`'s `milestone:`.

## NEXT, NOT IN THIS PRP
- `debug(…)` programs and `segv_from_c` at `-O2` differ by design.
- A whole-suite `-O2` sweep for the default build (452 programs, about 20 minutes) is left for a later CI decision.
