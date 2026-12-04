# Tooling for capability-based security, least authority and sandboxing (as of Dec 2026)

Scope: existing tools and research that Lugha could learn from for: capability flow maps, least-authority suggestions, lockdown preview per OS, policy files, capability badges in docs/IDE, and accepting new C surface on dependency update. Research done 2026-12-04 with about 18 searches and fetches. Several findings come from search snippets, not full papers. Those are marked "(snippet)".

## 1. Policy generation from observed or static behaviour (audit2allow, AppArmor, pledge/unveil, Landlock helpers, seccomp generators, Deno, Node, WASI)

### Takeaway
Every "observe, then allow" generator (audit2allow, seccomp advisors, Deno's and Node's audit modes) has the same flaw: it writes down what the program *did*, not what it *should* do. So its output is only safe once a person has reviewed it. Tools that worked well pair generation with a **review of the diff** between versions and keep hand edits apart from regenerated output (LavaMoat's policy and override files). Lugha has an edge here: it already knows statically, from `main`'s signature, which capabilities a program holds. So a "lockdown preview" can be computed exactly at build time and needs no tracing.

### Cited Findings
**SELinux audit2allow**
- Its output "may allow more access than required"; Red Hat advises posting such policy to an SELinux list for review before using it — [RHEL 6 SELinux guide](https://docs.redhat.com/en/documentation/red_hat_enterprise_linux/6/html/security-enhanced_linux/sect-security-enhanced_linux-fixing_problems-allowing_access_audit2allow)
- "Some fledgling SELinux administrators use audit2allow indiscriminately, rendering their system less secure" — [O'Reilly, SELinux, "Using Audit2allow"](https://www.oreilly.com/library/view/selinux/0596007167/ch09s09.html) (snippet)
- A Fedora list reply: the tool "can also lead to incorrect or less than optimal policies"; outside simple cases an experienced person should review its suggestions — [Fedora selinux list](https://lists.fedoraproject.org/archives/list/selinux@lists.fedoraproject.org/message/REYUTPWBXH7ISUXRG3QKPSOLUKR2ABN5/) (snippet)
- `dontaudit` rules hide denials without allowing them, but then the denials are not logged, which makes troubleshooting harder; audit2allow `-D` can generate them — [RHEL 7 guide](https://docs.redhat.com/en/documentation/red_hat_enterprise_linux/7/html/selinux_users_and_administrators_guide/sect-security-enhanced_linux-troubleshooting-fixing_problems); [audit2allow(1)](https://man7.org/linux/man-pages/man1/audit2allow.1.html)

**OpenBSD pledge/unveil**
- pledge first appeared in OpenBSD 5.9. Promises are coarse named groups ("stdio", "rpath", "wpath", "dns", …), and exec promises "really need to be combined with unveil" — [pledge(2)](https://man.openbsd.org/pledge.2); [Beck, BSDCan 2018 slides](https://ftplist1.openbsd.org/papers/BeckPledgeUnveilBSDCan2018.pdf)
- No official tool chooses promises. Practitioners run the program under ktrace/strace "for as long as you're not certain about its needs". OpenBSD programs "hoist" their opens to startup, before they lock themselves in — [HN discussion](https://hn.svelte.dev/item/38002064) (forum comment, snippet)
- A Linux port exists (Justine Tunney's Cosmopolitan `pledge.com`, run with `-p` promises). It is unofficial; glibc needs extra handling — [justine.lol/pledge](https://justine.lol/pledge); [LWN](https://lwn.net/Articles/901264/). Go port note: on Linux a null call is needed to commit and seal changes — [Ted Unangst](https://flak.tedunangst.com/post/porting-linux-pledge-to-go)
- Ruohonen, Sierszecki, Tiwari, "A Measurement Study on the Adoption of Pledges and Unveils in the OpenBSD Operating System" (arXiv 2607.03056, July 2026, SANER 2026). Across 19 releases, adoption grew steadily (roughly linearly) and is concentrated in /usr/bin and /usr/sbin. "stdio" is the most common promise and read-only unveils of specific paths the most common unveil. The fine-grained promise set is broadly used. The authors conclude that adopting syscall minimisation is "less difficult than the literature often suggests" — [arXiv 2607.03056](https://arxiv.org/abs/2607.03056)

**Landlock helpers**
- landrun: a Go CLI that sandboxes any Linux process with Landlock, with no root and no containers. Flags set filesystem paths and TCP ports — [github.com/Zouuup/landrun](https://github.com/Zouuup/landrun); [Debian man page](https://dyn.manpages.debian.org/testing/landrun/landrun.1.en.html)
- Sources **disagree** on which Landlock ABI landrun targets: one says it defaults to the highest ABI (v9) in strict mode and fails on older kernels, another that its support stops at v5 — [deepwiki](https://deepwiki.com/Zouuup/landrun) vs [rywalker.com](https://rywalker.com/research/landrun) (snippets; check the README). Either way, the ABI version a kernel offers is a real source of trouble for users.
- Rust crate `rstrict` is a similar Landlock wrapper — [lib.rs/crates/rstrict](https://lib.rs/crates/rstrict) (listing only)
- I did not find "island" in these searches (see Gaps).

**seccomp profile generators**
- Inspektor Gadget `advise seccomp-profile`: start a trace, run the workload, stop it, and it prints a seccomp profile built from the syscalls it saw. It can emit a Kubernetes Security Profiles Operator `SeccompProfile` resource (needs SPO ≥ v0.4.0) — [IG docs: advise seccomp](https://inspektor-gadget.netlify.app/docs/latest/gadgets/advise_seccomp); [builtin doc](https://github.com/danielpacak/inspektor-gadget/blob/main/docs/builtin-gadgets/advise/seccomp-profile.md)
- Other trace-to-profile generators: 4ARMED seccomp-gen, TraceComp, cerber — [seccomp-gen](https://github.com/4ARMED/seccomp-gen); [TraceComp](https://github.com/0xSmiley/TraceComp); [cerber](https://github.com/openuado/cerber) (listings only, not evaluated)

**Deno**
- `DENO_AUDIT_PERMISSIONS=<file>` writes every permission access (allowed or denied) as JSONL; `=otel` sends it to OpenTelemetry instead. `DENO_TRACE_PERMISSIONS` adds a stack trace to each entry — [Deno security docs](https://docs.deno.com/runtime/fundamentals/security)
- `--deny-*` overrides `--allow-*`, so a broad grant can have holes cut in it. The docs warn that some permissions (e.g. `--allow-run`, especially combined with `--allow-write`) amount to escaping the sandbox — [Deno permissions reference](https://docs.deno.com/runtime/reference/permissions/)
- The interactive prompt offers y / n / A ("allow all" for that permission kind), which is a one-key path to the broad grant — [Deno security docs](https://docs.deno.com/runtime/fundamentals/security) (snippet)
- Since Deno 2.5, named permission sets live in `deno.json` and are applied with `-P=name`, which keeps least-privilege flags in version control — reported by a blog post, not verified in the official docs ([OpenReplay blog](https://blog.openreplay.com/deno-permissions-model/), snippet)

**Node.js permission model**
- Stable (Stability 2) in the v25.9 and v26.x docs. Turned on with `--permission`; access opened with `--allow-fs-read/--allow-fs-write` (wildcards allowed) and others. `--permission-audit` logs what would have been denied without throwing, "useful for discovering what permissions your application requires". `process.permission.has()/drop()` work at run time — [Node.js permissions docs (v26)](https://nodejs.org/api/permissions.html)
- Node calls it "a seatbelt", not a security boundary: malicious code can bypass it, file descriptors that are already open bypass it, and it is not inherited by worker threads — [same](https://nodejs.org/api/permissions.html)

**LavaMoat (policy generated, then reviewed)**
- The first generated policy gives no security on its own. Reviewing it, and each diff as dependencies change, is the security step — [LavaMoat: Reviewing Policy](https://lavamoat.github.io/guides/policy-diff)
- Static generation can over-grant powers. The fix is `policy-override.json`: hand edits live there while `policy.json` is regenerated, which keeps diffs reviewable — [same](https://lavamoat.github.io/guides/policy-diff); [lavamoat README](https://app.unpkg.com/lavamoat@11.1.4/files/README.md)
- The docs' heuristic is to look for surprising powers, e.g. a string-formatting package that writes files — [LavaMoat: Using Policies](https://lavamoat.github.io/guides/policy)
- `@lavamoat/allow-scripts`: new packages' install scripts are denied by default, and `run` fails when an unconfigured script appears — [allow-scripts guide](https://lavamoat.github.io/guides/allow-scripts/)

### Inferences
- Lugha's capabilities are values in `main`'s signature, so "which lockdown will this program get on Linux/macOS/Windows" is a pure function of the checked program plus the target. A `lughac` lockdown preview (e.g. "Linux: Landlock rules X, seccomp denies exec; Windows: Low integrity, job object refuses processes") can be exact. Trace-based tools can't offer that, and it avoids their main complaint (under- or over-granting from incomplete runs).
- What to borrow from the trace tools is their **audit mode** (Node `--permission-audit`, Deno `DENO_AUDIT_PERMISSIONS`): a run-time log of which capability operations ran and from where. That could check narrowing suggestions dynamically, e.g. "this `Fs` was only used under `config/`".
- LavaMoat's split between a regenerated file and a hand-edited override file is a good pattern for any Lugha policy or lock file that records accepted C surface or capability use per package.
- Deno's "A" key and the habit of reaching for `-A` (widely reported, not measured, see Gaps) suggest one rule: never offer a one-keystroke "grant everything".

### Gaps
- I found no statistics on how often Deno users run with `-A`.
- "island" (the Landlock helper) was not found under that name; not verified.
- AppArmor aa-genprof/aa-logprof critiques, docker-slim (now "mint") seccomp generation and sysdig were not researched; budget ran out.
- WASI capability tooling (e.g. wasmtime `--dir` preopens, component-model capability inspection) was not researched.
- The full Ruohonen et al. 2026 paper was not read: no exact adoption percentages or developer pitfalls.

## 2. Static least-privilege analysis (capslock, capcheck, Cackle, LavaMoat, jdeps/jlink, Stowaway/PScout)

### Takeaway
The useful static tools (capslock, Cackle, LavaMoat, Stowaway) all do the same thing: map calls to a small fixed set of privileged APIs, assign each use to a package, and report it as a **per-package capability set**. Then they **diff that set on dependency updates** (capcheck, LavaMoat policy diff, `cargo acl -n` in CI). Their known weak spots are escape hatches the analysis can't see through (cgo/unsafe/reflection/exec/linkname) and coarse grants ("once granted, carte blanche"). Lugha has a capability-typed API and an explicit `ffi` permission, so it avoids most of these by construction. The C surface is the one place where it has the same problem.

### Cited Findings
**Go capslock and capcheck**
- Capslock is Google's capability analysis CLI for Go. It follows transitive calls to privileged standard-library operations and reports categories such as NETWORK, EXEC, CGO with call counts. It was announced as an alpha in Sept 2023; v0.3.1 was released 19 Dec 2025 — [Google Security Blog 2023](https://security.googleblog.com/2023/09/capslock-what-is-your-code-really.html); [pkg.go.dev v0.3.1](https://pkg.go.dev/github.com/google/capslock@v0.3.1); [github.com/google/capslock](https://github.com/google/capslock)
- Google positions it as a complement to govulncheck: capability signals help users judge vulnerabilities in dependencies — [Google Security Blog](https://security.googleblog.com/2023/09/capslock-what-is-your-code-really.html)
- Caveats (from the project's own docs):
  - **Over-reporting.** The analysis assumes every block in a function can run, and interface calls include runtime types that never actually occur.
  - **Escape hatches get their own category.** Reflection (when not proven harmless), `os/exec`/`plugin`, `unsafe`, and cgo are reported as separate capabilities. Calls through `go:linkname` and to assembly become ARBITRARY_EXECUTION.
  - **Data races are missed.** Races on interface or slice variables can cause arbitrary behaviour and are not reported.
  - **Build config matters.** Results depend on build tags, GOOS and GOARCH.
  - **No correctness guarantee.** Matching the expected capabilities "doesn't prove a library is correct".
  — [capslock docs/caveats.md](https://github.com/google/capslock/blob/main/docs/caveats.md)
- capcheck calls the Capslock analyzer and fails CI when a Go module gains new capabilities — [pkg.go.dev/github.com/git-pkgs/capcheck](https://pkg.go.dev/github.com/git-pkgs/capcheck)
- deps.dev shows capslock capability analysis for Go module versions — [deps.dev example (grpc)](https://deps.dev/go/google.golang.org%2Fgrpc/v1.37.0-dev.0.20210212222430-425d405f3928/analysis)

**Rust Cackle (`cargo-acl`)**
- **How it analyses.** It wraps the build (rustc, the linker, build scripts) and analyses the *linked* executable's object files plus debug info to tie each function reference to a package. So dead code does not count.
- **Granularity.** Detection works per function; permissions are granted per package (`[pkg.X] allow_apis = ["fs"]`, `allow_unsafe = true`). A grant can be scoped to build scripts or tests.
- **How APIs are defined.** APIs are module paths with include and exclude lists, e.g. `std::process` included but `std::process::exit` excluded.
- **Sandboxing.** It runs build scripts, rustc/proc macros and tests in Bubblewrap.
- **Fixing problems.** A TUI shows each problem with candidate fixes, previews the `cackle.toml` diff, and can show a backtrace (`b`). CI runs `cargo acl -n`.
— [Lattimore, "Making Rust supply chain attacks harder with Cackle" (Oct 2023)](https://davidlattimore.github.io/posts/2023/10/09/making-supply-chain-attacks-harder.html); [CONFIG.md](https://github.com/cackle-rs/cackle/blob/main/CONFIG.md)
- Findings on real binaries: a bit under half of crates in popular binaries needed no permissions at all. Among those that did, **unsafe was by far the most common**, with "a number of crates where it's not clear why they would need unsafe". fs and process use came mostly from build scripts, and network use was rare — [Lattimore 2023](https://davidlattimore.github.io/posts/2023/10/09/making-supply-chain-attacks-harder.html)
- Limitations the author states: Linux only, so platform- or config-specific code can be missed. Once granted, a package "has carte blanche to do whatever it likes with that permission". Users must write some API definitions by hand. All proc macros share one sandbox — [same](https://davidlattimore.github.io/posts/2023/10/09/making-supply-chain-attacks-harder.html)
- Real adopter: the Tor Project's Arti had an issue tracking cargo-acl for transitive deps — [gitlab.torproject.org arti#1044](https://gitlab.torproject.org/tpo/core/arti/-/issues/1044) (not read in full). Similar crates: cargo-caps, cargo-permissions — [docs.rs cargo-caps](https://docs.rs/crate/cargo-caps/latest); [lib.rs cargo-permissions](https://lib.rs/crates/cargo-permissions) (listings only)

**npm research**
- Ferreira, Jia, Sunshine, Kästner (CMU), "Containing Malicious Package Updates in npm with a Lightweight Permission System", ICSE 2021. Many packages do pure computation and need no fs or network. Their runtime permission system can protect **31.9% of all npm packages**, and 52% of one year's updates in 120 popular packages and apps were to packages it protects. Overhead is about 1% — [arXiv 2103.05769](https://arxiv.org/abs/2103.05769); [ICSE page](https://2021.icse-conferences.org/details/icse-2021-papers/37/Containing-Malicious-Package-Updates-in-npm-with-a-Lightweight-Permission-System)

**Android over-privilege**
- Felt et al., "Android Permissions Demystified" (CCS 2011). The Stowaway tool maps API calls to the permissions they need. In 940 apps, about **one-third were over-privileged**, more than half of those by just one permission. The cause was mostly developer confusion from imprecise docs; the authors found six errors in Android's permission documentation — [paper PDF](https://comp97109.doc.ic.ac.uk/reading/felt_ccs_11.pdf); [ACM DOI listing](https://www.springerprofessional.de/doi/10.1145/2046707.2046779) (snippet)

### Inferences
- The proven, low-noise feature is **"new capability gained" on dependency update** (capcheck, LavaMoat diff, `cargo acl -n`), not a full report. Lugha's "accept new C surface on update" fits this: diff the set of extern C symbols and `[link]` libraries per package against what `lugha.lock` recorded, and fail until someone accepts the change.
- Cackle's finding that `unsafe` dominates, and capslock reporting cgo/unsafe as their own catch-all category, suggest Lugha should present `ffi` the same way: a package with `ffi` is "can do anything". The useful detail to show is *which* C functions and libraries it reaches, not a list of capabilities inferred from them.
- Stowaway's lesson (over-privilege comes from confusion, mostly one extra permission) supports Lugha's planned "this function takes Fs but only reads config/ → take a Dir" hint. The checker already knows which methods are called on each capability value, so this hint can be exact rather than heuristic like Stowaway's mapping.
- Because Cackle analyses the linked binary, it avoids flagging dead code. capslock analyses source and over-reports. Lugha's checker should report only calls it can reach, to stay quiet.

### Gaps
- Java jdeps/jlink module minimisation was not researched.
- PScout and later Android over-privilege work (e.g. Axplorer, Arcade) were not researched; only Stowaway was.
- I found no published false-positive rates for capslock or Cackle in practice.

## 3. Capability-safe languages and their tools (Austral, Pony, E/Caja/SES, Wyvern, Joe-E, Newspeak, Monte)

### Takeaway
In capability-safe languages the main "tool" is the type signature itself: authority is read off a module's or function's interface without reading its code (Wyvern's stated goal, Austral's root capability passed to the entry point). I found almost no dedicated IDE or doc tooling that *visualises* authority in these languages. That is a gap Lugha could fill (capability badges on signatures, a flow map from `main`).

### Cited Findings
- **Austral.** Capabilities are linear values. The built-in `RootCapability` is the entry point's only argument and can't be created by the programmer; a filesystem capability is minted from it, and capabilities can be split. Borretti says capability security is "simply a consequence of linear types", except for the root — [Austral tutorial: capability-based security](https://austral.github.io/tutorial/capability-based-security); [Borretti, "How Capabilities Work in Austral"](https://borretti.me/article/how-capabilities-work-austral); [Introducing Austral](https://borretti.me/article/introducing-austral)
- **Wyvern.** Melicher, Shi, Potanin, Aldrich, "A Capability-Based Module System for Authority Control", ECOOP 2017. Modules are first-class, statically typed capabilities; the core calculus is proven type-safe and authority-safe. Authority is defined **non-transitively**, so a wrapper that gives an attenuated version of a stronger capability counts as having only the weaker authority. Reviewers can judge a module's authority from its interface, "without needing to examine its implementation code". Melicher's CMU thesis adds an effect system — [LIPIcs ECOOP 2017](https://drops.dagstuhl.de/entities/document/10.4230/LIPIcs.ECOOP.2017.20); [PDF](https://core.ac.uk/download/84869019.pdf); [Melicher thesis](https://kilthub.cmu.edu/articles/Controlling_Module_Authority_Using_Programming_Language_Design/11926761)
- **LavaMoat (built on SES compartments).** It gives each package its own compartment with globals and builtins limited by policy. Its tooling is the policy file plus a review of diffs (see §1) — [LavaMoat](https://github.com/lavamoat/lavamoat)

### Inferences
- Wyvern's non-transitive authority matches Lugha's narrowing: `net.only("host:port")` produces a weaker value. A flow map should show the *narrowed* capability at each call edge (e.g. "Net → only(api.x:443)"), not just "Net reachable". Otherwise narrowing earns no visible credit and the map turns into noise.
- Since authority is visible in signatures, the cheapest IDE feature is hover text and badges on function signatures and package pages ("takes: Fs, Net(only …); ffi: yes"). It needs no new analysis, only presentation.

### Gaps
- Pony (reference capabilities, object-capability `AmbientAuth`), E, Caja, Joe-E (its verifier), Newspeak and Monte were not researched in this pass. I found no sources on authority-visualising IDE or doc tooling for any capability-safe language. That may mean little such tooling exists, but this pass can't confirm it.
- Austral's exact filesystem API names were not checked against the spec.

## 4. Presenting authority to developers without noise (prompt fatigue, UX patterns)

### Takeaway
The evidence from install-time and runtime permission prompts is bleak. Few people pay attention, fewer understand, and most requests get granted. Asking often also risks habituation. What works better is asking *rarely*, *in context*, and *only on change*. For developer tooling, that means build-time diffs and CI gates, not interactive prompts at run time.

### Cited Findings
- Felt et al., "Android Permissions: User Attention, Comprehension, and Behavior" (SOUPS 2012). Only **17%** of participants paid attention to permissions at install, 42% of lab participants didn't know permissions existed, and only **3%** of internet respondents answered the comprehension questions correctly (24% of lab participants showed competent but imperfect understanding). The authors conclude that permissions alone don't protect most users — [Berkeley tech report EECS-2012-26](https://www2.eecs.berkeley.edu/Pubs/TechRpts/2012/EECS-2012-26.html); [Google Research listing](https://research.google/pubs/android-permissions-user-attention-comprehension-and-behavior/)
- Wijesekera et al., "Android Permissions Remystified: A Field Study on Contextual Integrity" (USENIX Security 2015). From 27M data points across 36 participants, at least 80% would have blocked at least one request, and over a third of requests were judged invasive. They warn that prompting too often in benign situations leads users to approve without thinking (habituation) — [arXiv 1504.03747](https://arxiv.org/abs/1504.03747)
- Bonné et al., "Exploring decision making with Android's runtime permission dialogs using in-context surveys" (SOUPS 2017). Participants accepted **84%** of runtime requests. A common reason to deny was knowing it could be changed later, and 34% of users at least once thought a permission wasn't needed. The authors see in-context prompts as helping users decide (an observational finding) — [USENIX SOUPS 2017](https://www.usenix.org/conference/soups2017/technical-sessions/presentation/bonne); [Google Research](https://research.google/pubs/pub46261/) (snippet)
- Liu et al. (VL/HCC 2018) studied permission rationales in 83,244 apps (115,558 rationale sentences); denial outcomes not retrieved — [PDF](https://wenyuwang.web.illinois.edu/pub/vlhcc18-andrtperm.pdf) (snippet)
- From the developer-tool side, LavaMoat says the first generated policy gives *no* security until reviewed, and the review of **diffs** is where attacks are caught — [LavaMoat policy-diff guide](https://lavamoat.github.io/guides/policy-diff). capcheck fails CI only when capabilities are *gained* — [capcheck](https://pkg.go.dev/github.com/git-pkgs/capcheck). Cackle shows each problem with ready fixes and a diff preview — [Lattimore 2023](https://davidlattimore.github.io/posts/2023/10/09/making-supply-chain-attacks-harder.html)
- Node itself frames its permission model as a "seatbelt", not a boundary — [Node docs](https://nodejs.org/api/permissions.html). Deno warns that some grants (run, combined with write) amount to full escape — [Deno docs](https://docs.deno.com/runtime/reference/permissions/). Both are honest labels about how strong the boundary really is.

### Inferences
- **Don't prompt; diff.** The UX that fits the evidence:
  1. Show nothing while the set of capabilities and C surface is unchanged.
  2. Report only new or widened authority on dependency update, as one compact line per package (e.g. "pkg foo 1.3→1.4: now reaches Net; new C symbols: dlopen").
  3. Gate CI on the change, with an explicit accept command that writes to the lock file.
  This applies "ask rarely, in context" from the Android studies to developers.
- Least-authority suggestions should be **opt-in or low severity** (hint, not warning), and fire only where the narrowing is exact (the checker *proves* only `config/` is touched). Otherwise they become the "noisy linter" developers switch off, the same habituation as with prompts. This is an inference; I found no study measuring developers' tolerance for such lints.
- Badges should state the strength of the boundary honestly, Node/Deno style. E.g. a package with `ffi` gets "unconfined: runs C", not a list of capabilities, because C can bypass them. On a target where lockdown is weaker (Windows: network not limited; Android: no Landlock), the per-OS preview should say so explicitly.

### Gaps
- I found no empirical study of *developers* (as opposed to phone users) reacting to capability or permission reports in build tools or IDEs: no measurement of noise or abandonment for capslock, Cackle or LavaMoat.
- No usage data on Deno's or Node's audit modes.
- The browser-extension permission-warning literature (e.g. Chrome's install-time warnings) was not covered.
