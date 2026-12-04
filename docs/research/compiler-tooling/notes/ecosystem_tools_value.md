# Compiler-integrated developer tools across language ecosystems: what ships, what is used, what is valued

Research date: 2026-12-04. 15 tool calls. Items marked "(background, not verified this session)" come from the researcher's prior knowledge and were not fetched. They have no source link and should be checked before they are relied on.

## Go: what ships in `go` / x/tools, and what the Go Developer Surveys say

### Takeaway
Go's newest big tooling investment is a unified analysis framework. One set of analyzers runs in `go vet`, `go fix` and gopls. Go 1.26 (Feb 2026) rewrote `go fix` around "modernizers" and added `//go:fix inline`, which lets library authors ship migrations for their own APIs. The 2025 survey (published Jan 2026) has no per-tool usage figures for vet, fix, govulncheck, pprof or the race detector. What it does show is that "following best practices/idioms" (33%) and "finding trustworthy modules" (26%) are top frustrations, and that 15–25% of respondents often look up the docs for basic `go` subcommands.

### Cited Findings
- Go 1.26 ships "a completely rewritten go fix subcommand" built on "dozens of analyzers" (modernizers), e.g. `minmax`, `rangeint`, `stringscut`, `newexpr`. `go fix ./...` edits in place; `-diff` previews. Fixes to generated files are discarded. Modernizers apply only to files whose Go version allows the newer feature. — [Go Blog: Using go fix to modernize Go code (17 Feb 2026)](https://go.dev/blog/gofix)
- "The go vet and go fix commands have converged and are now almost identical in implementation". Vet analyzers must have few false positives; fix analyzers must produce fixes that are safe to apply. The same modernizers run in gopls for live feedback. — [go.dev/blog/gofix](https://go.dev/blog/gofix)
- Conflicting fixes are merged by three-way merge and textual conflicts are skipped with a warning. Running it "twice is usually enough" to reach a fixed point. — [go.dev/blog/gofix](https://go.dev/blog/gofix)
- "Self-service" paradigm: library authors define modernizations for their own APIs. Go 1.26 previews this as an "annotation-driven source-level inliner" (`//go:fix inline`). Plans: load modernizers dynamically from source trees and run them securely; generalize control-flow checkers so users can annotate their own code (e.g. "a file is closed after it is opened"); bring staticcheck analyzers into the go command from Go 1.27. — [go.dev/blog/gofix](https://go.dev/blog/gofix)
- `//go:fix inline` marks a deprecated function, constant or type alias so that callers are rewritten to its replacement (example: `ioutil.ReadFile` → `os.ReadFile`). — [Go Blog: //go:fix inline and the source-level inliner (10 Mar 2026)](https://go.dev/blog/inliner); [Go 1.26 release notes](https://go.dev/doc/go1.26)
- 2025 Go Developer Survey: run Sept 9–30, 2025; 5,379 responses; results published 2026-01-21. — [Go Blog: survey2025](https://go.dev/blog/survey2025)
- 2025 survey: apart from `go test`, 15–25% "often needed to review documentation" for core subcommands (`build`, `run`, `go mod`), because of flags, options and the help system ("Accessing the help is painful"). — [go.dev/blog/survey2025](https://go.dev/blog/survey2025)
- 2025 survey: 33% chose "Ensuring our Go code follows best practices / Go idioms" as a top-3 frustration. Many want official guidance plus tooling that enforces it. The Go team's answer is analyzers that surface guidance in the IDE. — [go.dev/blog/survey2025](https://go.dev/blog/survey2025)
- 2025 survey: 26% named "Finding trustworthy Go modules and packages" as a top-3 frustration. Respondents want quality signals on pkg.go.dev (stable version, number of users, last update). — [go.dev/blog/survey2025](https://go.dev/blog/survey2025)
- 2025 survey, editors: VS Code 37%, GoLand 28%, Zed 4%, Cursor 4%. — [go.dev/blog/survey2025](https://go.dev/blog/survey2025)
- 2025 survey, AI: 53% use AI tools daily for Go; 55% are satisfied with them (13% very). By comparison, 62% are "very satisfied" with Go itself. Top complaints: non-functional code (53%) and poor-quality code (30%). 17% mainly use agentic modes. Respondents were less keen on AI for reviewing others' code. — [go.dev/blog/survey2025](https://go.dev/blog/survey2025); [InfoWorld](https://www.infoworld.com/article/4121617/go-developers-mixed-on-ai-coding-tools-survey.html). Note: InfoWorld/Computerwoche cite 5,739 respondents vs the official 5,379.
- The 2025 survey post does not mention vet, fix, gopls, govulncheck, pprof or the race detector by name, so it has no per-tool usage data. — [go.dev/blog/survey2025](https://go.dev/blog/survey2025)
- 2022 Q2 survey: the most widespread security difficulty was "evaluating the security of third-party libraries" (57%). The Go team linked this to govulncheck, which launched around then. — [Go Blog: 2022 Q2 survey results](https://go.dev/blog/survey2022-q2-results); [DevClass, Sept 2022](https://devclass.com/2022/09/12/go-new-vulnerability-checker-released-survey-shows-developers-in-search-of-better-error-handling)
- 2024 H2 survey has a chart "Code analysis tools respondents use with Go", but its percentages could not be retrieved. — [Go Blog: survey2024-h2-results](https://golang.google.cn/blog/survey2024-h2-results)
- govulncheck uses call-graph reachability, which is over-approximate, so some reported call stacks may not exist in practice. Discussed for a Kubernetes advisory. — [golang/go#64834](https://golang.org/issue/64834)
- govulncheck scan levels: symbol (default, most precise), package, and module (a plain version matcher). Vulnerabilities in imported-but-uncalled code are reported as "informational", not as findings. — [DEV Community walkthrough](https://dev.to/gabrielanhaia/govulncheck-scan-go-code-for-cves-you-can-actually-reach-3fk5); Go's own page now calls it a low-noise, reliable tool — [go.dev/security/vuln](https://go.dev/security/vuln)
- Independent evidence for reachability: a study of SBOM-based vulnerability management found that a lightweight, conservative reachability analysis cut false positives by 74.4% (31 confirmed out of 121 reported). This is not govulncheck-specific. — [arXiv 2511.20313](https://arxiv.org/pdf/2511.20313)
- Reachability shows that vulnerable code is reached, not that it is exploitable. — [Socket glossary](https://socket.dev/glossary/reachability-analysis)

### Inferences
- The highest-leverage Go pattern for a small compiler is one analyzer framework with three surfaces: diagnose (vet), fix in bulk (fix), and live in the editor (gopls). The same check and its fix then serve the CLI, CI and LSP. Lugha already has `check`, `lsp` and `explain`. A `fix` mode that applies machine-applicable suggestions from existing diagnostics follows this model at low cost.
- `//go:fix inline` is a cheap form of "automated migrations": the library author writes one annotation and the compiler's inliner does the rewrite. It needs a source-level inliner, which is non-trivial but bounded, and no separate rule language.
- Survey pain points (idiom enforcement, trustworthy modules, CLI help discoverability) point to linters with fixes, package-quality signals and better `--help`/explain more than to exotic analyses.
- (background, not verified this session) Other tools in the Go toolchain: race detector (`-race`, ThreadSanitizer-based); pprof (`go tool pprof`, `runtime/pprof`, `net/http/pprof`); `deadcode` (x/tools/cmd/deadcode, RTA-based, blog Dec 2023); `apidiff`/`gorelease` (x/exp; gorelease never graduated to the main toolchain); `go test -fuzz` (Go 1.18). Coverage for whole programs (`go build -cover`, Go 1.20) and PGO (Go 1.21) also ship.

### Gaps
- No survey percentages found for govulncheck, race detector, pprof, deadcode or `go fix` usage in 2023–2026. The 2024 H2 code-analysis chart exists, but its numbers were not extracted.
- No adoption numbers for `go fix` modernizers or `//go:fix inline`. The blog gives none.
- gorelease/apidiff status as of late 2026 was not verified.

## Rust: clippy, rust-analyzer, miri, loom, cargo-semver-checks, audit/deny/vet, geiger, udeps, rustdoc; State of Rust pain points

### Takeaway
Rust's semver checker is the clearest case study of "third-party tool, then merged into the official toolchain". cargo-semver-checks has been a multi-year Rust project goal (2024H2 → 2026) to move into `cargo publish`. It is still not merged. The main blocker is type-checking inside lints, and the tool has ~245 lints. The 2025 State of Rust survey keeps slow compiles/resource usage and debugging among the top productivity limiters, and many users find `--explain` useful.

### Cited Findings
- 2025 State of Rust survey: 10th edition, Nov 17 – Dec 17, 2025, 7,156 responses, published 2 Mar 2026. — [Rust Blog](https://blog.rust-lang.org/2026/03/02/2025-State-Of-Rust-Survey-results)
- 2025 survey: "resource usage (slow compile times and storage usage) is still up there" among productivity limiters. Debugging dropped from 2nd to 4th (~2pp), and the team "just started" a dedicated debugging survey. — [Rust Blog](https://blog.rust-lang.org/2026/03/02/2025-State-Of-Rust-Survey-results)
- 2025 survey: many users find compiler error explanations (`--explain`) useful, which "contradicts" the team's earlier assumption. — [Rust Blog](https://blog.rust-lang.org/2026/03/02/2025-State-Of-Rust-Survey-results)
- 2025 survey: Zed rose sharply in editor preference, with Helix second. Editors with agentic support appear to be eroding VS Code/IntelliJ shares (no figures given). — [Rust Blog](https://blog.rust-lang.org/2026/03/02/2025-State-Of-Rust-Survey-results)
- Top concern: insufficient industry adoption (42.1%, per secondary summary). There are also concerns about growing language complexity. — [heise](https://heise.de/-11205023); [Rust Blog](https://blog.rust-lang.org/2026/03/02/2025-State-Of-Rust-Survey-results)
- cargo-semver-checks → cargo merge timeline:
  - 2024H2 goal: cargo manifest linting merged into cargo-semver-checks, which lifted one blocker for running semver checks in `cargo publish`. Full work estimated at 12–24 months. — [Rust project goal 2024h2](https://rust-lang.github.io/rust-project-goals/2024h2/cargo-semver-checks.html)
  - 2025H1/H2: remaining blockers were cross-crate items and type-information linting. — [2025h1 goal](https://rust-lang.github.io/rust-project-goals/2025h1/cargo-semver-checks.html); [2025h2 goal](https://rust-lang.github.io/rust-project-goals/2025h2/cargo-semver-checks.html)
  - 2026 goal (accepted): the main remaining blocker is type-checking in lints (e.g. `pub fn example(x: i64)` → `x: String`). 245 lints ship today, and many more are still to be written. — [2026 goal](https://rust-lang.github.io/rust-project-goals/2026/cargo-semver-checks.html)
- The 2025 survey page does not discuss clippy or rust-analyzer numerically. — [Rust Blog](https://blog.rust-lang.org/2026/03/02/2025-State-Of-Rust-Survey-results)

### Inferences
- A semver checker bolted on from outside has to rebuild the compiler's view of the API: cargo-semver-checks works from rustdoc JSON and has no type checker. That is why the merge has taken more than two years. A compiler that owns its type checker (as lughac does) can compare two versions' exported signatures directly, which avoids the blocker Rust is stuck on. This points to API/semver checking as high-value and comparatively low-effort for Lugha.
- The `--explain` finding supports Lugha's existing `lughac explain`.
- (background, not verified this session) Other Rust tools: clippy (rustup component, ~800 lints, `cargo clippy --fix`); rust-analyzer (official rustup component); miri (UB interpreter, nightly component); loom (third-party, tokio-rs, permutation testing of concurrent code); cargo-audit and cargo-deny (RustSec advisory DB, licenses, bans; third-party); cargo-vet (Mozilla, audit records shared between organizations); cargo-geiger (counts `unsafe`); cargo-udeps (unused deps, nightly); rustdoc (official, doctests). `cargo fix`/`rustfix` applies machine-applicable compiler suggestions and drives edition migrations — a direct precedent for diagnostics-driven fixes.

### Gaps
- No usage percentages for clippy, rust-analyzer, miri, cargo-audit/deny/vet in 2025 (charts not in text). JetBrains' "State of Rust 2025" may have them ([JetBrains blog](https://blog.jetbrains.com/rust/2026/02/11/state-of-rust-2025/)), but it was not fetched.
- The secondary "27% say slow compilation is a big problem" figure could not be verified against the original.

## Zig, Elm, Gleam, Unison, Swift, Dart, Kotlin, Deno

### Takeaway
The strongest precedents for "built into the compiler" are Elm (compiler-enforced semver: the version number is computed from the API diff), Kotlin (binary-compatibility validation moved from a separate plugin into the Kotlin Gradle plugin in 2.2.0), and Dart (package-author migration data, `fix_data.yaml`, consumed by both IDE quick fixes and `dart fix`). Gleam's users value easy start-up and have mainly asked for language-server refactors (rename) and code actions.

### Cited Findings
- Elm: the package manager detects API changes and requires the right version bump. "Elm figures out all version numbers automatically based on your API." Added API = minor, changed API = major. `elm diff` reports e.g. "This is a MAJOR change" with sections per change. — [Renovate docs: Elm versioning](https://docs.renovatebot.com/modules/versioning/elm/); [elm-package (archived)](https://github.com/bdukes/elm-package); [Julia discourse "Enforce SemVer like Elm?"](https://discourse.julialang.org/t/enforce-semver-like-elm/6026)
- Elm forbids 0.x versions in its package registry; experimental work goes in a separate package. — [Elm discourse](https://discourse.elm-lang.org/t/about-allowing-0-x-y-versioning-in-elm-package/1108)
- Other ecosystems cited Elm when asking for enforced semver (e.g. Julia). — [Julia discourse](https://discourse.julialang.org/t/enforce-semver-like-elm/6026)
- Kotlin: from Kotlin Gradle plugin 2.2.0, binary-compatibility validation is built in (`abiValidation {}` inside `kotlin {}`; `checkKotlinAbi` runs with `check`). It still compares ABI dumps and its DSL is still experimental. The standalone binary-compatibility-validator plugin is discontinued and moved into KGP. — [Kotlin docs](https://kotlinlang.org/docs/gradle-binary-compatibility-validation.html); [BCV releases](https://github.com/Kotlin/binary-compatibility-validator/releases)
- Kotlin multiplatform caveat: if the host can't compile every target, KGP infers ABI changes from the targets it has (`keepLocallyUnsupportedTargets`). — [Kotlin docs](https://kotlinlang.org/docs/gradle-binary-compatibility-validation.html)
- Dart/Flutter data-driven fixes: package authors describe public API changes in `lib/fix_data.yaml`. The analysis server uses it for IDE quick fixes, and `dart fix` applies them in bulk. One Flutter doc says the feature is "not supported for other package authors" (context truncated). — [Flutter wiki: Data-driven Fixes](https://www.github.com/flutter/flutter/wiki/Data-driven-Fixes); [Flutter docs mirror](https://flutter.googlesource.com/mirrors/flutter/+show/HEAD/docs/contributing/Data-driven-Fixes.md)
- Gleam ships its tooling mainly through the compiler binary, and its release posts are dominated by language-server work: LSP introduced (Apr 2022), autocompletion (May 2023), auto-imports (Jul 2024), code actions (Sep 2024), rename variable (Feb 2025), global rename/find references (Apr 2025), "A field day for Gleam's language server" (v1.18, Jul 2026), plus Hex security (Mar 2026). — [gleam.run/news](https://gleam.run/news/)
- Gleam 2024 survey: easy getting started was valued. Rename in the LSP was "highly sought after" and was then built. A code action generating JSON decoders from types answered decoder complaints. Single-binary compilation was requested but not planned. Docs are a 2025 priority, and installing Erlang/rebar3 is a pain point. — [Gleam Developer Survey 2024 Results (Feb 2025)](https://gleam.run/news/developer-survey-2024-results/)
- Built-in standard tooling (gofmt, rustfmt, zig fmt, cargo) is credited with part of Go's and Rust's high "loved" ratings. gofmt's no-knobs design produced near-universal conformance that older languages cannot retrofit. — [Earthly blog, Adam Gordon Bell (Jul 2022, upd. Jul 2023)](https://earthly.dev/blog/programming-language-improvements/)

### Inferences
- Elm's model (the registry computes the version from the API diff and refuses a wrong bump) is the most compiler-integrated semver design found, and the cheapest to build when the compiler owns the type checker. Kotlin moving BCV into its main plugin, and Rust trying to move semver-checks into cargo, show ecosystems converging on "semver checking belongs in the official toolchain".
- Go's `//go:fix inline` and Dart's `fix_data.yaml` are two designs for author-supplied migrations: an annotation in code vs a data file. Go's annotation lives next to the deprecated item and reuses the compiler.
- Gleam's evidence suggests that for a small language, LSP refactors and code actions (rename, generate code) are what users ask for first.
- (background, not verified this session) Swift: `swift-api-digester` / ABI checker for library evolution, and DocC for docs. Unison: content-addressed codebase manager (`ucm`) where renames and dependency updates are structural. Zig: `zig fmt`, `zig build`, `zig cc` cross-compilation, and builds/tests in the same binary. Deno: one binary with `lint`, `fmt`, `test`, `bench`, `doc`, `compile`, and a runtime permission model (`--allow-net`, `--allow-read` …), which is the closest analogue to a capability audit. Dart: `dart pub publish --dry-run` validates a package before publishing; pub.dev "pub points" score packages using `pana`.

### Gaps
- No primary sources fetched for Swift's ABI checker, DocC, Unison, Zig, Deno permissions, or Dart publish validation and pub points (tool budget).
- No usage or satisfaction data found for Elm diff/bump, Kotlin ABI validation, or Dart data-driven fixes.

## Built-in vs third-party adoption; "batteries-included toolchain" writing

### Takeaway
The evidence for "built-in drives adoption" is qualitative but consistent. Built-in, no-option tools such as gofmt reached near-universal use, which third-party equivalents in older ecosystems did not. Third-party tools tend to migrate into the official toolchain once they prove valuable: semver checking in Kotlin and Rust, staticcheck analyzers into `go`. No quantitative adoption study comparing built-in vs third-party tools was found.

### Cited Findings
- gofmt's single, no-knobs style produced near-universal conformance. Older languages "will have either many contradictory ways, or no ways at all, to do the same thing". — [Earthly blog](https://earthly.dev/blog/programming-language-improvements/)
- Go is bringing staticcheck analyzers (third-party) into the go command from 1.27. vet and fix have been unified. — [go.dev/blog/gofix](https://go.dev/blog/gofix)
- Kotlin discontinued the separate BCV plugin and moved it into KGP 2.2.0. — [Kotlin docs](https://kotlinlang.org/docs/gradle-binary-compatibility-validation.html)
- Rust has had a multi-year official goal to merge cargo-semver-checks into cargo. — [2026 goal](https://rust-lang.github.io/rust-project-goals/2026/cargo-semver-checks.html)
- Bun and Deno market themselves as all-in-one toolchains, but ecosystem compatibility (npm/Node) decided adoption: Deno's package story was "one of its strongest ideas and one of its hardest adoption surfaces". — [DEV: Deno 2.8](https://dev.to/0xgosu/deno-28-makes-the-node-compatibility-bet-real-ijd); [Codinggopher: Why Bun is replacing your toolchain](https://thecodinggopher.substack.com/p/why-bun-is-replacing-your-entire). Both are blog-level, opinion sources.
- Gleam users praise easy setup. Their pain is the parts *not* in the binary (Erlang/rebar3 install). — [Gleam survey 2024](https://gleam.run/news/developer-survey-2024-results/)

### Inferences
- For a one-binary compiler, the value of a built-in tool comes from zero install, one version that always matches the compiler, and reuse of the compiler's own type information. The third gives the most leverage for semver/API diff, fixes/migrations, dead code and reachability-based dependency review, because third-party versions must rebuild the front end (the cargo-semver-checks blocker).
- Third-party tools are fine where the work is mainly data rather than compiler knowledge, e.g. advisory databases (RustSec, Go vulndb are run as separate data services even when the scanner is official).

### Gaps
- No quantitative studies (e.g. usage % of built-in vs third-party linters) found.
- No writing specifically on Zig's or Gleam's "single tool" effect on adoption found.

## What developers most request that compilers rarely provide

### Takeaway
Across surveys, the recurring asks are: help writing idiomatic code with fixes (Go 33%); help judging dependency trust (Go 26% in 2025, 57% for library security in 2022); faster builds and better debugging (Rust); LSP refactors and code actions (Gleam); and more discoverable CLI help (Go 15–25%). AI tools are used widely (Go 53% daily) but satisfaction is lukewarm, so the gap is reliable machine-checkable help, not more generation.

### Cited Findings
- Idiom/best-practice enforcement: 33% top-3 frustration (Go 2025). — [go.dev/blog/survey2025](https://go.dev/blog/survey2025)
- Trustworthy dependencies: 26% (Go 2025); library security evaluation 57% (Go 2022 Q2). — [survey2025](https://go.dev/blog/survey2025); [survey2022-q2](https://go.dev/blog/survey2022-q2-results)
- CLI help discoverability: 15–25% often consult docs for basic subcommands (Go 2025). — [survey2025](https://go.dev/blog/survey2025)
- Compile time/resource use and debugging: persistent top limiters (Rust 2025). — [Rust Blog](https://blog.rust-lang.org/2026/03/02/2025-State-Of-Rust-Survey-results)
- LSP rename and code-generating code actions: most sought-after (Gleam 2024). — [Gleam survey 2024](https://gleam.run/news/developer-survey-2024-results/)
- AI: 53% daily use, 55% satisfied vs 62% "very satisfied" with Go; top complaint is non-functional code (53%). — [survey2025](https://go.dev/blog/survey2025)

### Inferences
- Ranked by value per effort for a compiler that owns its type checker and LSP (judgement, from the evidence above):
  1. A `fix` mode plus LSP code actions driven by existing diagnostics, then author-supplied migrations (`//go:fix inline`-style).
  2. API/semver diff enforced at publish (Elm/Kotlin/Rust convergence).
  3. Dependency review with reachability (govulncheck model; needs an advisory data source, the costly part).
  4. Docs generation from `///` comments (Gleam, rustdoc, `deno doc`).
- Concurrency testing (loom/race detector), profiling and capability audits have strong precedents but cost more. No survey data here ranks them highly among requests.
- AI-assistant interfaces: the Go survey shows heavy but unenthusiastic AI use. Grounding assistants in compiler facts (diagnostics, explain pages, skill docs) is the low-cost lever. This is inference only; no survey asked about compiler-to-AI interfaces.

### Gaps
- No survey data found on demand for semantic diff, structural search, capability audit or portability checks specifically.
- Developer-survey data on profiling, race-detector or fuzzing satisfaction for 2023–2026 was not found.
