//! Interfaces: declarations, interface bounds
//! (`T: Shape`, `T: m.Shape + Eq`), E0315 and E0423 on bound lists.
//! Satisfaction and calls through bounds are in `check::satisfy`.

use super::applied::Applied;
use super::enums::BUILTIN_NAMES;
use super::env::is_intrinsic;
use super::generics::{Bounds, Generic};
use super::{Checker, Type, errors, qualify};
use crate::ast::{Bound, Item, Program, TypeParam};
use crate::span::Span;

/// A required method (`receiver` is `Some(mutable)`) or associated function.
#[derive(Debug, Clone)]
pub(super) struct Requirement {
    pub name: String,
    pub receiver: Option<bool>,
    pub params: Vec<Type>,
    pub ret: Type,
    /// The item's name in its interface.
    pub span: Span,
    /// The interface's key if the item has a default body.
    pub default: Option<String>,
    /// Which of `params` are `mut`; empty when none is.
    pub muts: Vec<bool>,
}

impl Requirement {
    /// True if `other` asks for the same thing: name, receiver kind and types.
    pub(super) fn same(&self, other: &Requirement) -> bool {
        (&self.name, self.receiver, &self.params, &self.ret)
            == (&other.name, other.receiver, &other.params, &other.ret)
            && same_muts(&self.muts, &other.muts)
    }
}

/// True if two lists of `mut` flags agree, an empty list meaning none.
pub(super) fn same_muts(a: &[bool], b: &[bool]) -> bool {
    let set = |m: &[bool]| {
        m.iter()
            .enumerate()
            .filter(|(_, b)| **b)
            .map(|(i, _)| i)
            .collect::<Vec<_>>()
    };
    set(a) == set(b)
}

/// A declared interface.
pub(super) struct InterfaceInfo {
    /// Its type parameters: names from pass 1, bounds from
    /// `interface_params`.
    pub generics: Vec<Generic>,
    /// Its items in order; empty until pass 2 resolves them.
    pub items: Vec<Requirement>,
    /// The interface's name in its declaration.
    pub span: Span,
    /// Its first associated function, if any: such an interface can't be a
    /// type (E0425).
    pub not_value: Option<String>,
    /// Its first method whose written signature uses `Self` (E0427).
    pub uses_self: Option<String>,
    /// The interfaces it extends, in its own parameters (`Key: Eq`); set
    /// with its parameters' bounds.
    pub extends: Vec<Applied>,
    /// Each parameter's default, in its parameters and `Self`: `R = Self`.
    pub defaults: Vec<Option<Type>>,
    /// `auto interface`: met by every type whose parts meet its derive
    /// blocks, never by `impl` or `with`.
    pub auto: bool,
}

impl Checker {
    /// Pass 1, before structs and enums: interface names, in the module's
    /// item namespace (E0302).
    pub(super) fn collect_interfaces(&mut self, program: &Program) {
        for item in &program.items {
            let Item::Interface(i) = item else { continue };
            let (name, span) = (&i.name.name, i.name.span);
            let key = self.key(name);
            if is_intrinsic(name) {
                self.report(errors::reserved(name, span));
            } else if BUILTIN_NAMES.contains(&name.as_str()) && !self.in_prelude() {
                // The prelude declares `Eq` itself.
                self.report(errors::builtin_name(name, span));
            } else if let Some(first) = self.type_span(&key) {
                self.report(errors::duplicate(name, span, first));
            } else {
                self.register_item(&key, i.visibility);
                let not_value = i.items.iter().find(|it| it.receiver.is_none());
                let generics = i.type_params.iter().map(|p| Generic {
                    name: p.name.name.clone(),
                    bounds: Bounds::default(),
                });
                self.hover.define(span, span);
                let info = InterfaceInfo {
                    generics: generics.collect(),
                    items: Vec::new(),
                    span,
                    not_value: not_value.map(|it| it.name.name.clone()),
                    uses_self: super::self_type::written_self_use(i),
                    extends: Vec::new(),
                    defaults: Vec::new(),
                    auto: i.auto,
                };
                // Only the prelude declares one: `Sendable`.
                if i.auto && !self.in_prelude() {
                    self.report(errors::sendable_claimed(
                        "`auto interface` is the prelude's alone",
                        span,
                    ));
                }
                self.interfaces.insert(key, info);
            }
        }
    }

    /// Pass 1, once every type name is known: the bounds of each
    /// interface's parameters, which bounds elsewhere check against.
    pub(super) fn interface_params(&mut self, program: &Program) {
        for item in &program.items {
            let Item::Interface(i) = item else { continue };
            let key = self.key(&i.name.name);
            if self
                .interfaces
                .get(&key)
                .is_some_and(|info| info.span == i.name.span)
            {
                let generics = self.generics(&i.type_params);
                self.interfaces.get_mut(&key).expect("just found").generics = generics.clone();
                // Defaults may name `Self` and the parameters.
                let saved = std::mem::replace(&mut self.type_params, generics.clone());
                self.type_params.push(super::self_type::self_param());
                let defaults = i
                    .defaults
                    .iter()
                    .map(|d| d.as_ref().map(|t| self.resolve(t)))
                    .collect();
                self.type_params = saved;
                self.interfaces.get_mut(&key).expect("just found").defaults = defaults;
                let extends = self.extended(&i.extends, generics);
                self.interfaces.get_mut(&key).expect("just found").extends = extends;
            }
        }
    }

    /// The interfaces `extends` names, resolved with the interface's own
    /// parameters `generics` in scope: E0315 for one that isn't an
    /// interface.
    fn extended(&mut self, extends: &[Bound], generics: Vec<Generic>) -> Vec<Applied> {
        let saved = std::mem::replace(&mut self.type_params, generics);
        let mut found = Vec::new();
        for b in extends {
            // `Eq` is the prelude's, written as it is in a bound.
            let key = match b.module.is_none() && b.name.name == "Eq" {
                true => Some(super::derive::EQ.to_string()),
                false => self.interface_key(b),
            };
            let Some(key) = key else {
                let is_type = b.module.is_none() && self.is_type_name(&b.name.name);
                self.report(errors::unknown_bound(&b.name.name, b.span, is_type));
                continue;
            };
            self.item_visible(&key, b.span);
            self.define_bound(b, &key);
            if let Some(applied) = self.applied_bound(key, b) {
                found.push(applied);
            }
        }
        self.type_params = saved;
        found
    }

    /// `bounds` with every interface its interfaces extend, at their
    /// arguments, transitively; `Eq` among them sets the `eq` flag.
    pub(super) fn with_extended(&self, mut bounds: Bounds) -> Bounds {
        let mut i = 0;
        while i < bounds.interfaces.len() {
            let a = bounds.interfaces[i].clone();
            if let Some(info) = self.interfaces.get(&a.key) {
                for e in &info.extends {
                    let e = e.subst(&info.generics, &a.args);
                    if e.key == super::derive::EQ {
                        bounds.eq = true;
                    } else if !bounds.interfaces.contains(&e) {
                        bounds.interfaces.push(e);
                    }
                }
            }
            i += 1;
        }
        bounds
    }

    /// Pass 2: every item's signature, in concrete types and the
    /// interface's own parameters, and E0310 for a name used twice.
    pub(super) fn resolve_interfaces(&mut self, program: &Program) {
        for item in &program.items {
            let Item::Interface(i) = item else { continue };
            let key = self.key(&i.name.name);
            if self
                .interfaces
                .get(&key)
                .is_none_or(|info| info.span != i.name.span)
            {
                // A duplicate, already reported.
                continue;
            }
            self.type_params = self.interfaces[&key].generics.clone();
            self.check_params(&i.type_params, &[]);
            self.type_params.push(super::self_type::self_param());
            self.no_self_param(&i.type_params);
            let mut items: Vec<Requirement> = Vec::new();
            for it in &i.items {
                let params = it.params.iter().map(|p| self.resolve(&p.ty)).collect();
                let ret = it.ret.as_ref().map_or(Type::Unit, |t| self.resolve(t));
                let name = &it.name.name;
                if let Some(first) = items.iter().find(|r| r.name == *name) {
                    let d = errors::duplicate_method(name, &key, it.name.span, first.span);
                    self.report(d);
                    continue;
                }
                self.hover.define(it.name.span, it.name.span);
                items.push(Requirement {
                    name: name.clone(),
                    receiver: it.receiver.map(|r| r.mutable),
                    params,
                    muts: super::mut_params::muts_of(&it.params),
                    ret,
                    span: it.name.span,
                    default: it.default.as_ref().map(|_| key.clone()),
                });
            }
            self.register_defaults(&key, &items);
            let info = self.interfaces.get_mut(&key).expect("collected in pass 1");
            info.items = items;
        }
        self.type_params.clear();
    }

    /// The bounds of `p` that name `Eq`, `Ord` or a known interface, with
    /// its arguments resolved quietly in the parameters in scope.
    pub(super) fn bounds_of(&mut self, p: &TypeParam) -> Bounds {
        let mut bounds = Bounds::default();
        for b in &p.bounds {
            match (b.module.is_some(), b.name.name.as_str()) {
                (false, "Eq") => bounds.eq = true,
                // `Ord` is the prelude's interface, written as a flag too.
                (false, "Ord") => {
                    bounds.ord = true;
                    let ord = super::derive::ORD;
                    let applied = Applied {
                        key: ord.to_string(),
                        args: Vec::new(),
                    };
                    if self.interfaces.contains_key(ord) && !bounds.interfaces.contains(&applied) {
                        bounds.interfaces.push(applied);
                    }
                }
                _ => {
                    let me = Type::Param(p.name.name.clone());
                    if let Some(key) = self.interface_key(b)
                        && let Some(applied) = self.applied_bound(key, b).map(|a| a.with_self(&me))
                        && !bounds.interfaces.contains(&applied)
                    {
                        bounds.interfaces.push(applied);
                    }
                }
            }
        }
        self.with_extended(bounds)
    }

    /// The key of the interface `b` names, here or through an import.
    pub(super) fn interface_key(&self, b: &Bound) -> Option<String> {
        let key = match &b.module {
            None => self.key(&b.name.name),
            // `m.v.I` too, under the ordinary visibility rules only.
            Some(m) => self.follow(qualify(&self.imported(&m.name)?, &b.name.name)),
        };
        let key = self.or_prelude_interface(key, b.module.as_ref(), &b.name.name);
        self.interfaces.contains_key(&key).then_some(key)
    }

    /// E0315 for a bound that is neither `Eq`, `Ord` nor an interface, E0313
    /// for another module's `private` interface, and E0423 for two
    /// interfaces declaring one name differently.
    pub(super) fn check_bounds(&mut self, p: &TypeParam) {
        for b in &p.bounds {
            if b.module.is_none() && matches!(b.name.name.as_str(), "Eq" | "Ord") {
                continue;
            }
            match self.interface_key(b) {
                Some(key) => {
                    self.item_visible(&key, b.span);
                    self.bound_args(&key, b);
                }
                None => {
                    let is_type = b.module.is_none() && self.is_type_name(&b.name.name);
                    self.report(errors::unknown_bound(&b.name.name, b.span, is_type));
                }
            }
        }
        let (Some(first), Some(last)) = (p.bounds.first(), p.bounds.last()) else {
            return;
        };
        let span = Span::new(first.span.start, last.span.end);
        let mut seen: Vec<(Requirement, Applied)> = Vec::new();
        for applied in self.bounds_of(p).interfaces {
            for req in self.items(&applied) {
                match seen.iter().find(|(r, _)| r.name == req.name) {
                    Some((r, _)) if r.same(&req) => {}
                    Some((_, other)) => {
                        let d = errors::clashing_bounds(
                            &other.to_string(),
                            &applied.to_string(),
                            &req.name,
                            span,
                        );
                        self.report(d);
                        return;
                    }
                    None => seen.push((req, applied.clone())),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::check::test_util::{diagnostics, errors, ok};

    const SHAPE: &str = "interface Shape { fun area(self): f64; fun name(self): string; }\n";

    #[test]
    fn the_specs_interfaces_program_checks() {
        let spec = crate::SPEC;
        let start = spec
            .find("**Interfaces** (milestone 12). Prints")
            .expect("the spec has the interfaces program");
        let code = spec[start..]
            .split("```\n")
            .nth(1)
            .expect("a fenced block follows");
        ok(code);
    }

    #[test]
    fn declarations_share_the_item_namespace() {
        let main = "fun main() {}";
        assert_eq!(
            errors(&format!("{SHAPE}{SHAPE}{main}")),
            [("E0302", "Shape")]
        );
        assert_eq!(
            errors(&format!("{SHAPE}struct Shape {{}}\n{main}")),
            [("E0302", "Shape")]
        );
        assert_eq!(
            errors(&format!(
                "interface I {{ fun f(self); fun f(self): i64; }}\n{main}"
            )),
            [("E0310", "f")]
        );
        assert_eq!(
            errors(&format!("interface I {{ fun f(self): Nope; }}\n{main}")),
            [("E0305", "Nope")]
        );
    }

    #[test]
    fn bounds_name_interfaces() {
        ok(&format!(
            "{SHAPE}fun f<T: Shape + Eq>(x: T) {{}}\nfun main() {{}}"
        ));
        let src = "struct Circle {}\nfun f<T: Circle>(x: T) {}\nfun main() {}";
        assert_eq!(errors(src), [("E0315", "Circle")]);
        let help = diagnostics(src)[0].help.clone().expect("a help");
        assert!(help.contains("only interfaces"), "{help}");
    }

    #[test]
    fn clashing_bounds_are_e0423() {
        let ab = "interface A { fun size(self): i64; }\ninterface B { fun size(self): f64; }\n\
            interface C { fun size(self): i64; }\n";
        assert_eq!(
            errors(&format!("{ab}fun f<T: A + B>(x: T) {{}}\nfun main() {{}}")),
            [("E0423", "A + B")]
        );
        ok(&format!("{ab}fun f<T: A + C>(x: T) {{}}\nfun main() {{}}"));
    }

    #[test]
    fn an_interface_with_associated_functions_is_not_a_type() {
        ok(&format!("{SHAPE}fun f(s: Shape) {{}}\nfun main() {{}}"));
        let factory = "interface Factory { fun make(): i64; fun size(self): i64; }\n";
        let src = format!("{factory}fun f(x: Factory) {{}}\nfun main() {{}}");
        assert_eq!(errors(&src), [("E0425", "Factory")]);
        let help = diagnostics(&src)[0].help.clone().expect("a help");
        assert!(
            help.contains("`make`") && help.contains("<T: Factory>"),
            "{help}"
        );
        ok(&format!(
            "{factory}fun g<T: Factory>(x: T): i64 = T.make();\nfun main() {{}}"
        ));
    }

    #[test]
    fn an_interface_extends_others() {
        let src = "interface Named { fun name(self): string; }\n\
            interface Greeter: Named { fun greet(self): string = \"hi {self.name()}\"; }\n\
            struct D {}\n\
            impl Named for D { fun name(self): string = \"d\"; }\n\
            impl Greeter for D {}\n\
            fun first<T: Named>(x: T): string = x.name();\n\
            fun both<T: Greeter>(x: T): string = first(x) + x.greet();\n";
        ok(&format!("{src}fun main() {{ let s = both(D {{}}); }}"));
        // Implementing it needs what it extends.
        assert_eq!(
            errors(
                "interface Named { fun name(self): string; }\n\
                 interface Greeter: Named { fun greet(self): string; }\n\
                 struct D {}\nimpl Greeter for D { fun greet(self): string = \"g\"; }\nfun main() {}"
            ),
            [("E0422", "Greeter")]
        );
        assert_eq!(
            errors("interface Greeter: Nope {}\nfun main() {}"),
            [("E0315", "Nope")]
        );
    }

    #[test]
    fn key_extends_eq_and_hasher_hashes_equal_values_equally() {
        ok("struct P { x: i64 } with Key\n\
            fun hashed<T: Key>(x: T): u64 { let mut h = Hasher.new(); h.add(x); h.finish() }\n\
            fun same<T: Key>(a: T, b: T): bool = a == b && hashed(a) == hashed(b);\n\
            fun main() { let b = same(P { x: 1 }, P { x: 1 }); }");
        assert_eq!(
            errors("struct P { x: i64 }\nfun main() { let b = P { x: 1 } == P { x: 1 }; }")[0].0,
            "E0422"
        );
        assert_eq!(
            errors("struct P { x: f64 } with Key\nfun main() {}")[0].0,
            "E0451"
        );
    }
}
