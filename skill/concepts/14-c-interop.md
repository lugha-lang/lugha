---
title: C interop
prerequisites: [values-and-types, functions, structs-and-enums, match-and-patterns, errors, collections, interfaces, generics, capabilities, tasks-and-scopes, channels-and-actors, modules-and-packages]
summary: Calling C: extern functions and types, linking libraries, blocking calls, callbacks, views and the ffi grant.
---

# C interop

## The idea

Lugha calls C directly. An `extern fun` declares a C function with Lugha
types, and the call goes straight to C with no wrapper to write. A C
library is linked by listing it in `lugha.toml`. C code can do anything the
process can, so a package may run C only when the program grants it, and
the program vouches for what C does.

## Example

```lugha
extern fun puts(s: string): i32;
extern fun strlen(s: string): u64;
extern fun sqrt(x: f64): f64;
extern fun abs(n: i32): i32;

fun main(console: Console) {
    puts("hello from C");
    console.println("{strlen("lugha")} {sqrt(2.0)} {abs(-7)}");
}
```
```output
hello from C
5 1.4142135623730951 7
```

## Rules

- **Declaring:** `extern fun name(params): R;`, named exactly as in C, with
  Lugha types for C's:
  - `i8`…`i64`, `u8`…`u64`, `f32`, `f64` and `bool` are the C types of that
    size;
  - `string` is a `const char *` valid during the call;
  - an array `T[]` of numbers is a pointer to its first item, with the
    length passed as its own argument; `mut xs: T[]` lets C write the items.
  - `c_long`, `c_ulong`, `c_size`, `c_ssize`, `c_intptr` and `c_uintptr`
    are C's `long`, `size_t` and kin, at C's width on each target (`long`
    is 4 bytes on 32-bit and Windows): `extern fun strlen(s: string):
    c_size;`. Lugha code sees them as `i64` (`u64` for the unsigned ones);
    a value too big for C's width panics. Written only where Lugha meets C
    (E0488), and as a view's element: `p.view(1, fun(v: View<c_size>): i64
    = v[0])` reads a `size_t` C keeps in memory.
- **Text from C:** an extern may return `string` (copied, invalid UTF-8
  replaced) or `Option<string>` when C may return `NULL`.
- **Handles:** `extern type Window;` declares an opaque C pointer type, used
  only through externs. `Option<Window>` allows `NULL`.
- **Structs by value:** `extern struct Point { x: f64, y: f64 }` has C's
  layout and may cross to C by value.
- **Linking** a library or C files is set in `lugha.toml`:
  ```toml
  [link]
  libs = ["sqlite3"]
  pkg-config = ["gtk4"]
  c = ["glue.c"]
  ```
  Building for another platform, `LUGHA_LIBS_<TARGET>` (the triple in
  capitals, `-` as `_`) names the folders holding `libs` built for it:
  `LUGHA_LIBS_AARCH64_LINUX_ANDROID=/home/me/x/arm64`; and
  `LUGHA_INCLUDE_<TARGET>` the folders holding the headers the `c` files
  include: `LUGHA_INCLUDE_AARCH64_LINUX_ANDROID=/home/me/x/include`.
- **Blocking calls:** `extern blocking fun` marks a C function that may take
  a while (a database query, a blocking read). It runs on a helper thread
  while its task waits, so other tasks keep running.
- **Callbacks:** a function parameter is a C function pointer, and says how
  C's call runs it:
  - `cb: direct fun(i64, data)` runs during C's call, and may not wait;
  - `cb: spawned fun(i64, data)` starts a task in the registering scope on
    each call, so it may wait; it needs `data` and returns nothing;
  - `cb: realtime fun(…)` is a `direct` callback the compiler checks never
    allocates or waits, for audio and other real-time threads.
  The `data` parameter carries the closure's captures as C's `void *`
  user data, and `release` frees them when C is done. A callback with
  `data` stops when its scope ends.
- **Views:** a callback may take `View<T>` (read) or `MutView<T>` (write) to
  work on C's buffer in place, bounds-checked, without copying. A view never
  outlives the call.
- **C calling Lugha by name:** an `extern fun` with a body is a Lugha
  function C calls, `extern fun add(a: i64, b: i64): i64 = a + b;` (renamed
  with `extern "c_name" fun …`). It takes and gives what an extern does;
  a `string` it returns is C's own copy, freed with `free()`. It runs as a
  task while C waits, so it may use scopes and channels. It may take
  capabilities as `main` does (`extern fun save(fs: Fs, path: string)`):
  the runtime makes them, and C passes only the rest. `lughac build --shared lib.la` makes `liblib.so` (and
  `lib.h`) from a file with such functions and no `main`. `lib.h` asserts
  each extern struct's size, alignment and field offsets, and the width of
  `long`, `size_t`… it uses, for the target it was built for: C compiling
  it elsewhere stops with `lib.h was written for x86_64-unknown-linux-gnu:
  Span is laid out differently here`. Use the header built beside the
  library you link (rebuild with `--target`), never another target's.
- **Bytes across an export:** `extern fun sum(data: u8[]): i64` is C's
  `sum(const uint8_t *data, size_t data_len)`, a copy; a `u8[]` or
  `Option<u8[]>` result is `LughaBytes { uint8_t *data; size_t len; }`,
  C's to `free(data)`, `data` `NULL` only for `None`. Kotlin sees
  `ByteArray` (`ByteArray?`), Java `byte[]`.
- **Lugha values C keeps between calls:** an export returns
  `Held.new(value)` as a `Held<T>` (`T` sendable); C gets a `LughaHeld`
  (`uint64_t`, Kotlin's `Long`), passes it back to later calls, where
  `h.value()` reads the value, and frees it with
  `lugha_held_release(h)` (Kotlin's `Words.releaseHeld(h)`). A released
  or wrong handle panics instead of reading freed memory. Not in
  WebAssembly modules (E0515).
- **Work that outlives a call:** C opens a scope, `LughaScope s =
  lugha_scope_open();` (Kotlin's `Words.openScope()`), and passes it to
  an export taking `s: Scope`; tasks and actors `s.spawn(…)` starts there
  keep running between calls. A task can own what isn't sendable while C
  holds a `Held<Sender<…>>` to talk to it. `lugha_scope_close(s)`
  (`Words.closeScope(s)`) cancels and waits for them, answering `NULL` or
  the first failure's text. Not in WebAssembly modules (E0515).
- **WebAssembly for a host that gives nothing:** `lughac build --shared
  --target=wasm32-unknown-unknown lib.la` makes `lib.wasm`, which imports
  nothing and exports the same functions and `memory`. The host calls one
  at a time, and a panic traps the call (`defer`s don't run). An export
  can't reach tasks, scopes, channels, waits, printing, the operating
  system, or `blocking` C (E0515); a `[link] c` file is compiled in and
  can export names the host needs with `__attribute__((export_name("…")))`.
- **Kotlin and Java (Android apps too):** `lughac build --shared --jni
  com.example.Words lib.la` also writes `com/example/Words.kt`, an `object`
  whose methods are the exports (`word_count` is `Words.wordCount`;
  `--jni-lang java` writes a Java class). A panic reaches the caller as
  `Words.Panic`. Unsigned integers and extern structs can't cross (E0487);
  bytes are a `ByteArray`.
- **The `ffi` grant:** a dependency that declares `extern` items or has a
  `[link]` table builds only with `allow = ["ffi"]` in the program's
  `lugha.toml`.
- **What C must not do:** keep a pointer to Lugha's memory (a string or an
  array) after the call returns. Copy what C must keep.

```lugha
extern type Db;
extern struct Size { w: i32, h: i32 }

extern fun db_open(path: string): Option<Db>;
extern blocking fun db_query(db: Db, sql: string): i32;
extern fun db_close(db: Db);
extern fun window_size(): Size;
extern fun on_row(db: Db, cb: direct fun(i64, data), user: data);
extern fun on_change(db: Db, cb: spawned fun(i64, data), user: data, free: release);
extern fun on_audio(cb: realtime fun(MutView<f32>, data), user: data);

fun main(console: Console) {
    // Declarations only: a real program links the library with [link].
    console.println("declared");
}
```

## Mistakes

- **A callback that doesn't say how it runs** is E0435: write `direct`,
  `spawned` or `realtime` before `fun`.

```lugha error E0435
extern fun on_tick(f: fun(i64, data), user: data);

fun main() {}
```

- **A type C can't take,** such as a Lugha struct or a `Map`, is E0409:
  use an `extern struct` or a handle.

```lugha error E0409
struct Point { x: f64, y: f64 }

extern fun draw(p: Point);

fun main() {}
```

- **A `realtime` callback that allocates** (a string, an array, a capturing
  closure) is E0482, naming what it does.

```lugha error E0482
extern fun on_audio(cb: realtime fun(MutView<f32>, data), user: data);

fun main() {
    on_audio(fun(out: MutView<f32>) {
        let label = "frame {out.len}";
    });
}
```

## Exercises

1. Declare `getpid` from libc (`extern fun getpid(): i32;`) and print the
   process id.
2. Write the externs for a small C library of your own in `glue.c`, link it
   with `c = ["glue.c"]`, and call it.
3. Declare a C function taking a `direct` callback with `data`, and pass it
   a closure that sends each value it gets on a channel.
