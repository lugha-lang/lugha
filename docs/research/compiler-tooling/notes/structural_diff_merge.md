# Structural / semantic diff and merge tools, and the research behind them

Research done 2026-12-04. About 16 tool calls. Items marked "(unverified)" come from memory, not from a page fetched this session. They sit only under Inferences or Gaps.

## Q1. What features do the existing tools offer, and how does each work?

### Takeaway
The tools fall into three groups:
- **Syntax-tree diffs** (difftastic, SemanticDiff, GumTree). They hide layout changes, line up wrapped or moved code, and SemanticDiff also hides changes that are equal in meaning.
- **Refactoring detectors** (RefactoringMiner and others). They name *what kind* of change happened (115 refactoring types) and show diffs grouped by refactoring.
- **Structured merges** (Mergiraf, Spork, IntelliMerge, the FSTMerge family). They resolve conflicts that only exist line by line. They run a line merge first and keep conflict markers when unsure.

None of them uses the type checker's resolved names or types. Unison instead avoids most of the problem by naming code by hash.

### Cited Findings

**difftastic** (MIT, tree-sitter)
- Parses with tree-sitter and compares by syntax rather than lines. It can show that an inner expression did not change, ignores reformatting such as a call split over several lines, lines up delimiters when code gets wrapped (even when the inner content also changes), shows real line numbers instead of hunk offsets, and works as a git difftool. Many languages, plus JSON, YAML, HCL and HTML — [difftastic](https://difftastic.wilfred.me.uk/)
- Treats order as meaningful everywhere, so it always reports reordering: "unordered tree diffing is NP-hard" — [difftastic tricky cases](https://difftastic.wilfred.me.uk/tricky_cases.html)
- Falls back to a line diff when the file has parse errors. `DFT_PARSE_ERROR_LIMIT` lets error nodes be treated as single atoms instead — [tricky cases](https://difftastic.wilfred.me.uk/tricky_cases.html)
- Known weak spots:
  - "Sliders": a diff can match the wrong copy of a repeated node.
  - Replacements that share a few small pieces show up as many confusing small changes.
  - A small change inside a large string literal is hard to show.
  - Reflowed comments should count as equal.
  - Ignoring blank lines "can hide accidental code reformatting".
  - Trailing punctuation that changes meaning, like Python's `(1,)`, needs language-specific rules.
  - Punctuation atoms get lower priority, from a small built-in list.
  
  Source: [tricky cases](https://difftastic.wilfred.me.uk/tricky_cases.html)

**SemanticDiff** (Sysmagine GmbH; VS Code extension, also on Open VSX, plus a GitHub App with a dashboard and sidebar for review)
- Offers moved-code detection, refactoring grouping, hiding changes in comments, a fallback diff, "Load Context" and a minimap — [SemanticDiff docs](https://semanticdiff.com/docs/)
- Hides two kinds of "invariance" — [invariances](https://semanticdiff.com/docs/invariances/):
  - *Syntactic*: line breaks, optional commas.
  - *Semantic*: a different syntax with the same meaning, e.g. `for(;;)` and `while(1)`.
- Per-language invariances, from the same page:
  - Redundant parentheses; integer literals in another base; string escapes written differently (C#, Java, Go, Python, Rust).
  - Order of the elements in a Go type term.
  - JavaScript/TypeScript: object key order; anonymous and arrow functions counted as equal; JSX attribute order, unless a spread appears.
  - Python: keyword-argument order; string literals split or joined.
  - Rust: the deprecated `...` range counted as equal to `..=`.
  - HTML: attribute and class order, boolean attribute values, case of tag and attribute names, entities.
  - JSON5: key order.
- Refactoring detection "is limited to renames for now". Each rename gets its own colour and a border so every instance is easy to spot — [refactoring/grouping](https://semanticdiff.com/docs/understand-diff/refactoring-grouping/)
- Limits — [limitations](https://semanticdiff.com/docs/limitations/):
  - Unparseable code shows a fallback diff (when enabled), otherwise an error.
  - Unsupported constructs can make valid code fail to parse.
  - Code cannot be edited in the diff view, and other extensions' review comments are not available there.
  - On GitHub, review threads cannot be resolved yet.

**GumTree** (Falleri, Morandat, Blanc, Martinez, Monperrus, ASE 2014)
- Computing an edit script over syntax trees is "still open", with two challenges: move actions, and scaling to fine-grained trees with thousands of nodes — [ASE14 paper](https://www.labri.fr/perso/xblanc/data/papers/ASE14.pdf)
- How it works: a top-down pass finds large unchanged subtrees, a bottom-up pass matches their containers, then insert, delete, update and move actions are derived from the matches. The heuristic is O(n²); exact tree differencing with moves is NP-hard — [slides](https://www.labri.fr/perso/falleri/img/slides/ase14.pdf)
- Tested on 12,792 differencing scenarios: "more accurate than the related work, even on fine-grain ASTs". A human evaluation with three raters compared it against a text diff — [paper](https://www.labri.fr/perso/xblanc/data/papers/ASE14.pdf)
- Detects moved and renamed elements as well as inserts and deletes — [gumtree GitHub](https://github.com/gumtreediff/gumtree)

**ChangeDistiller** (Fluri, Würsch, Pinzger, Gall, IEEE TSE 33(11), Nov 2007)
- A taxonomy of change types defined by edit operations on the syntax tree. Each type has a *significance level*: how strongly it may affect other code, and whether it may change functionality or preserve it — [Change Distilling paper](https://notes.billmill.org/images/Change_DistillingTree_Differencing_for_Fine-Graine.pdf)
- 35 change types in 2007. The 2009 version has more than 40, split into declaration-part changes (e.g. a changed signature or parameter type) and body-part changes (e.g. a changed condition, rated Medium). It targets Java — [Gall et al. 2009](https://pinzger.github.io/papers/Gall2009-evolizer.pdf); [UZH tool page](https://ifi.uzh.ch/en/seal/research/tools/changeDistiller.html)
- Its atomic operations are insert, delete, update and move — [Lehnert et al. 2012](https://www.inf.uni-hamburg.de/en/inst/ab/swk/research/publications/pdf/2012-lehnerts-changetypes-ecbs2012.pdf)

**RefactoringMiner** (Tsantalis et al.; README footer © 2026)
- Detects 115 refactoring types: 40 from Fowler's book, 58 API changes, 8 migrations and 9 test-specific ones — [RefactoringMiner README](https://github.com/tsantalis/RefactoringMiner)
- Languages, for both detection and syntax-tree diffs: Java, Python, Kotlin, TypeScript, JavaScript, C and C++. It also diffs across languages: Java to Kotlin, JavaScript to TypeScript, C to C++ — [README](https://github.com/tsantalis/RefactoringMiner)
- Since 3.0 it produces syntax-tree diffs per commit, per pull request and per commit range, with these features ([README](https://github.com/tsantalis/RefactoringMiner)):
  - refactoring-aware tooltips, and a list of refactorings that link into the diff;
  - diffs of code moved between files, including refactorings that overlap;
  - matching of reformatted Javadoc and comments (`--ignore-formatting`);
  - GitHub review comments embedded in the diff.
- Ships a "Refactoring Aware Commit Review" Chrome extension, an MCP server, a GitHub Action and Docker images. It credits CodeTracker contributors for tracking methods, variables and blocks across history — [README](https://github.com/tsantalis/RefactoringMiner)

**Mergiraf** (Rust, tree-sitter)
- Merges on syntax trees and can often reconcile both sides of a conflict. A language is added through configuration, with documented "commutative merging" (children whose order does not matter) — [mergiraf.org](https://mergiraf.org/)
- Can replace git's merge driver, which covers merge, revert, rebase and cherry-pick, or run by hand after a conflict — [mergiraf.org](https://mergiraf.org/)
- Line merge first: when the line merge is clean, that result is returned as is. The exception is when the line merge creates duplicate keys; then Mergiraf works harder or emits conflict markers — [mergiraf.org](https://mergiraf.org/)
- When something looks suspicious it keeps conflict markers rather than declaring the conflict solved. After a full resolution, the user is told to check its work with `mergiraf review` — [mergiraf.org](https://mergiraf.org/)
- Keeps the original syntax instead of reformatting it, and emits conflicts for delete/modify cases — [related work](https://mergiraf.org/related-work.html)

**Spork** (Larsén, Falleri, Baudry, Monperrus, IEEE TSE 2022/23)
- A structured merge for Java that preserves formatting. It preserved formatting better in more than 90% of merged files, with a median four times better. The benchmark was 890 merge scenarios, 1,740 file merges, compared against JDime and AutoMerge-PTM — [Spork arXiv](https://arxiv.org/pdf/2202.05329)
- The paper puts line-merge conflicts at about 9–19% of merges — [Spork arXiv](https://arxiv.org/pdf/2202.05329)
- Mergiraf's assessment of Spork — [Mergiraf related work](https://mergiraf.org/related-work.html):
  - Java only.
  - "Normalizes some syntactic elements" even outside conflicts.
  - Sometimes "does not emit a conflict and just deletes the element", so changes from the other side are lost.
  - Slow to start when used as a merge driver.

**IntelliMerge** (Shen et al., OOPSLA 2019)
- A refactoring-aware merge over a program graph. It merges *sets of files* rather than one file at a time — [Mergiraf related work](https://mergiraf.org/related-work.html)
- Reported 88.48% precision and 90.22% recall against developers' committed resolutions, on 1,070 merge scenarios from 10 Java projects, compared with jFSTMerge — [OOPSLA 2019 listing](https://2019.splashcon.org/details/splash-2019-oopsla/53/IntelliMerge-A-Refactoring-Aware-Software-Merging-Technique); [GitHub](https://github.com/Symbolk/IntelliMerge)
- A replication by Ellis, Nadi and Dig came within 10% of those numbers. It also notes that precision and recall were measured only on the conflicting files, and that whether the resolutions were correct, or whether conflicts were missed, was not analysed — [arXiv 2112.10370](https://arxiv.org/abs/2112.10370v2)

**The FSTMerge family and others** (Mergiraf's related-work table) — [Mergiraf related work](https://mergiraf.org/related-work.html)
- FSTMerge (2011; Java, C#, Python): semistructured merge.
- jDime (2012): structured merge with auto-tuning, trading precision against speed.
- s3m (2017).
- jsFSTMerge (2018; JavaScript ES5).
- AutoMerge-PTM (2019): better tree matching.

**MergirafSemi** (Lopes, Borba, Accioly, Cavalcanti, arXiv 2608.11345, Aug 2026)
- Uses lightweight concrete syntax trees to guide the merge, and line-merges inside regions such as method bodies.
- Finding: more structural detail resolves more conflicts automatically, but makes "more aggressive merge decisions" and misses more real conflicts.
- It cuts spurious conflicts compared with an unstructured merge, and matches a language-specific semistructured tool at lower runtime cost.

Source: [arXiv 2608.11345](https://arxiv.org/abs/2608.11345)

**Unison** (content-addressed code)
- Names are metadata kept apart from the code, which is stored by hash. That gives "instant non-breaking renames" — [The big idea](https://www.unison-lang.org/docs/the-big-idea/)
- Definitions are parsed and type-checked once, and the cached results are "never invalidated" — [The big idea](https://www.unison-lang.org/docs/the-big-idea/)
- No dependency conflicts or diamond problem: two versions of a type can live side by side — [The big idea](https://www.unison-lang.org/docs/the-big-idea/)
- "A Unison codebase is never in a broken state, even midway through a refactoring" — [The big idea](https://www.unison-lang.org/docs/the-big-idea/)
- Serialising values by hash avoids schema-versioning problems — [The big idea](https://www.unison-lang.org/docs/the-big-idea/)
- `update` swaps in new definitions and "attempts to update all the existing dependents". Dependents it cannot update "will be added back to the scratch file for your review" — [update docs](https://www.unison-lang.org/docs/ucm-commands/update/)
- `edit.dependents` pulls a term's dependents into the scratch file. `diff.update` shows the scratch file against the codebase. Merge fixes in 2024 covered keeping type identities and handling deleted constructors — [Unison blog ucm102](https://unison-lang.org/blog/ucm102/); [ucm0523](https://unison-lang.org/blog/ucm0523); [conflict how-to](https://www.unison-lang.org/docs/usage-topics/workflow-how-tos/resolve-conflicts-projects)

### Inferences
**Feature catalogue (beyond the six already planned)**

*Layout and equivalence:*
1. **Equivalence normalisation**: SemanticDiff-style invariances (literal bases, escapes, redundant parentheses, reordering of order-free items such as keyword arguments, map literal keys and imports). A compiler can decide these from the *checked* program; a parser can only use per-language rules.
2. **Wrap/unwrap detection**: difftastic's delimiter matching, shown as "wrapped in `if …`".
3. **Comment and doc reflow equality**: comment-only changes shown apart from code changes (difftastic, RefactoringMiner `--ignore-formatting`).
4. **Commutative-member awareness**: the order of declarations, struct fields (unless the layout is ABI), imports and match arms (when order cannot change meaning) is not a change (Mergiraf's commutative parents). A compiler knows when order matters: field order in an `extern struct` does, arm order with overlapping patterns does.
5. **Slider avoidance**: prefer contiguous novel nodes (difftastic).

*Moves and refactorings:*

6. **Move detection**, inside a file and across files and modules (GumTree, RefactoringMiner, SemanticDiff). "Moved and changed" shown as one item.
7. **Refactoring detection beyond rename**: extract or inline function, change of parameters, move between modules, extract type, pull a field up, … (RefactoringMiner's 115 types). With resolved names, extract and inline can be checked by call-graph edges rather than guessed from text similarity.
8. **Refactoring-aware review UI**: tooltips, a list of refactorings that links into the diff, and the change shown "net of refactorings".
9. **Change classification with significance levels** (ChangeDistiller): every change tagged with a type and a level such as signature, condition or body, preserving or modifying functionality. A compiler can make the level exact: does the change reach an exported API, an extern/C ABI or a permission?

*History and merge:*

10. **Semantic history and blame** of one definition across renames and moves (CodeTracker, SemanticMerge's method history). Keyed by the resolved symbol rather than file and line.
11. **Structured merge driver**: a line merge first, then a syntax-tree merge, with commutative members and conservative conflict markers (Mergiraf).
12. **Refactoring-aware merge**: a rename on one side and an edit on the other, or a move and an edit, applied cleanly (IntelliMerge; SemanticMerge's "moved and changed"). It needs project-wide graphs, which a compiler already has.
13. **Post-merge semantic check**: type-check the merged result, and flag a merge that is clean as text but breaks, e.g. one side adds a call to a function the other side renamed. Text tools cannot find this; a compiler finds it for free.
14. **A review step after an automatic merge** (`mergiraf review`).

*Dependencies and output:*

15. **Dependency-upgrade propagation and dependents worklist** (Unison `update` and `edit.dependents`): list which dependents of a changed signature no longer type-check.
16. **Side-by-side versions / hash identity**: a stable identity per definition (a hash of its normalised, name-resolved tree). It can tell a pure rename (same hash, new name) from a real change, and works as a cache key for test selection.
17. **Diff by symbol** (Unison's `diff.namespace`, unverified): list added, removed, renamed and changed definitions rather than files.

*Fallbacks and integration:*

18. **Fallback on parse errors** to a line diff, with error regions treated as atoms (difftastic, SemanticDiff).
19. **Cross-language or FFI-boundary diff** (RefactoringMiner crosses languages): show how a change appears in the generated C header, JNI or Kotlin wrapper.
20. **Integrations**: git difftool and merge driver, an LSP or VS Code diff view, a GitHub app or Action, JSON output, MCP for agents (RefactoringMiner ships an MCP server).

### Gaps
- **SemanticMerge / Plastic SCM**: the docs URL now redirects to a Unity 404, so its features could not be fetched. From memory (unverified): "moved and changed" method merge, divergent move detection, a semantic diff across files, method history across moves, and Xmerge/Xdiff for moved code inside a conflict, plus external parsers. Unity retired the standalone SemanticMerge product (date unverified).
- **diffsitter, Dark, JetBrains/VS Code built-ins, RefDiff, RAID**: not fetched. From memory (unverified):
  - diffsitter is a tree-sitter diff that ignores comments and whitespace.
  - RefDiff (Silva and Valente) detects refactorings in several languages through a code-structure tree.
  - RAID (Brito and Valente, 2021) shows refactorings inside GitHub pull requests.
  - JetBrains IDEs have "Show History for Method" (a VCS history of one method) and a diff that can ignore whitespace.
  - VS Code detects moved code blocks in its diff editor.
- **Numbers missing**: RefactoringMiner's precision and recall live in `accuracy.md` (not fetched; papers have reported about 99% precision and 94% recall for 2.0, unverified). Spork's conflict counts against JDime, GumTree's move-detection figures, and MergirafSemi's tables were not retrieved.
- **Missing taxonomy**: the full ChangeDistiller table of change types and significance levels was not retrieved.

## Q2. What do papers say about the hard parts (matching quality, readability, merge accuracy) and the measured benefits?

### Takeaway
Three hard parts recur: tree matching with moves (NP-hard, so heuristics are used), readable display (sliders, near-miss replacements, wrapping), and the trade-off between merge precision and missed conflicts. The measured gains are real but moderate: structured merges cut spurious conflicts, but the more aggressive ones silently drop or miss conflicts.

### Cited Findings
- Optimal tree differencing with moves is NP-hard, so GumTree uses an O(n²) heuristic — [GumTree slides](https://www.labri.fr/perso/falleri/img/slides/ase14.pdf). Unordered tree diffing is NP-hard too — [difftastic](https://difftastic.wilfred.me.uk/tricky_cases.html)
- GumTree was more accurate than related work over 12,792 scenarios — [ASE14](https://www.labri.fr/perso/xblanc/data/papers/ASE14.pdf)
- Line merges conflict in about 9–19% of merges. Spork preserved formatting better in more than 90% of files — [Spork](https://arxiv.org/pdf/2202.05329)
- IntelliMerge reported about 88% precision and 90% recall. The replication found its evaluation measured only conflicting files and did not check correctness or missed conflicts — [replication](https://arxiv.org/abs/2112.10370v2)
- More structural detail brings more aggressive decisions and more missed real conflicts. Fully structured tools cost more to run and to maintain per language — [MergirafSemi](https://arxiv.org/abs/2608.11345)
- Spork can silently delete an element that the other side changed — [Mergiraf related work](https://mergiraf.org/related-work.html)
- Readability problems: sliders, near-miss replacements, large string literals, and hidden blank-line reformatting — [difftastic](https://difftastic.wilfred.me.uk/tricky_cases.html)

### Inferences
- A compiler-integrated tool can avoid the hardest matching problem. It can match *declarations* by resolved identity (module path plus name, or a hash of the normalised tree), and run tree matching only inside function bodies. That turns a global NP-hard problem into many small ones.
- A merge verdict should be checked by the type checker after the merge. That answers the "missed conflicts" weakness the replication and the MergirafSemi paper point out.

### Gaps
- No user study measuring review time or defects found with structural diffs versus line diffs was retrieved.

## Q3. Which features do authors say are limited by the lack of name resolution or types?

### Takeaway
No fetched source said this outright. The limits they do state (renames only, per-language rules, order taken as meaningful everywhere, unparseable code, missed semantic conflicts) are exactly the ones name resolution and types would remove.

### Cited Findings
- SemanticDiff's refactoring detection is renames only — [SemanticDiff](https://semanticdiff.com/docs/understand-diff/refactoring-grouping/)
- difftastic treats order as meaningful because it cannot know when order matters — [difftastic](https://difftastic.wilfred.me.uk/tricky_cases.html)
- Per-language semantic invariances are hand-coded rules (e.g. Python keyword-argument order) — [SemanticDiff invariances](https://semanticdiff.com/docs/invariances/)
- IntelliMerge needs whole-project graphs, unlike per-file tools — [Mergiraf related work](https://mergiraf.org/related-work.html)

### Inferences
These are possible only with a compiler, or much better with one:
- a type changed with no edit to its text (a hidden type change);
- calls that now reach a different overload or method;
- the effect of a change on exports, ABI and permissions;
- a semantic conflict after a merge;
- rename detection by binding rather than text similarity;
- deciding whether a reorder can change meaning;
- flagging dead code a change creates;
- the call-graph blast radius of a change, for test selection;
- documentation examples or tests made stale by a change.

### Gaps
- No author statement was found saying explicitly that "lacking types limits X". This deserves a targeted search of GumTree or RefactoringMiner threats-to-validity sections.

## Q4. What does content-addressed code enable in Unison?

### Takeaway
Hashing definitions makes renames free (a change to metadata only), makes the "same code" question exact, lets several versions of a definition coexist, and turns an upgrade into a worklist of dependents that must be type-checked again. Diffs and merges become diffs of names against hashes.

### Cited Findings
- Non-breaking renames, a cache of type-checking results that is never invalidated, no diamond dependency conflicts, and no broken state mid-refactoring — [The big idea](https://www.unison-lang.org/docs/the-big-idea/)
- `update` propagates to dependents, and failures come back to the scratch file — [update](https://www.unison-lang.org/docs/ucm-commands/update/)
- `diff.update` and `edit.dependents` — [ucm102](https://unison-lang.org/blog/ucm102/)

### Inferences
Lugha could compute a per-definition hash over its name-resolved, formatter-normalised tree, with no change to how code is stored. That gives Unison-like rename collapse, "unchanged despite moving" proof, and incremental test selection, while still on git.

### Gaps
- The `merge` and `diff.namespace` command pages were not fetched (budget). How Unison's three-way merge treats conflicts between names and hashes is not confirmed.
