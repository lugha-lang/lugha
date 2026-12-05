//! Whole-module re-exports and three-part names: `public import a.b [as v];` makes module `a.b` a
//! member `v` of the
//! importing module, so a file that imports that module as `m` writes
//! `m.v.X`. One re-export is followed, never a chain, and only `public`
//! items are reached that way (E0313).

use super::{Checker, errors, qualify};
use crate::ast::{Expr, ExprKind, Ident};

impl Checker {
    /// The module `name` (`m`, or `m.v`) refers to in an expression, and
    /// whether a re-export was followed; `None` if a local hides `m` or
    /// there is no such module.
    pub(super) fn module_path(&self, name: &str) -> Option<(Vec<String>, bool)> {
        let first = name.split_once('.').map_or(name, |(m, _)| m);
        if self.local(first).is_some() {
            return None;
        }
        self.typed_module_path(name)
    }

    /// `module_path` in a type, where no local can stand, so a local of
    /// the module's name hides nothing.
    pub(super) fn typed_module_path(&self, name: &str) -> Option<(Vec<String>, bool)> {
        let (first, member) = match name.split_once('.') {
            Some((m, v)) => (m, Some(v)),
            None => (name, None),
        };
        let path = self.imports.get(first)?;
        match member {
            None => Some((path.clone(), false)),
            Some(v) => self
                .reexports
                .get(&qualify(path, v))
                .map(|p| (p.clone(), true)),
        }
    }

    /// Help for a missing method or field `member` of `base` when `base` is
    /// a local hiding a module that has an item of that name.
    pub(super) fn hidden_module_help(&self, base: &Expr, member: &str) -> Option<String> {
        let ExprKind::Name(name) = &base.kind else {
            return None;
        };
        self.local(name)?;
        let path = self.imports.get(name)?;
        let key = qualify(path, member);
        let has = self.functions.contains_key(&key)
            || self.structs.contains_key(&key)
            || self.enums.contains_key(&key)
            || self.consts.contains_key(&key);
        has.then(|| {
            format!(
                "`{name}` here is a local, which hides the module `{name}`; to reach the module, import it under another name: `import {} as …;`",
                path.join(".")
            )
        })
    }

    /// The module name an expression spells, `m` or `m.v`, if it has that
    /// shape; whether it is a module is `module_path`'s answer.
    pub(super) fn module_name(expr: &Expr) -> Option<String> {
        match &expr.kind {
            ExprKind::Name(m) => Some(m.clone()),
            ExprKind::Field(base, v) => match &base.kind {
                ExprKind::Name(m) => Some(format!("{m}.{}", v.name)),
                _ => None,
            },
            _ => None,
        }
    }

    /// The key `name` of module `module` (`m` or `m.v`) refers to, `None`
    /// when `module` isn't one. Through a re-export, an item the ordinary
    /// rules let this module see but that isn't `public` is E0313.
    pub(super) fn member_through(&mut self, module: &str, name: &Ident) -> Option<String> {
        let found = self.module_path(module)?;
        self.member_found(module, name, found)
    }

    /// `member_through` in a type: a local of the module's name hides nothing.
    pub(super) fn typed_member(&mut self, module: &str, name: &Ident) -> Option<String> {
        let found = self.typed_module_path(module)?;
        self.member_found(module, name, found)
    }

    fn member_found(
        &mut self,
        module: &str,
        name: &Ident,
        (path, reexported): (Vec<String>, bool),
    ) -> Option<String> {
        let key = self.member(&path, name);
        if reexported
            && let Some(owner) = self.privacy.items.get(&key).cloned()
            && owner.level != super::levels::Level::Public
            && self
                .denied(&name.name, &owner, owner.level, name.span, None)
                .is_none()
        {
            self.report(errors::not_reexported(&name.name, module, name.span));
        }
        Some(key)
    }
}

#[cfg(test)]
mod tests {
    use crate::check::modules::test_util::{errors, ok};

    const VEC: &str = "public struct Vec2 { public x: i64, public y: i64 }\n\
        impl Vec2 { public fun zero(): Vec2 = Vec2 { x: 0, y: 0 }; }\n\
        public fun add(a: Vec2, b: Vec2): Vec2 = Vec2 { x: a.x + b.x, y: a.y + b.y };\n\
        public enum Dir { Up, Down }\n\
        public interface Sized { fun size(self): i64; }\n\
        fun hidden(): i64 = 1;\n";

    fn files(main: &str) -> Vec<(&str, &str)> {
        vec![
            ("main.la", main),
            (
                "shapes.la",
                "public import shapes.vec;\npublic import shapes.circle as round;\n",
            ),
            ("shapes/vec.la", VEC),
            (
                "shapes/circle.la",
                "public fun area(r: i64): i64 = r * r * 3;\n",
            ),
        ]
    }

    #[test]
    fn re_exported_modules_are_reached_by_three_part_names() {
        ok(&files(
            "import shapes;\n\
             import shapes.circle as c;\n\
             import shapes.vec { Vec2 as V, add };\n\
             struct Box { s: i64 }\n\
             impl shapes.vec.Sized for Box { fun size(self): i64 = self.s; }\n\
             fun g<T: shapes.vec.Sized>(t: T): i64 = t.size();\n\
             fun main() {\n\
                 let a = shapes.vec.Vec2 { x: 1, y: 2 };\n\
                 let b: shapes.vec.Vec2 = shapes.vec.add(a, V { x: 1, y: 1 });\n\
                 let d = shapes.vec.Dir.Up;\n\
                 let z = shapes.vec.Vec2.zero();\n\
                 let r = c.area(2) + shapes.round.area(1) + g(Box { s: 1 });\n\
                 let f = shapes.vec.add;\n\
                 let s = add(z, b);\n\
             }\n",
        ));
    }

    #[test]
    fn re_exports_offer_only_public_items_and_aliases_replace_names() {
        let codes = |main: &str| errors(&files(main));
        assert_eq!(
            codes("import shapes;\nfun main() { let h = shapes.vec.hidden(); }\n"),
            [("E0313", "hidden".to_string())]
        );
        assert_eq!(
            codes("import shapes;\nfun main() { let h = shapes.vec.nope(); }\n")[0].0,
            "E0301"
        );
        assert_eq!(
            codes(
                "import shapes.vec { Vec2 as V };\nfun main() { let v = Vec2 { x: 1, y: 1 }; }\n"
            )[0]
            .0,
            "E0305"
        );
        assert_eq!(
            codes("import shapes.circle as c;\nfun main() { let a = circle.area(1); }\n")[0].0,
            "E0301"
        );
    }

    #[test]
    fn a_local_hides_a_module_in_expressions_only() {
        let vec = |main: &'static str| vec![("main.la", main), ("vec.la", VEC)];
        ok(&vec("import vec;\n\
             fun len(vec: vec.Vec2): i64 = vec.x + vec.y;\n\
             fun main() {\n\
                 let vec: vec.Vec2 = vec.add(vec.Vec2.zero(), vec.Vec2 { x: 1, y: 2 });\n\
                 let vec.Vec2 { x, .. } = vec;\n\
                 for vec of [vec] { let n = len(vec) + x; }\n\
             }\n"));
        let found = errors(&vec(
            "import vec;\nfun main() { let vec = 1; let v = vec.add; }\n",
        ));
        assert_eq!(found, [("E0410", "add".to_string())]);
        // A type's name is still never a local's.
        let found = errors(&vec("import vec { Vec2 };\nfun main() { let Vec2 = 1; }\n"));
        assert_eq!(found, [("E0311", "Vec2".to_string())]);
    }
}
