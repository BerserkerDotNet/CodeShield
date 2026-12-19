use crate::{metrics::Parsed, protocol::*};
use quote::ToTokens;
use std::collections::{BTreeMap, BTreeSet};
use syn::{
    spanned::Spanned,
    visit::{self, Visit},
};

struct Structure {
    file: String,
    name: String,
    span: Span,
    fields: BTreeSet<String>,
}
struct Implementation {
    file: String,
    namespace: String,
    item: syn::ItemImpl,
}
#[derive(Default)]
struct Inventory {
    structures: BTreeMap<String, Structure>,
    implementations: Vec<Implementation>,
    imports: BTreeMap<String, String>,
    globs: BTreeMap<String, BTreeSet<String>>,
}

pub fn analyze(files: &BTreeMap<String, Parsed>, failures: &mut Vec<Reason>) -> Vec<ClassFact> {
    let mut inventory = Inventory::default();
    for (file, parsed) in files.iter().filter(|(_, p)| !p.file.generated) {
        inventory.collect(file, &parsed.namespace, &parsed.syntax.items);
    }
    let mut grouped: BTreeMap<String, Vec<&Implementation>> = BTreeMap::new();
    for implementation in &inventory.implementations {
        if let syn::Type::Path(path) = implementation.item.self_ty.as_ref() {
            let key = inventory.resolve(&implementation.namespace, &path.path);
            if inventory.structures.contains_key(&key) {
                grouped.entry(key).or_default().push(implementation);
            }
        }
    }
    let mut classes: Vec<ClassFact> = inventory
        .structures
        .iter()
        .map(|(key, structure)| {
            build(
                key,
                structure,
                grouped.get(key).map(Vec::as_slice).unwrap_or(&[]),
                failures,
            )
        })
        .collect();
    for class in &mut classes {
        for location in &mut class.locations {
            if let Some(file) = files.get(&location.file) {
                location.span.convert_to_utf16(&file.source);
            }
        }
    }
    classes
}

fn qualify(namespace: &str, name: &str) -> String {
    if namespace.is_empty() {
        name.into()
    } else {
        format!("{namespace}::{name}")
    }
}
impl Inventory {
    fn collect(&mut self, file: &str, namespace: &str, items: &[syn::Item]) {
        for item in items {
            match item {
                syn::Item::Struct(item) => {
                    let name = qualify(namespace, &item.ident.to_string());
                    let fields = item
                        .fields
                        .iter()
                        .enumerate()
                        .map(|(i, f)| {
                            f.ident
                                .as_ref()
                                .map(ToString::to_string)
                                .unwrap_or_else(|| i.to_string())
                        })
                        .collect();
                    self.structures.insert(
                        name.clone(),
                        Structure {
                            file: file.into(),
                            name,
                            span: item.span().into(),
                            fields,
                        },
                    );
                }
                syn::Item::Impl(item) => self.implementations.push(Implementation {
                    file: file.into(),
                    namespace: namespace.into(),
                    item: item.clone(),
                }),
                syn::Item::Mod(item) => {
                    if let Some((_, items)) = &item.content {
                        self.collect(file, &qualify(namespace, &item.ident.to_string()), items);
                    }
                }
                syn::Item::Use(item) => self.import(namespace, "", &item.tree),
                syn::Item::Type(item) => {
                    if let syn::Type::Path(path) = item.ty.as_ref() {
                        let key = self.resolve(namespace, &path.path);
                        self.imports
                            .insert(qualify(namespace, &item.ident.to_string()), key);
                    }
                }
                _ => {}
            }
        }
    }
    fn import(&mut self, namespace: &str, prefix: &str, tree: &syn::UseTree) {
        match tree {
            syn::UseTree::Path(path) => self.import(
                namespace,
                &qualify(prefix, &path.ident.to_string()),
                &path.tree,
            ),
            syn::UseTree::Group(group) => {
                for tree in &group.items {
                    self.import(namespace, prefix, tree);
                }
            }
            syn::UseTree::Name(name) => {
                self.imports.insert(
                    qualify(namespace, &name.ident.to_string()),
                    normalized(namespace, &qualify(prefix, &name.ident.to_string())),
                );
            }
            syn::UseTree::Rename(name) => {
                self.imports.insert(
                    qualify(namespace, &name.rename.to_string()),
                    normalized(namespace, &qualify(prefix, &name.ident.to_string())),
                );
            }
            syn::UseTree::Glob(_) => {
                self.globs.entry(namespace.into()).or_default().insert(
                    normalized(namespace, &format!("{prefix}::"))
                        .trim_end_matches("::")
                        .into(),
                );
            }
        }
    }
    fn resolve(&self, namespace: &str, path: &syn::Path) -> String {
        let text = path
            .segments
            .iter()
            .map(|s| s.ident.to_string())
            .collect::<Vec<_>>()
            .join("::");
        let local = qualify(namespace, &text);
        if self.structures.contains_key(&local) {
            return local;
        }
        let mut key = normalized(namespace, &text);
        let mut seen = BTreeSet::new();
        while seen.insert(key.clone()) {
            if let Some(alias) = self.imports.get(&key) {
                key = alias.clone();
                continue;
            }
            let (head, tail) = key.rsplit_once("::").unwrap_or(("", &key));
            if let Some(alias) = self.imports.get(head) {
                key = qualify(alias, tail);
            } else if let Some(globs) = self.globs.get(head) {
                let candidates = globs
                    .iter()
                    .map(|prefix| qualify(prefix, tail))
                    .filter(|candidate| self.structures.contains_key(candidate))
                    .collect::<Vec<_>>();
                if candidates.len() == 1 {
                    key = candidates[0].clone();
                } else {
                    break;
                }
            } else {
                break;
            }
        }
        key
    }
}

fn normalized(namespace: &str, text: &str) -> String {
    if let Some(text) = text.strip_prefix("crate::") {
        return text.into();
    }
    if let Some(text) = text.strip_prefix("self::") {
        return qualify(namespace, text);
    }
    if let Some(text) = text.strip_prefix("super::") {
        return normalized(
            namespace
                .rsplit_once("::")
                .map(|(parent, _)| parent)
                .unwrap_or(""),
            text,
        );
    }
    qualify(namespace, text)
}

struct Member {
    id: String,
    name: String,
    trait_name: String,
    fields: BTreeSet<String>,
    calls: BTreeSet<String>,
}
fn build(
    key: &str,
    structure: &Structure,
    implementations: &[&Implementation],
    failures: &mut Vec<Reason>,
) -> ClassFact {
    let mut locations = vec![Location {
        file: structure.file.clone(),
        span: structure.span.clone(),
    }];
    let mut members = Vec::new();
    for implementation in implementations {
        locations.push(Location {
            file: implementation.file.clone(),
            span: implementation.item.span().into(),
        });
        let trait_name = implementation
            .item
            .trait_
            .as_ref()
            .map(|(_, p, _)| p.to_token_stream().to_string())
            .unwrap_or_default();
        for item in &implementation.item.items {
            if let syn::ImplItem::Fn(method) = item {
                if method.sig.receiver().is_none() || method.block.stmts.is_empty() {
                    continue;
                }
                let mut accesses = Accesses::default();
                accesses.visit_block(&method.block);
                if accesses.unresolved || accesses.qualified_calls.iter().any(|name| implementations.iter().any(|implementation|
                    implementation.item.items.iter().any(|item| matches!(item, syn::ImplItem::Fn(method) if method.sig.ident == name)))) {
                    let mut reason = Reason::new(
                        "UNRESOLVED_OWNERSHIP",
                        format!(
                            "Cannot resolve receiver aliases, macro accesses or qualified calls in {key}::{}",
                            method.sig.ident
                        ),
                    );
                    reason.rule_id = Some("cohesion.lcom4".into());
                    failures.push(reason);
                }
                let name = method.sig.ident.to_string();
                let id = format!("{key}::{trait_name}::{name}");
                members.push(Member {
                    id,
                    name,
                    trait_name: trait_name.clone(),
                    fields: accesses
                        .fields
                        .intersection(&structure.fields)
                        .cloned()
                        .collect(),
                    calls: accesses.calls,
                });
            }
        }
    }
    members.sort_by(|a, b| a.id.cmp(&b.id));
    let mut edges = BTreeSet::new();
    for member in &members {
        for callee in &member.calls {
            let candidates = members
                .iter()
                .filter(|m| &m.name == callee)
                .collect::<Vec<_>>();
            let resolved = candidates
                .iter()
                .find(|m| m.trait_name.is_empty())
                .or_else(|| {
                    candidates
                        .iter()
                        .find(|m| m.trait_name == member.trait_name)
                })
                .copied()
                .or_else(|| (candidates.len() == 1).then(|| candidates[0]));
            if let Some(callee) = resolved {
                if member.id != callee.id {
                    edges.insert((member.id.clone(), callee.id.clone(), "call".to_string()));
                }
            } else if candidates.len() > 1 {
                let mut reason = Reason::new(
                    "UNRESOLVED_OWNERSHIP",
                    format!("Cannot resolve receiver call {callee} in {key} unambiguously"),
                );
                reason.rule_id = Some("cohesion.lcom4".into());
                failures.push(reason);
            }
        }
    }
    for (i, left) in members.iter().enumerate() {
        for right in &members[i + 1..] {
            for field in left.fields.intersection(&right.fields) {
                edges.insert((left.id.clone(), right.id.clone(), format!("field:{field}")));
            }
        }
    }
    let edges = edges
        .into_iter()
        .map(|(from, to, reason)| ClassEdge { from, to, reason })
        .collect::<Vec<_>>();
    let nodes = members
        .iter()
        .map(|m| Node {
            id: m.id.clone(),
            name: m.name.clone(),
        })
        .collect::<Vec<_>>();
    let components = components(&nodes, &edges);
    ClassFact {
        unit_id: format!("{}#{key}", structure.file),
        name: structure.name.clone(),
        locations,
        applicable: !structure.fields.is_empty() && nodes.len() >= 2,
        nodes,
        edges,
        components,
    }
}

#[derive(Default)]
struct Accesses {
    fields: BTreeSet<String>,
    calls: BTreeSet<String>,
    qualified_calls: BTreeSet<String>,
    aliases: BTreeSet<String>,
    unresolved: bool,
}
fn receiver(expression: &syn::Expr, aliases: &BTreeSet<String>) -> bool {
    match expression {
        syn::Expr::Path(p) => {
            p.path.is_ident("self")
                || p.path
                    .get_ident()
                    .is_some_and(|id| aliases.contains(&id.to_string()))
        }
        syn::Expr::Paren(p) => receiver(&p.expr, aliases),
        syn::Expr::Reference(p) => receiver(&p.expr, aliases),
        syn::Expr::Unary(p) if matches!(p.op, syn::UnOp::Deref(_)) => receiver(&p.expr, aliases),
        _ => false,
    }
}
impl Accesses {
    fn shadow(&mut self, pattern: &syn::Pat) {
        struct Bindings<'a>(&'a mut BTreeSet<String>);
        impl<'ast> Visit<'ast> for Bindings<'_> {
            fn visit_pat_ident(&mut self, node: &'ast syn::PatIdent) {
                self.0.remove(&node.ident.to_string());
                visit::visit_pat_ident(self, node);
            }
        }
        Bindings(&mut self.aliases).visit_pat(pattern);
    }
}
impl<'ast> Visit<'ast> for Accesses {
    fn visit_block(&mut self, node: &'ast syn::Block) {
        let aliases = self.aliases.clone();
        visit::visit_block(self, node);
        self.aliases = aliases;
    }
    fn visit_local(&mut self, node: &'ast syn::Local) {
        let is_receiver = node
            .init
            .as_ref()
            .is_some_and(|init| receiver(&init.expr, &self.aliases));
        visit::visit_local(self, node);
        self.shadow(&node.pat);
        if is_receiver {
            match &node.pat {
                syn::Pat::Ident(binding) => {
                    self.aliases.insert(binding.ident.to_string());
                }
                syn::Pat::Struct(pattern) => {
                    for field in &pattern.fields {
                        self.fields
                            .insert(field.member.to_token_stream().to_string());
                    }
                }
                syn::Pat::Wild(_) => {}
                _ => self.unresolved = true,
            }
        }
    }
    fn visit_expr_assign(&mut self, node: &'ast syn::ExprAssign) {
        if let syn::Expr::Path(path) = node.left.as_ref() {
            if path
                .path
                .get_ident()
                .is_some_and(|name| self.aliases.contains(&name.to_string()))
                || receiver(&node.right, &self.aliases)
            {
                self.unresolved = true;
            }
        }
        visit::visit_expr_assign(self, node);
    }
    fn visit_expr_for_loop(&mut self, node: &'ast syn::ExprForLoop) {
        self.visit_expr(&node.expr);
        let aliases = self.aliases.clone();
        self.shadow(&node.pat);
        self.visit_block(&node.body);
        self.aliases = aliases;
    }
    fn visit_expr_match(&mut self, node: &'ast syn::ExprMatch) {
        self.visit_expr(&node.expr);
        for arm in &node.arms {
            let aliases = self.aliases.clone();
            self.shadow(&arm.pat);
            if let Some((_, guard)) = &arm.guard {
                self.visit_expr(guard);
            }
            self.visit_expr(&arm.body);
            self.aliases = aliases;
        }
    }
    fn visit_expr_if(&mut self, node: &'ast syn::ExprIf) {
        let aliases = self.aliases.clone();
        self.visit_expr(&node.cond);
        self.visit_block(&node.then_branch);
        self.aliases = aliases;
        if let Some((_, expression)) = &node.else_branch {
            self.visit_expr(expression);
        }
    }
    fn visit_expr_while(&mut self, node: &'ast syn::ExprWhile) {
        let aliases = self.aliases.clone();
        self.visit_expr(&node.cond);
        self.visit_block(&node.body);
        self.aliases = aliases;
    }
    fn visit_expr_let(&mut self, node: &'ast syn::ExprLet) {
        self.visit_expr(&node.expr);
        self.shadow(&node.pat);
        if receiver(&node.expr, &self.aliases) {
            self.unresolved = true;
        }
    }
    fn visit_macro(&mut self, node: &'ast syn::Macro) {
        use syn::{parse::Parser, punctuated::Punctuated, Token};
        match Punctuated::<syn::Expr, Token![,]>::parse_terminated.parse2(node.tokens.clone()) {
            Ok(arguments) => {
                for argument in &arguments {
                    self.visit_expr(argument);
                }
            }
            Err(_) => {
                if node
                    .tokens
                    .to_string()
                    .split_whitespace()
                    .any(|token| token == "self" || self.aliases.contains(token))
                {
                    self.unresolved = true;
                }
            }
        }
    }
    fn visit_item(&mut self, _: &'ast syn::Item) {}
    fn visit_expr_closure(&mut self, _: &'ast syn::ExprClosure) {}
    fn visit_expr_async(&mut self, _: &'ast syn::ExprAsync) {}
    fn visit_expr_field(&mut self, node: &'ast syn::ExprField) {
        if receiver(&node.base, &self.aliases) {
            self.fields
                .insert(node.member.to_token_stream().to_string());
        }
        visit::visit_expr_field(self, node);
    }
    fn visit_expr_method_call(&mut self, node: &'ast syn::ExprMethodCall) {
        if receiver(&node.receiver, &self.aliases) {
            self.calls.insert(node.method.to_string());
        }
        visit::visit_expr_method_call(self, node);
    }
    fn visit_expr_call(&mut self, node: &'ast syn::ExprCall) {
        if node
            .args
            .first()
            .is_some_and(|argument| receiver(argument, &self.aliases))
        {
            if let syn::Expr::Path(path) = node.func.as_ref() {
                if path
                    .path
                    .segments
                    .first()
                    .is_some_and(|s| s.ident == "Self")
                {
                    if let Some(method) = path.path.segments.last() {
                        self.calls.insert(method.ident.to_string());
                    }
                } else if path.path.segments.len() > 1 {
                    if let Some(method) = path.path.segments.last() {
                        self.qualified_calls.insert(method.ident.to_string());
                    }
                }
            }
        }
        visit::visit_expr_call(self, node);
    }
}
fn components(nodes: &[Node], edges: &[ClassEdge]) -> Vec<Vec<String>> {
    let mut remaining = nodes.iter().map(|n| n.id.clone()).collect::<BTreeSet<_>>();
    let mut result = Vec::new();
    while let Some(first) = remaining.pop_first() {
        let mut group = BTreeSet::from([first.clone()]);
        let mut pending = vec![first];
        while let Some(node) = pending.pop() {
            for edge in edges {
                let other = if edge.from == node {
                    &edge.to
                } else if edge.to == node {
                    &edge.from
                } else {
                    continue;
                };
                if remaining.remove(other) {
                    group.insert(other.clone());
                    pending.push(other.clone());
                }
            }
        }
        result.push(group.into_iter().collect());
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn merges_local_impls_without_confusing_shadowed_names_or_nested_bodies() {
        let source = "struct A { x: u8, y: u8 } impl A { fn a(&self) { let _=self.x; } fn b(&self) { self.a(); } } mod nested { struct A; }";
        let other = "use crate::A as Alias; impl Alias { fn c(&self) { let _ = self.y; let _ = || self.x; } }";
        let files = BTreeMap::from([
            (
                "lib.rs".into(),
                crate::metrics::parse_named("lib.rs", source, None, "").unwrap(),
            ),
            (
                "methods.rs".into(),
                crate::metrics::parse_named("methods.rs", other, None, "methods").unwrap(),
            ),
        ]);
        let mut failures = vec![];
        let facts = analyze(&files, &mut failures);
        assert!(failures.is_empty());
        let a = facts.iter().find(|f| f.name == "A").unwrap();
        assert_eq!(a.nodes.len(), 3);
        assert_eq!(a.components.len(), 2);
        assert_eq!(a.locations.len(), 3);
    }

    #[test]
    fn receiver_aliases_macros_destructuring_and_shadowing_preserve_field_edges() {
        let source = r#"struct A { x:u8, y:u8 } struct Other { x:u8 }
            impl A {
                fn a(&self) { let alias = &self; println!("{}", alias.x); }
                fn b(&self) { let Self { x, .. } = self; println!("{x}"); }
                fn c(&self) { let alias = self; { let alias = Other{x:1}; println!("{}", alias.x); } let _ = self.y; }
                fn empty(&self) {}
            }"#;
        let files = BTreeMap::from([(
            "lib.rs".into(),
            crate::metrics::parse("lib.rs", source).unwrap(),
        )]);
        let mut failures = vec![];
        let facts = analyze(&files, &mut failures);
        assert!(failures.is_empty());
        let class = facts.iter().find(|f| f.name == "A").unwrap();
        assert_eq!(class.nodes.len(), 3);
        assert_eq!(class.components.len(), 2);
        assert!(class.edges.iter().any(|e| e.reason == "field:x"));
    }

    #[test]
    fn local_glob_imports_resolve_impl_ownership() {
        let source = "mod types { pub struct A { pub x:u8 } } mod methods { use crate::types::*; impl A { fn a(&self) { let _=self.x; } fn b(&self) { self.a(); } } }";
        let files = BTreeMap::from([(
            "lib.rs".into(),
            crate::metrics::parse("lib.rs", source).unwrap(),
        )]);
        let mut failures = vec![];
        let facts = analyze(&files, &mut failures);
        assert!(failures.is_empty());
        let class = facts.iter().find(|f| f.name == "types::A").unwrap();
        assert_eq!(class.nodes.len(), 2);
        assert_eq!(class.components.len(), 1);
    }
}
