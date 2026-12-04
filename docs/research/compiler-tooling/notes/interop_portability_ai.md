# Interop, portability, structural migration and AI-facing compiler tooling (as of Dec 2026)

Scope note: ~16 searches/fetches. Primary sources (go.dev blog, gopls docs, Rust blog/RFCs, Kotlin docs, Bytecode Alliance/WASI, Coccinelle/USENIX, Flutter/Dart docs, arXiv) preferred. Several sub-items came only from search snippets and are flagged.

## 1. Binding generators and checkers (cbindgen, bindgen, uniffi, diplomat, wasm-bindgen, jextract, SWIG, translate-c, JNI, WIT)

### Takeaway
The mature tools generate bindings and check them with layout assertions (bindgen) or version handshakes (uniffi); the strongest pattern is "generate bindings + run per-language fixture tests" (uniffi, Mozilla). None found that generates *round-trip tests for the user's own API* automatically. Since Lugha's compiler itself writes the C header, Kotlin/Java and wasm exports, it can emit layout/ABI assertions and a round-trip smoke test that the third-party tools can't.

### Cited Findings
- rust-bindgen emitted `#[test] bindgen_test_layout_<Type>` functions asserting `size_of`/`align_of`; since 0.70 it emits them as compile-time assertions so they run on cross-compiled and no_std targets. Drawback: bindings generated on one platform fail to compile on another (Linux-generated bindings broke Windows builds) — [bindgen issue #2787](https://redirect.github.com/rust-lang/rust-bindgen/issues/2787) (from search snippet; not opened)
- The `ctest` crate generates tests comparing Rust FFI declarations against the C headers (template exists in the crate) — [ctest on docs.rs](https://docs.rs/crate/ctest/latest/source/templates/test.rs) (snippet only)
- uniffi's testing approach: generate bindings for fixture libraries, then run a language-specific script that exercises the bindings — [uniffi_testing](https://docs.rs/uniffi_testing)
- uniffi_core has a compile-time check that the generated scaffolding matches the runtime version (a version check, not a true ABI check) — [uniffi_core source](https://arai.searchfox.org/firefox-main/source/third_party/rust/uniffi_core/src/lib.rs)
- Firefox's uniffi-bindgen-gecko-js keeps generated test bindings (async calls, interfaces) as regression tests — [searchfox](https://searchfox.org/firefox-main/source/toolkit/components/uniffi-bindgen-gecko-js/uniffi_bindings_tests/src)
- Diplomat targets C, C++, Dart, JS/TS and Kotlin (JNA); its own repo uses snapshot tests of generated code — [diplomat README](https://searchfox.org/firefox-main/source/third_party/rust/diplomat/README.md)
- jextract (FFM API, final in JDK 22 via JEP 454) parses headers with libclang and generates Java bindings; IBM warns generated bindings may not be portable across platforms because of C ABI differences, so run jextract on the target system — [Oracle jextract docs](https://docs.oracle.com/en/java/javase/22/core/call-native-functions-jextract.html); [IBM support](https://www.ibm.com/support/pages/node/7272590)
- WASI 0.3.0 released 11 June 2026; async moves into the Component Model (`async func`, `stream<T>`, `future<T>` in WIT; `wasi:io` removed); Wasmtime 46 enables it by default; wit-bindgen 0.46+ needed; 0.3.1 adds a map type (Aug 2026) — [wasi.dev P3](https://wasi.dev/releases/wasi-p3); [Bytecode Alliance](https://bytecodealliance.org/articles/WASI-0.3); [migration guide](https://component-model.bytecodealliance.org/design/migrating-to-p3.html)
- Broad 0.3 language support is "still landing"; Rust has `wasip3` crate — [wasi.dev](https://wasi.dev/releases)

### Inferences
- Lugha's exports go the other way from bindgen/jextract (Lugha -> C/Kotlin/wasm, like cbindgen/uniffi/diplomat). Its advantage: one compiler knows both sides' layouts per target, so it can emit (a) `_Static_assert(sizeof/offsetof)` lines in the generated `.h` per target, avoiding bindgen's "generated on Linux, broke on Windows" failure; (b) a generated C/Kotlin round-trip smoke test calling each export with sample values. That would be a differentiator; no surveyed tool does (b) for user APIs.
- The `wasm32-unknown-unknown` "imports nothing" export model is a core-wasm ABI; a WIT/component output is a separate, larger project now that WASI 0.3 is stable but language support is still uneven.

### Gaps
- Did not verify cbindgen, SWIG, Zig translate-c, wasm-bindgen details (searches returned nothing usable). Did not find any tool that auto-generates round-trip tests of user exports — absence of evidence, not proof.
- No Kotlin/JNI-specific checker (e.g. JNI signature verification tooling) researched.

## 2. Portability checks: reporting "won't work on target X" before building/running

### Takeaway
The best-established patterns are: (a) the compiler checks that every per-platform declaration has an implementation for every declared target (Kotlin `expect`/`actual`), (b) the compiler checks that conditional-compilation names/values are known (Rust check-cfg, stable since 2024), and (c) running the checker once per target configuration (Go's `go fix`/`vet` per GOOS/GOARCH). Lugha already has the hostless-wasm E0515 check; generalising it to a "check for all targets" mode fits these patterns.

### Cited Findings
- Kotlin: the compiler ensures every `expect` in common code has an `actual` in all targeted platform source sets; errors name the platform ("for JVM", "for Native") — [Kotlin docs](https://kotlinlang.org/docs/multiplatform/multiplatform-expect-actual.html)
- Pitfall: gaps for one target (often iOS) stay hidden until that target is built, and the IDE can miss what the compiler catches in intermediate source sets — [Kotlin Slack thread](https://slack-chats.kotlinlang.org/t/522478/i-m-getting-an-error-when-building-for-the-ios-simulator-on-); [coddykit course](https://www.coddykit.com/courses/learn_kotlin_multiplatform/common-mistakes-compiler-errors-11684660) (community sources)
- Rust `--check-cfg` stabilized April 2024 (rust#123501); `unexpected_cfgs` warns on unknown cfg names/values; Cargo declares custom cfgs under `[lints.rust.unexpected_cfgs]` — [Rust blog, 2024-05-06](https://blog.rust-lang.org/2024/05/06/check-cfg.html); [rustc book](https://doc.rust-lang.org/rustc/check-cfg.html)
- Go 1.26 `go fix` runs one build configuration at a time; running it with different GOOS/GOARCH gives broader coverage — [Go blog, 2026-02-17](https://go.dev/blog/gofix)
- jextract bindings may be non-portable across platforms (ABI) — [IBM](https://www.ibm.com/support/pages/node/7272590)

### Inferences
- A lughac "check against all targets" (or `--target=all` on `check`) that reports per-target diagnostics (E0515-like: "`std.x.y` is not available on wasm32 / Windows lockdown refuses processes") would combine the Kotlin model (completeness per target) with Go's per-config run, without Rust's weakness that `cargo check --target` must be run per triple. Because Lugha's std is embedded and the compiler knows target capabilities, the availability facts can be data on std items rather than per-call-site cfgs.

### Gaps
- Did not gather sources on Rust's wasm32-unknown-unknown std returning "unsupported" at runtime, Flutter/Dart platform checks (`dart:io` on web), Go build-constraint `vet` behaviour beyond the blog, or Zig cross-compilation errors. Commonly known but uncited here.

## 3. Structural search and automated migrations

### Takeaway
What scaled were migrations that (1) library authors declare next to the deprecated API and (2) a semantic (type-aware) tool applies safely: Go's `//go:fix inline` (18,000+ changelists at Google), Dart/Flutter `fix_data.yaml`, OpenRewrite recipes (3,500+), Coccinelle in Linux (6,000+ commits). Syntax-only rewriters (gofmt -r, Comby) are described as needing close review. A canonical formatter is a prerequisite these tools rely on (rewrite then reformat).

### Cited Findings
- `//go:fix inline` (Go 1.26; blog 10 March 2026): the author annotates a function/const/type alias; `go fix` replaces each call with the body, handling side effects, evaluation order, shadowing, unused vars; skips functions with `defer`; conservative. Used to prepare >18,000 changelists in Google's monorepo; Google's Java/Kotlin/C++ equivalents "eliminated millions of calls to deprecated functions." Contrasted with `gofmt -r`, whose arbitrary rewrites "need to be watched closely" — [Go blog: inliner](https://go.dev/blog/inliner)
- Go 1.26 rewritten `go fix` (blog 17 Feb 2026): modernizers (any, minmax, rangeint, stringscut, mapsloop, newexpr, inline …); fixes only offered in files whose go.mod version supports the feature; vet and fix share one analysis framework (analyzers separate from drivers: go vet, gopls, staticcheck, Tricorder); fix analyzers must be safe to apply automatically; conflicting fixes skipped with warning; generated files skipped — [Go blog: gofix](https://go.dev/blog/gofix)
- Explicit AI motivation: Go team found in Dec 2024 that LLM assistants wrote old-style Go and some denied newer features existed; modernizers aim to update the open-source corpus future models train on — [Go blog: gofix](https://go.dev/blog/gofix)
- Dart/Flutter data-driven fixes: `lib/fix_data.yaml` per package, list of transforms (rename, etc.), applied by `dart fix` and IDE; recommendation to add data when the API is first deprecated. Sources conflict on whether non-Flutter packages are supported — [Flutter wiki](https://www.github.com/flutter/flutter/wiki/Data-driven-Fixes); [Dart SDK design doc](https://dart.googlesource.com/sdk/+show/stable/pkg/analysis_server/doc/implementation/data_driven_fixes.md)
- OpenRewrite: Lossless Semantic Tree keeps comments, formatting and types; >3,500 recipes; vendor (Moderne) pitches recipes as deterministic tools for AI agents; anecdote of a model without code-intelligence tools "declaring success" after only bumping dependencies — [OpenRewrite LST docs](https://docs.openrewrite.org/concepts-and-explanations/lossless-semantic-trees); [Moderne talk, OSFF Toronto 2026](https://hosted-files.sched.co/osfftoronto2026/d4/Moderne%20-%20DevTools%20or%20Agent%20Tools.pdf) (vendor claims)
- Coccinelle: >6,000 Linux commits (900 by maintainers), 59 semantic patches in-tree (USENIX ATC 2018); the 2008 EuroSys study updated >93% of 5,800 driver files completely — [USENIX ATC'18](https://www.usenix.org/conference/atc18/presentation/lawall); [EuroSys'08](https://homes.cs.aau.dk/~rrh/pubs/eurosys08.pdf)

### Inferences
- For Lugha (a language that already ships breaking changes per version, with a canonical formatter and full checker): a `lughac fix` that applies (a) compiler-shipped migrations between language versions (like `cargo fix --edition`/Go modernizers, gated by the program's declared language version) and (b) author-declared `@fix inline`-style forwarding on std/package items, is the best-evidenced design. The Go "facts + analyzers + many drivers" split maps onto lughac's checker feeding CLI, LSP code actions and an MCP tool.
- The Go team's AI rationale applies doubly to a small new language with little training data: migrations keep agent-written code current, and `lughac skill` could point to them.

### Gaps
- No sources fetched for Comby, ast-grep, Semgrep autofix, Scalafix, `cargo fix --edition` mechanics/adoption. ast-grep search returned nothing relevant.

## 4. Compiler/LSP interfaces for AI coding assistants

### Takeaway
Exposing language-server facts to agents via MCP is now mainstream (gopls built-in MCP, Serena, native LSP tools in Claude Code since Dec 2025), but measured gains are modest: the one controlled SWE-bench ablation found +2 pts resolution and ~6% fewer turns. Evidence is stronger that structured compiler diagnostics drive repair loops (RustAssistant ~74% on real Rust compile errors).

### Cited Findings
- gopls ships an experimental built-in MCP server: "attached" mode shares an editor's LSP session (sees unsaved buffers, `gopls serve -mcp.listen`), "detached" mode `gopls mcp` over stdio; model instructions printed by `gopls mcp -instructions` and deliberately not forced on clients; claims to do nothing gopls doesn't do in an IDE and generally not write to the source tree (asks client to apply edits). Docs and code disagree on flag syntax — [gopls MCP docs](https://go.dev/gopls/features/mcp)
- Serena: MCP server giving agents symbol-level tools (find_symbol, find_referencing_symbols, insert_after_symbol) over LSP or a JetBrains backend; maintainers say little benefit on small tasks or from-scratch code — [oraios/serena](https://pkg.go.dev/github.com/oraios/serena) (via mirror/fork READMEs)
- SWE-Master (arXiv 2602.03411, Feb 2026): adding pyright-backed LSP tools raised MiniMax-M2.1 on SWE-bench Verified from 68.4% to 70.4% and cut average turns 82 -> 77; authors summarise LSP as improving efficiency "with minimal impact on task success rates" — [arXiv 2602.03411](https://arxiv.org/html/2602.03411v1)
- A terminal-agent paper (arXiv 2603.05344) built six LSP-backed symbol tools, arguing per-language parsers are infeasible — [arXiv 2603.05344](https://arxiv.org/pdf/2603.05344)
- Native LSP in major agents (Claude Code, Kiro CLI) only since Dec 2025 (blog, secondary) — [dev.to](https://dev.to/empiree/lsp-for-ai-coding-agents-the-protocol-your-agent-isnt-using-yet-1l33)
- RustAssistant (2023, Microsoft): LLM + rustc diagnostics loop fixes real compile errors with ~74% peak accuracy — [arXiv 2308.05177](https://arxiv.org/abs/2308.05177)
- VERT (2024) categorises rustc errors (syntax/typing/domain) and uses help suggestions in repair; AdaTrans (2026) maps specific error codes (e.g. E0597) to repair strategies; ComBench (2026) benchmarks repo-level compile-error repair, single-shot vs OpenHands agent — [VERT](https://arxiv.org/pdf/2404.18852); [AdaTrans](https://arxiv.org/pdf/2606.31706); [ComBench](https://arxiv.org/pdf/2603.27333) (snippets; figures not verified)

### Inferences
- Lugha already has the ingredients agents benefit from most per this evidence: stable error codes with `lughac explain` pages, JSON diagnostics from one record, and `lughac skill`. Error codes mapped to repair strategy (AdaTrans) suggests making each explain page end with a machine-usable "how to fix" and attaching fix-its (suggested edits) to JSON diagnostics.
- An MCP mode for `lughac lsp` (gopls-style, detached + attached) is cheap given the existing LSP, but expected gains for agents are modest unless it exposes things a model can't get from grep: types of expressions, per-target availability, the skill/explain pages, and applying `lughac fix`. For a low-training-data language, giving the model the spec/skill on demand may matter more than navigation tools (inference, not measured).

### Gaps
- No rust-analyzer MCP effort details found. No study specifically measuring "LLM-friendly error messages" or MCP vs CLI for a new/low-resource language. No study isolating the effect of JSON vs human diagnostics.

## 5. Documentation generators with semantic badges; doctests

### Takeaway
rustdoc's `doc(cfg)` "Available on X only" badges are the reference design, but stabilization was still a 2025H2 project goal (RFC 3631) and status was unconfirmed in my sources. Lugha, which knows each std item's per-target availability in the compiler, could emit such badges automatically.

### Cited Findings
- RFC 3631: `#[doc(auto_cfg)]` derives badges like "Available on (Windows or Unix) and non-Unix only" from cfgs, with `auto_cfg(show/hide)`; rustdoc may simplify to "available on Windows only" — [RFC 3631](https://rust-lang.github.io/rfcs/3631-rustdoc-cfgs-handling.html)
- 2025H2 Rust project goal: final step to stabilise doc_cfg so readers need not read source to find when an item is available — [project goal](https://rust-lang.github.io/rust-project-goals/2025h2/rustdoc-doc-cfg.html)
- `doc_auto_cfg` was merged back into `doc_cfg` on nightly — [users.rust-lang.org](https://users.rust-lang.org/t/doc-auto-cfg-is-gone-what-am-i-supposed-to-do/135070)
- docs.rs sets `docsrs` cfg; rustdoc sets `doc`/`doctest` — [HackMD note](https://hackmd.io/ZMXB_pj0RwqGWyaYrdrrgA) (informal)

### Inferences
- Badges for Lugha should come from the same source as the portability check in §2 (one availability table per std item/target), so docs, LSP hover, `check --target` and the skill never disagree.

### Gaps
- Not researched: pkg.go.dev (GOOS badges / "Redistributable license", doc examples as tests), HexDocs, docs.rs multi-target builds, doctest runners (rustdoc, Go `Example` funcs, Elixir doctests). Rust doc_cfg stable-release status unconfirmed.
