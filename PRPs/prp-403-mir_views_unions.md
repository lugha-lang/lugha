## FEATURE: Views of C's memory and `extern union`s in `--via=mir` builds: `p.view(n, f)`, `View<T>`/`MutView<T>` read, written, looped over, sliced, copied out and in; `CPtr.null`; union literals, fields and debug forms.

This becomes milestone 387.

## OBJECTIVE
`--via=mir` builds make every C call now, but stop at a view of C's memory (``unsupported in MIR: a call of `$CPtr.view` ``) or a union's literal (`` a `U` literal leaving out fields ``), exit 2:

```lugha
extern union U { a: i32, b: f64 }
extern "malloc" fun c_malloc(n: u64): CPtr;
extern fun free(p: CPtr);

fun main(console: Console) {
    let mut u = U { a: 7 };
    u.b = 2.5;
    console.println("{u.b} {u.debug()}");
    let p = c_malloc(32);
    p.view(4, fun(v: MutView<i64>) { for i in 0..4 { v[i] = i * 10; } v[1] += 5; });
    let total = p.view(4, fun(v: View<i64>): i64 { let mut t = 0; for x of v { t += x; } t });
    console.println(total);
    p.view(2, fun(v: MutView<i64>) { v.copy_from([5, 6]); });
    console.println(p.view(4, fun(v: View<i64>) = v.slice(1, 4).to_array()).debug());
    free(p);
}
```

```
$ LUGHA_RC_REPORT=1 lughac run --via=mir v.la
2.5 <union>
65
[6, 20, 30]
rc: … 0 live
```

**Measured before writing,** with a temporary patch (reverted), and a temporary switch sending every build of these test files through the MIR, their own C files linked:
- **Now pass whole:** `tests/c_memory.rs` (2 of 2, including every view panic: out of bounds, misaligned, too long, lengths that differ), `c_arrays` (3 of 3, unions included), `foreign_threads` (10 of 10) and `rings` (5 of 5): `realtime` callbacks taking `MutView<f32>` from C's own threads.
- **Still pass:** `callbacks`, `extern_structs`.
- **Still fail only on what this PRP leaves out:**
  - `c_sized`: 6 of 10 fail. All 6 are `--shared` libraries, or C calling a Lugha `extern fun … = …` in an executable.
  - `out_params`: 1 of 5 fails, on indexing through a type's own `index`.
- **The default build:** its IR is the same for all 649 suite programs, but for the two known to number their string constants differently from run to run (`text/printing_anything/anything.la` and `more.la`). Its own `c_memory` and `c_sized` tests pass.

## CONTEXT
- **Read first:**
  - `src/codegen/views.rs`: a view is `{ pointer, count }`. `cptr_view` checks a length, a null pointer and alignment, then calls `f`. `view_element`/`view_assign` index C's memory at C's widths, bounds-checked. `view_method` does `slice`, `to_array` and `copy_from`.
  - `src/codegen/structs.rs`: a union's literal is zeroed bytes with its one field stored, and a field is its bytes read at the start (`is_union`).
  - `src/codegen/printing.rs`: a union's debug form is `<union>`.
  - `src/mir/lower_data.rs`, `src/mir/lower_iterators.rs`: indexing, `len` and `for … of` on arrays.
- **Changes:**
  - The MIR gets:
    - `Ty::View(name, element)`: the view's type as the checker prints it, which keeps C's element width for compiled code, and its elements as Lugha sees them, for the MIR's own typing;
    - `Rvalue::ViewOf`, `ViewArray` and `CopyFrom`; a view's `slice` is `Rvalue::Slice`, as a string's is;
    - `Aggregate::Union { name, field }`;
    - `Const::Null`.
  - A new `src/mir/lower_views.rs` lowers `p.view(n, f)`, view methods and union literals. Indexing, `len` and `for … of` take views as they take arrays.
  - A new `src/codegen/from_mir/views.rs` emits them through codegen's halves.
  - Codegen's halves, split from `cptr_view` and `view_method`: `checked_view`, `view_slice`, `view_to_array` and `view_copy_from`.
- **Spec:** no language change. The spec gets a §11 row 387, a "Changes" line, and the `--via` row's list.
- **Decisions:** decision 248's slices. No new decision is needed.
- **Security:** no change to which packages may run C or make views (`ffi`, E0333), to a view's checks (bounds, null, alignment, length), or to how long a view lives (E0483). The MIR build runs codegen's own checks. No `unsafe`.

## REQUIREMENTS

### Must Do
- **`p.view(n, f)`** evaluates `p`, `n`, then `f`. It checks the view as the default build does, panicking at the method's name for a length too large, a null `p` with elements, or a `p` not aligned for the elements. Then it calls `f` with the view, and gives `f`'s result.
- **A view's elements:**
  - `v[i]` reads, and `v[i] = x` / `v[i] op= x` writes, in C's memory, bounds-checked at the `[`;
  - `v.len` gives the count;
  - `for x of v` loops over the elements;
  - C's own integers are read widened, and written narrowed, panicking where C's type can't hold the value.
- **A view's methods:**
  - `v.slice(from, to)` panics out of bounds;
  - `v.to_array()` copies the elements into a new array;
  - `m.copy_from(xs)` panics on lengths that differ, and on an element C's integer can't hold, at the array.
- **Views from C:** `direct` and `realtime` callbacks taking views, called from C's threads too, run as compiled from the MIR.
- **`CPtr.null`** is C's NULL.
- **`extern union`s:**
  - a literal is zeroed bytes with its one field written;
  - a field is read and written at the union's start;
  - `u.debug()` is `<union>`.
- **The interpreter** runs none of this. A program holding a C handle or a view, or building a union, needs the system, after any call of C or `$os`, which is reported first. It is never run.
- **What stays a gap:** `--shared` libraries and exports, an `extern fun … = …` that C calls, and indexing through a type's own `index`.

### Must NOT Do
- No change to codegen's output, the default build, the runtime, the checker's rules, linking or the `ffi` permission.
- No new crate, `unsafe`, E-code or runtime function.

## DESIGN
- **Judgement calls, for review:**
  1. **A view's MIR type keeps two things.** It keeps its checker name (`MutView<c_long>`), which compiled code reads back through the type table it already has for structs, so C's element width survives. It also keeps its element as Lugha sees it (`i64`), for the MIR's own place typing. The MIR itself never learns C's widths.
  2. **A view's element is a place's index step,** as an array's is. Reads, writes, `op=` and `for … of` reuse the MIR's array lowering. Compiled code turns the step into a checked address in C's memory, never copying, since nothing shares C's memory.
  3. **A view's `slice` reuses `Rvalue::Slice`,** a string's, dispatched on the operand's type in compiled code. `to_array` and `copy_from` get rvalues of their own.
  4. **`copy_from` carries two places:** the method's name, for lengths that differ, and the array's, for a C integer too big, as the default build reports them.
  5. **A write into a view of C's integers** that C's type can't hold panics at the element's `[`. The default build panics at the written value. The MIR's assignment carries no place for its value, so the line and column can differ. No suite program reaches this.
  6. **The interpreter refuses** a program holding C's pointers or views, or building a union, as one that "needs the system". It can't hold C's memory, and a union's fields share bytes it doesn't model. This check comes after the call scan, so a program calling C still reports that call.
  7. **`CPtr.null` is a constant,** `Const::Null`, since it is a value known when compiling.
- **File sizes:**
  - `src/codegen/views.rs` grows to about 360 lines;
  - the two new files are about 120 lines each;
  - `src/mir/lower_data.rs` stays under 400 lines;
  - `src/mir/system.rs` stays about 110 lines.

## TESTS
- [ ] MIR tests:
  - `p.view(n, f)` lowers to `view` and a call of `f`;
  - `v[i]`, `v[i] = x` and `v.len` lower as an array's;
  - `slice`, `to_array` and `copy_from` print as their rvalues;
  - a union literal prints as its one field;
  - `CPtr.null` is `const null`;
  - a program with a view or a union needs the system;
  - `--shared`'s and `index`'s gaps stay unsupported.
- [ ] `codegen/from_mir` unit tests:
  - a view's index is bounds-checked against its count;
  - `p.view` checks alignment;
  - a view of `c_int` on x86-64 loads 4 bytes and widens;
  - a union's field is read at its start;
  - a union's debug form is `<union>`.
- [ ] Integration tests (`tests/mir_build_c.rs`), at `-O0` and `-O2` with objects counted, each matching the default build's stdout and exit code with `0 live`:
  - the OBJECTIVE's program (libc only);
  - a view's panics: out of bounds, null, misaligned, lengths that differ, each exiting 101 with the default build's stderr;
  - a package whose C calls a `realtime` callback taking `MutView<f32>`, and fills a struct holding a union.
- [ ] The sweep: every lowered program compiles and matches.

## ACCEPTANCE
- [ ] The sweep builds every lowered program, all matching on stdout, exit code, counting and stderr, at `-O0` and `-O2`.
- [ ] These pass:
  - `cargo test --lib codegen:: mir::`;
  - `--test mir_build --test mir_build_c --test mir --test comments --test emit_mir`;
  - the default build's own `--test c_memory --test c_sized --test c_arrays --test rings`;
  - `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean;
  - the default build's IR is unchanged (diffed over the suite).
- [ ] Records updated:
  - the spec's §11 row 387, "Changes" line and `--via` row;
  - CHANGELOG;
  - TODO;
  - `skill/SKILL.md`'s `milestone:`;
  - decision 248's record.

## NEXT, NOT IN THIS PRP
- `--shared` libraries and exports with `--via=mir` (`extern fun … = …`, `Held`, `--jni`, WebAssembly).
- The other 11 programs the MIR doesn't lower, indexing through `index` among them.
