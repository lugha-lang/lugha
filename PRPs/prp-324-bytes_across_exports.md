## FEATURE: Bytes across an export: an exported function takes and returns `u8[]` and `Option<u8[]>`, as C's `LughaBytes` and Kotlin's `ByteArray`; a milestone of v18 (308)

**Status:** approved 2026-12-04; parameters changed to a pointer and a count, as callbacks take arrays (the user, 2026-12-04, during the build). Asked for by the user (2026-12-04), for Rapidkoi on Android: core holds an app's pictures and Kotlin draws them, so their bytes must cross (Rapidkoi's DECISION-116 and its request, `docs/specs/lughac-jni-bytes.md` there).

## OBJECTIVE
A library passes bytes to its host and takes them back:

```lugha
extern fun picture(n: i64): Option<u8[]> = if n == 0 { Some([137, 80, 78, 71]) } else { None };

extern fun checksum(data: u8[]): i64 {
    let mut sum = 0;
    for b of data {
        sum += b as i64;
    }
    sum
}
```

```kotlin
Pictures.picture(0)                         // ByteArray of 4 bytes
Pictures.picture(1)                         // null
Pictures.checksum(byteArrayOf(1, 2, -1))    // 258: -1 is the byte 255
```

C sees `LughaBytes picture(int64_t n);` and `int64_t checksum(const uint8_t *data, size_t data_len);`, with

```c
/* Bytes an export returns: data is malloc'ed (free it with free()),
   and NULL only for None. */
typedef struct LughaBytes { uint8_t *data; size_t len; } LughaBytes;
```

Today an export takes and returns numbers, `bool`, `char`, strings, handles, held values and scopes; `u8[]` is E0485 (and E0487 under `--jni`), so a host gets bytes only as base64 in a string or through a file.

## CONTEXT
- **Read first:** the spec's section 8, "Exported functions" and "Called from Kotlin or Java" (milestones 284, 286, 300, 303, 305); `src/check/exports.rs` (E0485, `CAN_CROSS`), `src/codegen/exports.rs` (how a string crosses: `lugha_rt_export_string`, a `malloc`ed copy out), `runtime/tasks/exports.c`; `src/driver/c_header.rs`, `src/driver/jni.rs` (`Kind`, E0487, `JAVA_TAKES`), `src/driver/jni_glue.rs`, `src/driver/jni_source.rs`; `src/check/hostless.rs` (E0515); the C ABI's struct passing per target (`c_abi*.rs`), which extern structs by value already use.
- **Creates:** C host cases beside the existing export tests, and cases in `tests/jni/`.
- **Changes:** the export checks (`u8[]` and `Option<u8[]>` cross both ways), the export codegen (copy in, copy out), the runtime (two small functions beside the string's), the header writer (`LughaBytes`), the JNI writer and glue (`byte[]`, `ByteArray`), the spec (section 8, §11, the change list), E0485's and E0487's pages, CHANGELOG, the skill's C-interop page.
- **Decisions:** decision 236's "Not now" deferred "arrays or bytes across an export"; this takes bytes only. Decision 236 (capabilities) and the held-values and scopes decisions are followed. No open decision applies.

## REQUIREMENTS

### Must Do
**What crosses**
- `u8[]` and `Option<u8[]>` as an exported function's parameter and its result, to C and, under `--jni`, to Kotlin and Java. Nothing else about arrays changes.

**C**
- **In:** a parameter is two of C's, `const uint8_t *name, size_t name_len`, as a callback takes an array. The bytes are copied into a new Lugha array at the call; C keeps its buffer, and Lugha never keeps C's pointer. `NULL` is `None` for `Option<u8[]>`, and the empty array for `u8[]` when the count is 0; `NULL` with a count above 0 panics, `panic: bytes from C: NULL with a length`.
- **Out:** a result is `LughaBytes`, `{ uint8_t *data; size_t len; }`, by value, written once in every library's header (as `LughaHeld` is): a `malloc`ed copy C frees with `free()`, as a string result is; `None` is `{ NULL, 0 }`, and an empty array is a non-`NULL` pointer with `len == 0`, so C can tell them apart.

**Kotlin and Java**
- `u8[]` is `ByteArray` / `byte[]`; `Option<u8[]>` is `ByteArray?` / a `byte[]` that may be `null`. Java's `byte` is signed: the bits are the same (255 is −1).
- **In:** the glue reads the array (`GetByteArrayElements`), passes it, and lets go of it after the call without writing back (`JNI_ABORT`). `null` where the export takes `u8[]` throws `NullPointerException`, as for a `String`.
- **Out:** the glue makes the array (`NewByteArray`, `SetByteArrayRegion`) and frees C's copy. A result longer than a Java array can be (2³¹ − 1 bytes) throws the class's `Panic`, `bytes too long for Java`, after freeing it.

**WebAssembly**
- A module's exports take a pointer and a count and return `LughaBytes` too, by wasm's C rules for a struct, as extern structs already cross there. The host reads and frees through the module's memory; nothing new is imported.

### Must NOT Do
- **Other arrays** (`i32[]`, `string[]`, structs): bytes are what hosts pass (pictures, files, messages); other arrays need a layout per element and a decision of their own.
- **Views or shared memory** across the door: each side owns its own copy, so neither keeps the other's memory past a call (section 7's rule for strings, kept).
- **Direct `ByteBuffer`s**, or pinning Java's array during the call (`GetPrimitiveArrayCritical`): Lugha code runs and may wait during the call, which critical regions forbid.
- **A cap on size** beyond Java's own array limit and memory: a host that wants one checks the length itself.

## DESIGN
- **Runtime:** `lugha_rt_export_bytes_in(data, len) -> u8[]` (the copy, and the `NULL`-with-a-length panic) and `lugha_rt_export_bytes_out(arr) -> LughaBytes` (a `malloc`ed copy, at least one byte allocated so an empty array's pointer isn't `NULL`), beside `lugha_rt_export_string` in `runtime/tasks/exports.c`.
- **Codegen:** an export's `u8[]` parameter is C's pointer and count, split as a callback's array is (`c_arrays`), and copied on entry; `Option<u8[]>` tests the pointer first. A result is the `LughaBytes` struct, lowered by the target's struct rules (as an extern struct by value is). A result is converted with `bytes_out`, `None` being `{ NULL, 0 }`. A Lugha caller of the same function calls its Lugha body, as today, with no copy.
- **Checker:** `crosses_from_c` and `crosses_into_c` accept `u8[]` and `Option<u8[]>`; `CAN_CROSS` and E0485's help name them. No new code.
- **Header:** `typedef struct LughaBytes { uint8_t *data; size_t len; } LughaBytes;` after `LughaScope`, with its comment.
- **JNI:** `Kind::Bytes` and `Kind::OptBytes`: Kotlin's `ByteArray` and `ByteArray?`, Java's `byte[]`, JNI's `jbyteArray`. The glue converts as above; `JAVA_TAKES` and E0487's page name them. `Option<u8[]>` is allowed as a result (unlike `Option<string>` today, which this leaves as it is).
- **Diagnostics:** no new code. E0485 and E0487 accept more; their pages say so.
- **Security:** bytes from C or Java are copied, their length C's to say (as a string's end is), and never kept as a pointer. No `unsafe` in lughac, no new dependency.
- **Decisions made in discovery (mine, for review):**
  1. **A pointer and a count in, `LughaBytes` out** (the user's choice, 2026-12-04, over one struct both ways): parameters follow the rule callbacks already have for arrays (`const T *, size_t`); a result needs one value, so it is a struct, as C libraries return a buffer and its size.
  2. **`NULL` is `None`**, and an empty result is never `NULL`: C can tell `None` from empty, as Kotlin tells `null` from an empty `ByteArray`.
  3. **Freed with `free()`**, as a string result is: one rule for C.
  4. **Copies, not views:** section 7's rule that neither side keeps the other's memory; a picture of a few MB is copied in well under a millisecond.
  5. **`GetByteArrayElements` with `JNI_ABORT`** to read Kotlin's array, not `GetPrimitiveArrayCritical`: the export runs Lugha code and may wait, which a critical region forbids.
  6. **WebAssembly included**, since its exports are C's; an export reaching a host stays E0515 as before.
  7. **Bytes only, not every array.**

## TESTS
- [ ] `src/check/exports.rs`: `u8[]` and `Option<u8[]>` cross as a parameter and a result; `i32[]` and `Option<i32[]>` stay E0485 with the new help.
- [ ] C host (beside the export tests): bytes in and out, 0 bytes, 4 MB, `Option` `NULL` in and `None` out, an empty result is non-`NULL` with `len == 0`, `NULL` with a length panics (exit 101, the message), C's buffer unchanged after the call, the result freed with `free()` under the leak report (`LUGHA_RC_REPORT`).
- [ ] `tests/jni/` (Kotlin and Java): `ByteArray` in and out, signed bytes (−1 is 255), `null` for `Option` both ways, `null` for `u8[]` throws `NullPointerException`, an empty array stays empty, not `null`.
- [ ] A `tests/c_sized.rs`-style cross run on 32-bit ARM (`size_t` is 4 bytes there) and a `tests/wasm.rs` build of an export taking and returning bytes.
- [ ] The header lists `LughaBytes`.

## ACCEPTANCE
- [ ] Rapidkoi's bridge can export `picture(app, n): Option<u8[]>` and Kotlin draws what it returns (checked from Rapidkoi, after release).
- [ ] `cargo test --lib` and the touched integration tests pass; `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean; the branch's CI is green.
- [ ] Spec (section 8, §11, the change list), E0485 and E0487 pages, CHANGELOG, the skill updated.
