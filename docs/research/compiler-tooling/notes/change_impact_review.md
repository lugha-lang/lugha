# Change impact analysis, regression test selection, code review tooling and semantic history

Research date: 2026-12-04. All claims below come from web searches (search-result summaries of the pages listed); full texts were mostly not read, so the numbers are as the abstracts and docs state them. "Inferences" are feature ideas for a compiler-integrated semantic diff (parser with spans, canonical formatter, type checker with name resolution and a call graph, @test runner, LSP, VS Code).

## Regression test selection (RTS): Ekstazi, STARTS, Bazel/Buck affected targets, Meta PTS, Google TAP, Launchable

### Takeaway
There are three families: dependency-based static selection (over-approximates, so it is safe but picks more), dynamic selection (records what each test touched; more precise, blind spots for reflection and non-code files), and ML/predictive selection (Meta, Launchable) that gives up guaranteed safety for big savings (catches >99.9% of faulty changes running about a third of tests). A compiler that owns the full call graph is well placed to do safe static selection at function level, far finer than Bazel/TAP's target level.

### Cited Findings
- Static RTS uses static program analysis to infer an over-approximation of test dependencies (aims to be safe); Ekstazi is a dynamic class-level technique, STARTS a static class-level one — [Legunsen et al. 2016, "An extensive study of static RTS"](https://mir.cs.illinois.edu/~marinov/publications/LegunsenETAL16StaticRTS.pdf)
- Static and dynamic RTS performed similarly for medium-sized Java projects; Ekstazi and STARTS had similar end-to-end times; reflection rarely made STARTS unsafe in practice — [Legunsen et al. 2016](https://mir.cs.illinois.edu/~marinov/publications/LegunsenETAL16StaticRTS.pdf)
- A comparison of four Java RTS tools found STARTS over-estimates dependencies and selects more tests than dynamic Ekstazi and HyRTS — [NSF PAR record](https://par.nsf.gov/biblio/10603280) (search summary; exact figures not checked)
- Reflection-aware enhancements of Ekstazi and STARTS selected 41.7% and 31.8% fewer tests across 1,150 versions of 23 projects with no loss of safety — [NSF PAR](https://par.nsf.gov/servlets/purl/10421200) (search summary)
- RTS tools like STARTS/Ekstazi have safety violations because they are unaware of non-Java (non-source) files — [NSF PAR](https://par.nsf.gov/servlets/purl/10366111) (search summary)
- Google TAP keeps an in-memory graph of coarse-grained dependencies between tests and build rules, updated on each check-in; affected tests run for each change — [Google Testing Blog 2011](https://testing.googleblog.com/2011/06/testing-at-speed-and-scale-of-google.html)
- TAP's module-level granularity selects far more tests than needed — [NSF PAR 10089488](https://par.nsf.gov/servlets/purl/10089488)
- Google TAP study: of ~5.5M affected tests in one period only ~63K ever failed; ~1.23% of test executions found a breakage or fix — [Memon et al., ICSE-SEIP 2017 "Taming Google-scale continuous testing"](https://web.eecs.umich.edu/~xwangsd/courses/w23/readings/googletest.pdf)
- Meta's Predictive Test Selection (Machalica et al., arXiv 1810.05286, ICSE-SEIP 2019): catches >95% of individual test failures and >99.9% of faulty changes; starts from build-dependency tests and an ML model selects fewer than a third of them, about half the infrastructure cost — [arXiv 1810.05286](https://arxiv.org/pdf/1810.05286.pdf)
- Meta's blog (Nov 2018): deployed >1 year, catches >99.9% of regressions running about a third of tests; flaky tests are retried aggressively when collecting training data — [engineering.fb.com](https://engineering.fb.com/2018/11/21/developer-tools/predictive-test-selection/)
- A 2025 TU Wien thesis (Aichmann) replicates PTS on public projects — [repositum.tuwien.at](https://repositum.tuwien.at/bitstream/20.500.12708/215633/1/Aichmann%20Stefan%20-%202025%20-%20Predictive%20Test%20Selection%20A%20Replication%20Study.pdf) (results not read)
- bazel-diff: computes the exact set of impacted targets between two Git revisions; each target gets a canonical SHA-256 hash of all attributes and inputs; `generate-hashes` on both revisions then compare; distinguishes directly vs indirectly impacted targets (impacted only through a dependency) — [Tinder/bazel-diff (pkg.go.dev)](https://pkg.go.dev/github.com/Tinder/bazel-diff)
- Rust `determinator` crate (Diem): given a change, decides which Cargo packages may have changed, from changed file paths — [docs.rs determinator](https://docs.rs/crate/determinator/latest)
- Launchable: a "confidence curve" plots test execution time (x) vs probability a subset catches a failing session (y); `--confidence 90%` fills the subset up to the matching duration; model inputs include test history, changed files and failed tests; algorithm unpublished — [Launchable docs](https://help.launchableinc.com/features/predictive-test-selection/requesting-and-running-a-subset-of-tests/choosing-a-subset-optimization-target/how-a-confidence-curve-is-generated/), [How Launchable selects tests](https://docs.launchableinc.com/features/predictive-test-selection/how-launchable-selects-tests)
- Overview of test impact analysis as a practice — [Martin Fowler, "The Rise of Test Impact Analysis"](https://martinfowler.com/articles/rise-test-impact-analysis.html)

### Inferences
- Feature idea: `lughac test --changed-since <rev>` selecting @test functions whose transitive call graph reaches a semantically changed definition (not a textually changed file). Function-level static selection, safe by construction if the call graph is sound; Lugha's lack of reflection removes the main static-RTS weakness found for Java.
- Hash per definition (bazel-diff style, but over the canonical AST / type-checked body, like Unison): a definition's "semantic hash" changes only if its meaning-relevant content changes; a test is affected iff any hash in its transitive closure changed. Formatter-only and comment-only edits then select nothing.
- Non-code inputs are the classic safety hole: the selection must include tests depending on files read at runtime, `lugha.toml`/`[link]` C files, the runtime and std/prelude versions (a compiler version bump invalidates everything).
- Interface/dynamic dispatch: a changed method on a type implementing an interface must taint every call through that interface (class-hierarchy-style over-approximation).
- Report "directly vs indirectly affected" (bazel-diff's split) and a TAP-like ordering: run directly affected tests first, then the rest; optional flake history for ordering, not exclusion.
- Predictive/ML selection is out of reach and unnecessary for a small language; mention as contrast only.

### Gaps
- Buck2's target-determinator and Meta's Buck-based selection: not searched.
- Exact safety-violation numbers between Ekstazi/STARTS/HyRTS: not read in full text.
- Aichmann 2025 replication results not retrieved.

## Change impact analysis: Chianti, slicing on diffs, blast radius, diff coverage

### Takeaway
Chianti (2004–05) is the closest prior art to a compiler-integrated semantic diff: it splits an edit into typed atomic changes with dependencies between them, and maps them to affected tests and, per test, the "affecting changes". Diff coverage (Codecov patch, diff-cover) answers the complementary question: which changed lines no test executes.

### Cited Findings
- Chianti analyzes two versions of a Java program, decomposes the difference into a set of atomic changes, and computes a partial order of inter-dependencies between them — [Ren et al., Chianti, OOPSLA 2004 (Purdue copy)](https://www.cs.purdue.edu/homes/xyzhang/fall07/Papers/chianti.pdf); [IBM Research](https://research.ibm.com/publications/chianti-a-tool-for-change-impact-analysis-of-java-programs)
- For each affected test it determines the "affecting changes" responsible for the test's changed behaviour, by correlating the test's call graph with the atomic changes; it can show some tests are guaranteed unaffected — [Chianti paper](https://www.cs.purdue.edu/homes/xyzhang/fall07/Papers/chianti.pdf)
- On Daikon: on average 51% of unit tests affected, and each affected test affected by only 3.88% of atomic changes (OOPSLA abstract); an earlier report gives 62.4% and 5.6% — [UW abstract](https://plse.cs.washington.edu/daikon/pubs/RenSTRC2004-abstract.html); [IBM report RC22983](https://dominoweb.draco.res.ibm.com/reports/rc22983.pdf)
- Follow-ons: JUnit/CIA and Crisp (fault localization: applies subsets of affecting changes to find the failure-inducing one) build on Chianti's atomic-change model — [Störzer et al. FSE 2006](https://i44vm2.informatik.kit.edu/uploads/publikationen/stoerzer06fse.pdf); [IBM Crisp](https://research.ibm.com/publications/crisp-a-fault-localization-tool-for-java-programs)
- Codecov patch coverage = line coverage of lines changed in the commit; separate "change" figure = project coverage delta base→head; also flags coverage shifts on unchanged lines ("indirect changes") — [Codecov coverage percentages](https://docs.codecov.com/docs/coverage-percentages); [Unexpected coverage changes](https://docs.codecov.io/docs/unexpected-coverage-changes)
- A rename-only PR showed a red 0.00% patch check — the line-based metric misbehaves on pure renames — [Codecov community](https://community.codecov.io/t/why-is-patch-0-00-with-a-red-x/1688)
- diff-cover combines an XML coverage report with `git diff`; reports coverage on diff lines; pitfall: reports list statements, not lines, so edits inside multi-line statements can be missed (`--expand-coverage-report`) — [diff-cover on PyPI](https://pypi.org/project/diff-cover/)

### Inferences
- Atomic-change catalogue (Chianti's: add/delete/change method body, add/delete field, change lookup) maps directly onto Lugha: added/removed/changed function body, signature change, field add/remove, variant add/remove, interface method change, visibility change, import change. Each atomic change gets a kind, a span in old and new, and dependency edges ("this call change depends on that added function").
- "Why is this test affected?": for each selected test, show the call path to the affecting change(s) (LSP code lens on @test: "affected by 2 changes: parse_header (body), Header.size (new field)").
- "Blast radius" panel: for each changed definition, its reverse call graph (callers, transitive count, public/exported or not, crosses module/package boundary, reached by `extern fun` exports C calls). Signature changes of `pub` items get flagged as API-breaking.
- Semantic diff coverage: coverage per changed *definition* or per changed AST node rather than per line, so renames and formatting don't count as uncovered and multi-line statements aren't missed. Needs per-function or per-block coverage instrumentation in codegen (probably a separate PRP).
- Crisp-style bisection inside one diff: when a test fails, re-run with subsets of atomic changes applied to find the culprit (only feasible if atomic changes can be applied independently — hard; note as research-grade).

### Gaps
- Program slicing on diffs (e.g., "differential slicing", semantic-conflict detection) not searched separately.
- No source found comparing diff-coverage tools' effect on defect rates.

## Code review tools using semantics; review ordering; untangling; PR decomposition; auto summaries

### Takeaway
Industry review tools mainly add semantics through analyzers posting findings in review (Google Tricorder in Critique, <10% "not useful" target), ML suggested edits and risk scoring (Meta Diff Risk Score). Research shows file order matters (alphabetical is disliked; dependency order is the most requested), and tangled commits can be split by graph partitioning of diff hunks (SmartCommit, ~71–84% accuracy). Refactoring-aware diffs (RAID, RefactoringMiner, SemanticDiff) collapse moves/renames.

### Cited Findings
- Tricorder (Google, ICSE 2015): analysis results shown in code review; "NOT USEFUL" button; false-positive rate monitored continuously; analyzers kept below ~10% "not useful" — [Sadowski et al. Tricorder](https://www.cs.umd.edu/class/spring2019/cmsc414/papers/tricorder-building-a-program-analysis-ecosystem.pdf)
- "Effective false positive": an issue counts as one if developers took no positive action after seeing it, regardless of technical correctness — [Sadowski et al., "Lessons from building static analysis tools at Google", CACM 2018](https://cacm.acm.org/magazines/2018/4/226371-lessons-from-building-static-analysis-tools-at-google/pdf)
- Critique: authors must address all unresolved comments, by code change or by replying and marking resolved — [Software Engineering at Google, ch. 19](https://abseil.io/resources/swe-book/html/ch19.html)
- Google ML-suggested edits for review comments (blog May 2023): authors address 7.5% of all reviewer comments by applying an ML-suggested edit; authors only previewed ~20% of generated suggestions in beta (discoverability problem) — [Google Research blog](https://research.google/blog/resolving-code-review-comments-with-ml/); [paper](https://research.google/pubs/resolving-code-review-comments-with-machine-learning/)
- Meta Diff Risk Score (blog Aug 2025): fine-tuned Llama reads diff title, test plan and code, outputs a SEV-risk score and highlights risky snippets; used to gate changes and to end major code freezes — [engineering.fb.com, Aug 2025](https://engineering.fb.com/2025/08/06/developer-tools/diff-risk-score-drs-ai-risk-aware-software-development-meta/); [arXiv 2410.06351](https://arxiv.org/html/2410.06351v1)
- Follow-up (2026): RADAR pipeline combines DRS, static heuristics and LLM review to auto-land low/medium-risk diffs; reports 535K+ diffs reviewed — [arXiv 2605.30208](https://arxiv.org/html/2605.30208) (May 2026; excerpts only). An explainability study notes DRS is often seen as a black box; review UI shows reasons and suggested actions like adding tests or splitting the change — [arXiv 2607.02782](https://arxiv.org/pdf/2607.02782) (July 2026; excerpts only)
- File ordering: survey of 1,355 developers — only 10.2% think alphabetical order is optimal; 66% requested dependency-aware grouping / customizable order; 63.9% worried default order makes them miss bugs — ["Breaking the Alphabet: Rethinking File Ordering in Code Review", ICSE 2026](https://conf.researchr.org/details/icse-2026/icse-2026-research-track/310/Breaking-the-Alphabet-Rethinking-File-Ordering-in-Code-Review); [arXiv 2609.04207](https://arxiv.org/pdf/2609.04207). A related "Does Order Matter?" paper (arXiv 2609.22610) appears to use overlapping data — [arXiv 2609.22610](https://arxiv.org/pdf/2609.22610)
- JetBrains/IntelliJ study: reviewers leave more comments on files shown higher; ordering by diff size beats alphabetical at placing problematic files early — [Kovalenko et al., EASE 2023, arXiv 2306.06956](https://arxiv.org/abs/2306.06956v1)
- Mining 23,241 GitHub PRs: no single optimal review order; most-cited preference category is ordering by logical/execution dependencies (call chain, dependency tree) — ["Not One to Rule Them All", arXiv 2506.10654](https://arxiv.org/pdf/2506.10654)
- Untangling: EpiceaUntangler (Dias et al., SANER 2015) clusters fine-grained IDE change events; median success 91%, average 75%; key features: time between changes, number of changes between them, same class — [arXiv 1502.06757](https://arxiv.org/abs/1502.06757v1)
- SmartCommit (FSE 2021, Distinguished Paper): graph partitioning of a "diff hunk graph" with edge shrinking, interactive (developer adjusts groups); median accuracy 71–84% without developer involvement; field study with 83 engineers, 3,000 synthetic composite commits — [FSE 2021 page](https://2021.esec-fse.org/details/fse-2021-papers/20/SmartCommit-A-Graph-Based-Interactive-Assistant-for-Activity-Oriented-Commits)
- UTANGO (FSE 2022): context-aware graph-based learned clustering of code changes — [UTANGO PDF](https://web.njit.edu/~yl622/publications/[FSE'22]UTANGO_untangling_commits_with_context-aware,graph-based,code_change_clustering_learning_model.pdf). 2025–26 LLM-based untanglers (e.g., Atomizer, Jan 2026) argue graph methods under-use semantics — [arXiv 2601.01233](https://arxiv.org/html/2601.01233); [arXiv 2507.16395](https://arxiv.org/pdf/2507.16395)
- RAID (Brito & Valente 2021): a browser extension annotating GitHub diffs with detected refactorings (a Move Function shows as distant -/+ lines otherwise); uses RefDiff, 13 refactoring types in Java, C, JS, Go — [arXiv 2103.11453](https://arxiv.org/abs/2103.11453)
- RefactoringMiner: 99.6% precision / 94% recall on refactoring detection (authors' evaluation); later extended into a refactoring-aware AST diff — [arXiv 2403.05939](https://arxiv.org/html/2403.05939v2)
- RefactorInsight: shows refactoring info in IntelliJ's git change view — [arXiv 2108.11202](https://arxiv.org/pdf/2108.11202)
- SemanticDiff (GitHub App, Sysmagine): language-aware diff hiding style-only changes, detecting moved code (within a file) and renames — [GitHub Marketplace](https://github.com/apps/semanticdiff-com)
- "Micro-changes" catalogue for understanding code change — [arXiv 2409.09923](https://arxiv.org/pdf/2409.09923)

### Inferences
- Review order: emit the changed definitions in topological order of the call/type graph (definitions before their users, or user-chosen "top-down"), grouped by module; LSP/VS Code "review tour" that walks the changes in that order.
- Untangling for free: build SmartCommit's diff-hunk graph from real compiler edges (def-use, call, type reference) instead of heuristics; connected components = candidate independent commits ("this diff contains 3 independent changes"). Offer `lughac diff --split` suggesting groups; the formatter-only and rename groups split out automatically.
- Refactoring collapse beyond renames: moved function (same semantic hash, new module), extracted function, inlined function, signature change with all call sites updated mechanically — each shown as one line, with "N call sites updated mechanically" expandable.
- Risk/attention hints with deterministic, explainable rules (not ML): changed `pub` signatures, changed `extern`/FFI boundaries, changed code with no covering @test, changed code reached by many callers, new `unsafe`-like/`ffi` permission use, changes in lockdown/process code. Tricorder's lesson: keep the false-positive rate low and give a "not useful" path.
- Per-change "affecting tests" plus "untested changes" lists form an auto-generated, deterministic change summary (no LLM needed): "3 functions changed, 1 added, 1 signature change (pub), 12 callers, 4 tests affected, 1 changed function untested".

### Gaps
- GitHub code navigation in PRs, Graphite (stacked PRs), Reviewable, CodeSee, Sourcegraph, JetBrains Code With Me: not searched within the call budget; no cited material. (From background knowledge, unverified: GitHub's precise code navigation uses stack graphs; CodeSee was shut down/acquired around 2024 — verify before citing.)
- Auto-generated PR summaries (GitHub Copilot PR summaries, etc.): not searched.
- Meta Phabricator's semantic features: not searched.

## Semantic history / blame: git log -L, CodeShovel, CodeTracker, content addressing

### Takeaway
Git's function history (`git log -L :funcname:file`) is regex/hunk-header based and stops at file moves; research tools (CodeShovel 2021, CodeTracker 2022, block tracking 2024, HistoryFinder 2025) trace methods and blocks through renames and moves with high reported precision, though their oracles are disputed. Unison shows the extreme: definitions identified by a hash of their name-independent structure, renames are pure metadata.

### Cited Findings
- `git log -L :<funcname>:<file>` traces a function; funcname is a regex; the range runs from the first matching funcname line to the next funcname line; function boundaries are found the same way as diff hunk headers (customizable in gitattributes) — [git-log docs](https://git-scm.com/docs/git-log/2.40.0)
- CodeShovel (Grund et al., ICSE 2021): on-demand method-level history; partially refactoring-aware — [CodeShovel paper](https://www.cs.ubc.ca/~rtholmes/papers/icse_2021_grund.pdf)
- CodeTracker (ESEC/FSE 2022) is refactoring-aware (built on RefactoringMiner) and significantly outperformed CodeShovel; 2024 extension tracks code blocks with 99.5% precision/recall and 3.6 s average runtime — [Hasan, Tsantalis, Alikhanifard, arXiv 2409.16185](https://arxiv.org/abs/2409.16185v1)
- HistoryFinder (2025) reports the CodeShovel and CodeTracker oracles contain notable inaccuracies and claims better precision/recall/F1 than CodeShovel, CodeTracker, IntelliJ and git baselines — [arXiv 2507.14716](https://arxiv.org/html/2507.14716v1)
- Unison: each definition stored under a hash; variable names become De Bruijn indices before hashing; rename changes only the name→hash mapping and is "100% accurate and instantaneous"; there is no editing a definition, only adding new ones — [Unison meetup writeup](https://unison-lang.org/blog/writeup-of-our-first-unison-meetup); [codebase editor design doc](https://github.com/unisonweb/unison/blob/trunk/docs/codebase-editor-design.markdown); [SoftwareMill tutorial](https://softwaremill.com/trying-out-unison-part-1-code-as-hashes/)

### Inferences
- `lughac history <module>.<fn>`: walk git history, parse each revision, match the definition by qualified name, then by semantic hash (catches moves/renames), then by body similarity; print only revisions where the semantic hash changed (skipping formatting/comment commits). LSP code lens "last semantically changed in abc123 by X".
- Semantic blame: attribute each AST node (not line) to the last commit that changed it semantically; reformat commits become invisible without `.git-blame-ignore-revs`.
- Name-independent body hash (Unison-style De Bruijn for locals) is a cheap primitive that powers rename detection, move detection, test selection and history at once.

### Gaps
- No source found for a production "semantic blame" in a mainstream language toolchain.
- Cost of parsing many historical revisions (language changes between revisions: old code may not parse under the current spec) not studied.

## Structural search & rewrite as part of diff/review; change as a semantic patch

### Takeaway
Coccinelle's semantic patches (SmPL) express a change as a generic transformation applied tree-wide, and the Linux kernel runs a library of them (`make coccicheck`). A compiler-integrated diff could recognise when a diff *is* an instance of a rewrite rule and display the rule instead of hundreds of hunks.

### Cited Findings
- Coccinelle: pattern matching and transformation tool used for tree-wide kernel patches and detection of problematic patterns; `make coccicheck` runs the semantic patches in `scripts/coccinelle`; `MODE=patch` proposes fixes; `COCCI=` one patch, `M=` one directory — [Linux kernel docs](https://docs.kernel.org/6.12/dev-tools/coccinelle.html)
- Semgrep `--baseline-commit` shows only results not found at the baseline commit; CI uses `SEMGREP_BASELINE_REF`; diff-aware scans consider only changes within modified files, cross-file analysis not supported in diff-aware mode — [Semgrep CI findings docs](https://semgrep.dev/docs/semgrep-ci/findings-ci); [diff scans KB](https://semgrep.dev/docs/kb/semgrep-ci/trigger-diff-scans-env-var); [CLI reference](https://docs.semgrep.dev/cli-reference)

### Inferences
- "This diff is a rewrite": infer, from many similar hunks, a single structural rule (`old_api($x)` → `new_api($x, default)`), show the rule once plus exceptions (call sites that don't fit). This is the most reviewer-friendly collapse after rename.
- Ship a structural search/rewrite command (`lughac rewrite 'pattern' 'replacement'`) whose output is recorded in the commit, so review shows "applied rule R to 140 sites; 3 manual edits" — the change itself as a semantic patch.
- Type-aware patterns (match only where `$x: Map[K, V]`) are something only a compiler can offer; Comby/ast-grep are syntax-only.

### Gaps
- Comby and ast-grep not searched (no citations here); Coccinelle "collateral evolutions" papers not retrieved.
- No source found on inferring a rewrite rule from an existing diff (systematic edit inference, e.g. LASE/Refazer) — searched for none in budget; worth a separate look.

## Lint/diagnostic diffs: only new warnings (SonarQube new code, Infer reportdiff, clang-tidy diff)

### Takeaway
The standard pattern is classify diagnostics as introduced / fixed / preexisting between base and head (Infer reportdiff), and gate only on new ones (SonarQube "Clean as You Code", Semgrep baseline). Matching diagnostics across versions needs stable identity beyond line numbers (Infer takes a file-renamings list).

### Cited Findings
- `infer reportdiff --report-current … --report-previous …` writes introduced, fixed and preexisting issue files in normal report format; `--file-renamings` takes a JSON list of renamings used when matching — [infer reportdiff man page (mirror)](https://bdgit.educoder.net/pghs975uc/infer_clone/raw/commit/c531096f97179db81f5b073b4eae2cec29e5fe25/infer/man/man1/infer-reportdiff.txt); [fbinfer Differential module](https://fbinfer.com/odoc/next/infer/Integration/Differential/index.html)
- InferredBugs dataset built by running Infer over commit pairs and labelling issues with reportdiff — [InferFix, arXiv 2303.07263](https://arxiv.org/pdf/2303.07263)
- SonarQube Clean as You Code: quality gate conditions apply to new code only ("No new issues are introduced"); docs advise against overall-code conditions; new code defined by previous version, number of days, specific version/date, or reference branch; new issues auto-assigned to whoever introduced them — [SonarQube 10.6 docs](https://docs.sonarsource.com/sonarqube-server/10.6/user-guide/clean-as-you-code); [SonarQube Cloud](https://docs.sonarsource.com/sonarcloud/improving/clean-as-you-code)
- Tricorder's "effective false positive" notion argues for showing only actionable, relevant diagnostics in review — [CACM 2018](https://cacm.acm.org/magazines/2018/4/226371-lessons-from-building-static-analysis-tools-at-google/pdf)

### Inferences
- `lughac check --since <rev>`: diagnostics (W01xx etc.) split into introduced / fixed / preexisting, matched by (code, enclosing definition's qualified name or semantic hash, normalized message) rather than line, so moves and reformatting don't produce "new" warnings.
- Report fixed warnings too ("this change fixes 2 warnings") — positive signal for reviewers.
- "Type-level diff": changes in inferred/checked types of public items (a function's signature, an exported struct's layout, C header produced by `--shared`) shown as their own section — API diff (cf. cargo-semver-checks style, not searched here).

### Gaps
- clang-tidy `clang-tidy-diff.py` not searched (it runs clang-tidy only on changed lines of a unified diff — from background knowledge, unverified here).
- No sources on diagnostic-matching heuristics' accuracy across refactorings.
