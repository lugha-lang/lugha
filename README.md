<p align="center">
  <img src="editors/vscode/icons/lugha.svg" alt="The Lugha icon: a baobab tree in front of the sun" width="128">
</p>

<h1 align="center">Lugha</h1>

<p align="center"><b>A language that doesn't get in your way, but still has your back.</b></p>

---

*Lugha* is the Swahili word for "language". It is a small programming language I am building. You
write your program in a file that ends in `.la`. Then `lughac`, the Lugha compiler, turns it into a
program your computer can run on its own.

```lugha
fun fib(n: i64): i64 =
    if n < 2 { n } else { fib(n - 1) + fib(n - 2) };

fun main(console: Console): i32 {
    console.println(fib(30));
    0
}
```

```console
$ lughac run fib.la
832040
```

## How it started

The first version of Lugha could do one thing. It could work out a sum inside `main`, like this:

```lugha
fun main(): i32 { 2 + 3 * 4 }
```

The program did the maths and quit with the answer, 14. That was all.

Then I added one small piece at a time: variables and loops, then structs and arrays, then enums,
modules, generics, closures and much more. Lugha is now on its seventeenth version.

Today it is big enough to build [Rapidkoi](https://github.com/kithinjibrian/rapidkoi), a browser for
apps. In Rapidkoi, apps don't decide what they take from you. You decide what they get. Rapidkoi is
written in Lugha.

<p align="center">
  <img src="https://raw.githubusercontent.com/kithinjibrian/rapidkoi/main/docs/screenshot.png" alt="Rapidkoi's new tab" width="720">
</p>

## What it is like

### Every value is your own

When you give a value a new name, you get your own copy. Changing the copy never changes the
original.

```lugha
struct Point { x: i64, y: i64 }

fun main(console: Console): i32 {
    let a = Point { x: 1, y: 2 };
    let mut b = a;
    b.x = 9;
    console.println(a);
    console.println(b);
    0
}
```

```console
Point { x: 1, y: 2 }
Point { x: 9, y: 2 }
```

Copies are cheap. Two copies of an array share the same memory until one of them changes. When you
really do want two names for one thing, you put it in a box called `Ref`, and the type shows it.

### Mistakes are caught early

`lughac` checks your program before it runs. When something is wrong, it says where, and often how
to fix it:

```console
$ lughac check push.la
error[E0501]: cannot call `mut self` method `push` on `xs`: it is not mutable
  --> push.la:3:5
  |
2 |     let xs = [1, 2, 3];
  |         -- declared here
3 |     xs.push(4);
  |     ^^
  |
  = help: make it mutable: `let mut xs`

For more about E0501, run `lughac explain E0501`.
```

Some mistakes can only show up while the program runs. Reading past the end of an array is one. A
number that grows too big to fit is another. Lugha never lets these slip by quietly. It stops the
program and tells you what happened and where:

```console
panic: index out of bounds: the length is 3 but the index is 5 at oob.la:3:15
```

### Doing many things at once

`spawn` runs a function next to the rest of your program. An *actor* is a value that answers
messages one at a time, so two parts of your program can never change it at the same moment.

```lugha
actor Counter {
    count: i64,
    fun add(mut self, n: i64) {
        self.count += n;
    }
    fun get(self): i64 = self.count;
}

fun work(c: Counter, n: i64) {
    c.add(n);
}

fun main(console: Console) {
    let c = spawn Counter { count: 0 };
    let tasks = [spawn work(c, 1), spawn work(c, 2), spawn work(c, 3)];
    for t of tasks {
        t.join();
    }
    console.println("count = {c.get()}");
}
```

```console
count = 6
```

### Using C libraries

A lot of useful code is written in C. Lugha can call it directly. You write one line saying what
the C function looks like, and list the library in your project's `lugha.toml`. That is how
Rapidkoi draws its windows with GTK and keeps its data in SQLite.

## Things to know before you start

- **It is young.** Lugha changes as I learn what works. A new version can break programs written
  for the last one. There are only a few libraries so far.
- **It runs on Linux.** It works best on x86-64 computers. It can also build programs for ARM64,
  32-bit ARM, Macs, Windows and Android (64- and 32-bit), and WebAssembly modules (`--target=wasm32-unknown-unknown`).
- **It counts references.** Lugha frees memory for you as soon as nothing holds it. Values that
  hold each other in a loop through `Ref` boxes are never freed yet.
- **The safety checks are always on.** Every sum and every array index is checked, even in a fast
  (`-O2`) build. This costs a little speed.

## Try it

The easiest way to try Lugha is the [playground](https://lugha-lang.org/playground). You write a
program in your browser, press Run, and see what it prints. Nothing to install.

If you are new to Lugha, the [lessons](https://lugha-lang.org/learn) go one small idea at a time,
and the [examples](https://lugha-lang.org/examples) show whole programs you can open in the
playground.

## Download

Each [release](https://github.com/lugha-lang/lugha/releases) has `lughac` ready to run, one archive
per system, with nothing else to install for it:

| System | Archive |
|---|---|
| Linux, x86-64 (glibc 2.35+: Ubuntu 22.04, Debian 12, Fedora 36 or newer) | `lughac-<version>-x86_64-unknown-linux-gnu.tar.gz` |
| Linux, ARM64 | `lughac-<version>-aarch64-unknown-linux-gnu.tar.gz` |
| Mac, Apple Silicon (macOS 14.4+) | `lughac-<version>-aarch64-apple-darwin.tar.gz` |
| Windows 10+, x64 | `lughac-<version>-x86_64-pc-windows-msvc.zip` |
| Windows 11, ARM64 | `lughac-<version>-aarch64-pc-windows-msvc.zip` |

```sh
# Linux and Mac: check the download against SHA256SUMS, unpack, put the folder on PATH
sha256sum --ignore-missing -c SHA256SUMS            # on a Mac: shasum -a 256 --ignore-missing -c SHA256SUMS
tar xzf lughac-<version>-<system>.tar.gz
export PATH="$PWD/lughac-<version>-<system>:$PATH"
lughac run hello.la
```

On Windows, unzip it and add the folder to `PATH`. `gh attestation verify <file> -R lugha-lang/lugha`
proves a download was built by this repository's release workflow.

On Linux and a Mac, lughac still needs a C compiler to build your programs: `cc` on Linux
(`build-essential`, and `libssl-dev` for `std.tls` and `std.crypto`), Xcode's command-line tools
on a Mac (and `brew install openssl@3` for TLS). The Windows download needs nothing more: it
carries its own [zig](https://ziglang.org), which builds the programs, and its own OpenSSL, in
`zig/` and `openssl/` beside `lughac.exe`. To build with another zig, delete that `zig/` folder and
put yours on `PATH`.

The downloads aren't signed yet. On a Mac, one downloaded with a browser is stopped the first time
it runs: clear the mark once with `xattr -dr com.apple.quarantine lughac-<version>-aarch64-apple-darwin`,
or allow it in System Settings → Privacy & Security (one fetched with `curl` isn't marked). On
Windows, run `Get-ChildItem -Recurse | Unblock-File` in the unpacked folder; started from a terminal
it then runs without a prompt. Windows 11's Smart App Control, where it is on, refuses unsigned
programs outright: lughac can't run there until the downloads are signed.

## The `lughac` command

| Command | What it does |
| --- | --- |
| `lughac init [folder] [--lib]` | Start a new program, or a library |
| `lughac run prog.la` | Build a program and run it |
| `lughac build prog.la [-O2]` | Build a program you can share |
| `lughac check prog.la` | Look for mistakes without building |
| `lughac test` | Run the tests (functions marked `@test`) |
| `lughac fmt` | Lay out your code in the standard style |
| `lughac explain E0501` | Explain an error, with an example and the fix |
| `lughac skill [page]` | Read how to write Lugha, page by page (`--list`, `--search`, `--export`, `--install`) |

The [language specification](docs/specs/Language%20v17%20Specification.md) describes every rule,
with example programs. `lughac skill` is the readable guide built into the compiler, and
`lughac skill --install` puts it where Claude Code finds it (`--project` for one project), and
`lughac skill --export DIR` writes it as a skill folder to upload elsewhere, such as claude.ai.

## Editors

The VS Code extension in [`editors/vscode/`](editors/vscode) shows mistakes as you type. It also
completes names, jumps to where things are defined, renames, formats, and runs your tests.

```sh
cd editors/vscode && npm ci && npm run package
code --install-extension lugha-*.vsix
```

Other editors, such as Neovim, Helix and Zed, can start `lughac lsp`. In Neovim 0.11 or later:

```lua
vim.filetype.add({ extension = { la = "lugha" } })
vim.lsp.config("lugha", {
  cmd = { "lughac", "lsp" },
  filetypes = { "lugha" },
  root_markers = { "lugha.toml", ".git" },
})
vim.lsp.enable("lugha")
```

## Working on lughac

To build `lughac` on your own computer, you need Linux, a Mac with Apple Silicon (macOS 14.4 or
newer) or Windows on x86-64 or ARM64, Rust, LLVM 21 and a C compiler (zig on Windows).

```sh
# Linux: llvm-21-dev, a C compiler and libssl-dev
# Mac:   brew install llvm@21 openssl@3, and Xcode's command-line tools for cc
cargo install --path .
cargo test
cargo fmt --check && cargo clippy --all-targets -- -D warnings
```

On a Mac, programs build with Apple's `cc` and run on any Mac with macOS 14.4 or newer; a program
using `std.tls` or `std.crypto` links Homebrew's `openssl@3`, or the one
`LUGHA_OPENSSL_AARCH64_APPLE_DARWIN` names. Builds for other systems go through zig, as on Linux,
but only a Mac's own builds run there.

On Windows, lughac links LLVM statically from LLVM's own archive, and builds programs with zig
0.17 (there is no `cc`). In Git Bash, with Rust and Visual Studio's C++ build tools installed:

```sh
# LLVM 21.1.8's archive for your CPU (x86_64 or aarch64), unpacked to C:\llvm-21
curl -LO https://github.com/llvm/llvm-project/releases/download/llvmorg-21.1.8/clang+llvm-21.1.8-x86_64-pc-windows-msvc.tar.xz
mkdir -p /c/llvm-21 && tar -xJf clang+llvm-21.1.8-x86_64-pc-windows-msvc.tar.xz -C /c/llvm-21 --strip-components=1
# The archive names a static libxml2 it doesn't ship: build it with vcpkg, under both names
vcpkg install "libxml2[core]:x64-windows-static"     # arm64-windows-static on ARM64
cp "$VCPKG_ROOT/installed/x64-windows-static/lib/libxml2.lib" /c/llvm-21/lib/libxml2s.lib
cp /c/llvm-21/lib/libxml2s.lib /c/llvm-21/lib/xml2s.lib
export LLVM_SYS_211_PREFIX=C:/llvm-21 CARGO_BUILD_TARGET=x86_64-pc-windows-msvc   # aarch64-… on ARM64
cargo install --path . && cargo test
```

Programs built there run on Windows 10 and newer. A program using `std.tls` or `std.crypto` links
the OpenSSL that `LUGHA_OPENSSL_X86_64_PC_WINDOWS_GNU` (or `…_AARCH64_…`) names, built on Linux
with `sh tests/openssl.sh x86_64-pc-windows-gnu <folder>`. A program without `Fs` runs at Low
integrity, writing only its test's own folder, and so do the programs it starts: Git Bash's tools
can't start there.

The test programs live in [`tests/programs/`](tests/programs), one folder for each feature. A
test is a `.la` file with the output it should print next to it. To add one, add the files.

Each feature starts as a short plan in [`PRPs/`](PRPs). [`DECISIONS.md`](DECISIONS.md) records
each design choice and why it was made, and [`docs/CODE_STYLE.md`](docs/CODE_STYLE.md) says how the
code is written. [`TODO.md`](TODO.md) lists what comes next.

## License

[GPL-3.0](LICENSE).
