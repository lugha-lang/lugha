## FEATURE: A local may be named like an imported module, hiding it inside its scope; a milestone of v18 (315)

**Status:** approved 2026-12-05. Asked for by the user (2026-12-05), after a review from a project written in Lugha: "A parameter called composer, books, policy, tape, reader, world or records collides with a module of the same name. I hit this a dozen times and kept renaming to things like writer, kept and judging."

## OBJECTIVE
The natural name for a value is allowed even when a module has it:

```lugha
// shop/books.la
public struct Ledger { public entries: i64[] }
public fun open(): Ledger = Ledger { entries: [3, 4] };
impl Ledger {
    public fun total(self): i64 = self.entries.fold(0, fun(a, x) = a + x);
}

// main.la
import shop.books;

fun tally(books: books.Ledger): i64 = books.total();

fun main(console: Console) {
    let books = books.open();
    console.println(tally(books));
}
```

prints `7`. Today both `books` locals are E0311 ("`books` is the name of an imported module"), and the program must rename them.

## CONTEXT
- **Read first:** the spec's "Names of types" (section 4) and "Names" (section 5, modules: "No local may be named like a type or an imported module (E0311)"), E0311's page; `src/check/env.rs` (`is_type_name`, `check_local_name`), `src/check/reexports.rs` (`module_path`, which already lets a local win), `src/check/errors/names.rs` (`local_named_like_type`), the method and field errors (E0415, E0410) where help is added.
- **Creates:** cases in `tests/programs/modules/hiding/`.
- **Changes:** the checker (E0311 for types only; help at an error the hiding explains); the spec (both paragraphs, the E0311 row, §11 row 315, the change list); E0311's page; the skill's modules page; CHANGELOG.
- **Decisions:** none open. Core decision 6 doesn't apply (no new symbols).

## REQUIREMENTS

### Must Do
- **A local may be named like an imported module:** a `let`, a parameter, a `for` variable, a `match` or `if let` binding, a closure's parameter. From its declaration to the end of its scope, the name in an expression is the local: `books.total()` is a method of the local, `books.x` its field.
- **Types are unaffected:** in a type, `books.Ledger` is always the module's (a local is never a type), so `fun tally(books: books.Ledger)` works, and so does `let books: books.Ledger = books.open();` (the initializer runs before the local exists).
- **Where the syntax can only mean the module**, the module answers: a struct literal `books.Ledger { … }` and a struct pattern `books.Ledger { … }`.
- **A local named like a type stays E0311** (`let Point = 1;`): a capitalized name before `.` must stay a type's.
- **When the hiding breaks a use**, the error at that use (E0415 for a method the local's type lacks, E0410 for a field, E0412 for a variant through `books.Kind.A`) gains help: "`books` here is the parameter declared at line 3, which hides the module `books`; to reach the module, import it under another name: `import shop.books as ledger;`", when the module has an item of that name.
- **The language server** follows the checker: hover, go-to-definition and rename on the local name reach the local.

### Must NOT Do
- **A warning for every hiding:** naming a value after its module is the common, intended case (`books` of `books.Ledger`); a warning would bring back the friction.
- **Locals named like types, or functions and constants named like modules:** unchanged.
- **Reaching a hidden module some other way** (a `module.` or `::` prefix): `import … as` already does it.

## DESIGN
- **Checker.** `check_local_name` reports E0311 only for a type's name; `is_type_name` keeps answering for modules where it guards type positions (bounds, generics), so those stay as they are. Expression lookups already prefer a local (`module_path`); type lookups never consult locals; struct literals and patterns resolve their module through `type_key`, which reads imports. The one change in lookups is help: when E0415, E0410 or E0412 is reported for `x.name` where `x` is a local and an import `x` has an item `name`, the help above is added (one helper, `hidden_module_help`, beside `module_path`).
- **Diagnostics:** no new code. E0311's message and page lose the module case ("`Point` is the name of a type"); its page says a local may be named like a module and hides it.
- **Breaking:** none; programs that compiled still do, with the same meaning (a local named like a module was an error before).
- **Security:** none.
- **Decisions made in discovery (mine, for review):**
  1. **Hide, as Go's package names are hidden by locals:** the local is what the scope talks about; `import … as` reaches the module when both are needed.
  2. **Types and struct syntax still see the module:** a local can't be a type or a struct literal's name, so `books: books.Ledger` reads as it should.
  3. **No warning, help at the error instead:** the hiding is only worth explaining when it breaks something.
  4. **Capitalized type names keep E0311:** `Shape.Circle` must stay unambiguous.

## TESTS
- [ ] **Checker units** (`check/env.rs`): `fun f(books: i64)` with `books` imported is clean; `let Shape = 1` still E0311; a `for`, `match` and closure binding named like a module are clean; `books.open()` after `let books = 1` is E0415 with the hiding help; `let books: books.Ledger = books.open();` is clean.
- [ ] **Programs** (`tests/programs/modules/hiding/`): `hiding/` (the OBJECTIVE, a directory case with `shop/books.la`); `struct_syntax/` (a struct literal and a struct pattern through the module while a local hides it); `e0415/` (a hidden module's function called through the local, `.stderr` with the help).
- [ ] **Existing E0311 cases** for modules (grep `is the name of an imported module` in `tests/`): moved to the new behaviour or deleted, each checked.
- [ ] **Language server:** hover on `books` in `books.total()` shows the local (`tests/lsp_hover.rs`).

## ACCEPTANCE
- [ ] The OBJECTIVE program prints `7`; existing programs unchanged (CI's suites).
- [ ] `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean; the touched unit tests and the new cases pass.
- [ ] Spec (sections 4 and 5, the E0311 row, §11 row 315, the change list), E0311's page, the skill's modules page and CHANGELOG updated.

## BUILT
- **Types look past locals:** `typed_module_path` and `typed_member` (beside `module_path` and `member_through`) resolve a module in a type, an interface type, a struct literal and a struct pattern without consulting locals; expressions keep `module_path`, which a local hides.
- **Help on E0415 and E0410 only:** a variant through a hidden module, `books.Kind.A`, reaches the local's field `Kind` first, so it is E0410 with the same help; no E0412 case arises.
- **Hover** on the local's uses shows its value's type, as for any local; on the module where it isn't hidden, the module.
