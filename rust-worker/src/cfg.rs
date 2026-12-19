use std::collections::BTreeSet;
use syn::{
    parse::Parser,
    punctuated::Punctuated,
    visit_mut::{self, VisitMut},
    Meta, Token,
};

pub struct Configuration {
    values: BTreeSet<String>,
}

impl Configuration {
    pub fn predicate(&self, predicate: &str) -> anyhow::Result<bool> {
        Ok(self.matches(&syn::parse_str::<Meta>(predicate)?))
    }
    pub fn new(values: &[String]) -> Self {
        Self {
            values: values.iter().map(|s| s.replace(' ', "")).collect(),
        }
    }
    pub fn enabled(&self, attributes: &mut Vec<syn::Attribute>) -> bool {
        let mut expanded = Vec::new();
        for attribute in attributes.iter() {
            if attribute.path().is_ident("cfg_attr") {
                if let Meta::List(list) = &attribute.meta {
                    if let Ok(parts) =
                        Punctuated::<Meta, Token![,]>::parse_terminated.parse2(list.tokens.clone())
                    {
                        let mut parts = parts.into_iter();
                        if let Some(condition) = parts.next() {
                            if self.matches(&condition) {
                                for meta in parts {
                                    expanded.push(syn::parse_quote!(#[#meta]));
                                }
                            }
                        }
                    }
                }
            } else {
                expanded.push(attribute.clone());
            }
        }
        *attributes = expanded;
        if attributes.iter().any(|a| a.path().is_ident("cfg_attr")) {
            return self.enabled(attributes);
        }
        attributes
            .iter()
            .filter(|a| a.path().is_ident("cfg"))
            .all(|a| match &a.meta {
                Meta::List(list) => {
                    syn::parse2::<Meta>(list.tokens.clone()).is_ok_and(|meta| self.matches(&meta))
                }
                _ => false,
            })
    }
    fn matches(&self, meta: &Meta) -> bool {
        match meta {
            Meta::Path(path) => path
                .get_ident()
                .is_some_and(|id| self.values.contains(&id.to_string())),
            Meta::NameValue(pair) => {
                use quote::ToTokens;
                self.values
                    .contains(&pair.to_token_stream().to_string().replace(' ', ""))
            }
            Meta::List(list) => {
                let Ok(parts) =
                    Punctuated::<Meta, Token![,]>::parse_terminated.parse2(list.tokens.clone())
                else {
                    return false;
                };
                if list.path.is_ident("all") {
                    parts.iter().all(|m| self.matches(m))
                } else if list.path.is_ident("any") {
                    parts.iter().any(|m| self.matches(m))
                } else if list.path.is_ident("not") && parts.len() == 1 {
                    !self.matches(parts.first().unwrap())
                } else {
                    false
                }
            }
        }
    }
    pub fn apply(&mut self, file: &mut syn::File) {
        self.visit_file_mut(file);
    }
}

fn attributes(item: &mut syn::Item) -> Option<&mut Vec<syn::Attribute>> {
    match item {
        syn::Item::Const(i) => Some(&mut i.attrs),
        syn::Item::Enum(i) => Some(&mut i.attrs),
        syn::Item::Fn(i) => Some(&mut i.attrs),
        syn::Item::Impl(i) => Some(&mut i.attrs),
        syn::Item::Macro(i) => Some(&mut i.attrs),
        syn::Item::Mod(i) => Some(&mut i.attrs),
        syn::Item::Static(i) => Some(&mut i.attrs),
        syn::Item::Struct(i) => Some(&mut i.attrs),
        syn::Item::Trait(i) => Some(&mut i.attrs),
        syn::Item::Type(i) => Some(&mut i.attrs),
        syn::Item::Union(i) => Some(&mut i.attrs),
        syn::Item::Use(i) => Some(&mut i.attrs),
        _ => None,
    }
}
impl VisitMut for Configuration {
    fn visit_expr_mut(&mut self, node: &mut syn::Expr) {
        macro_rules! attrs {
            ($($variant:ident),*) => {
                match node { $(syn::Expr::$variant(value) => Some(&mut value.attrs),)* _ => None }
            }
        }
        let attributes = attrs!(
            Array, Assign, Async, Await, Binary, Block, Break, Call, Cast, Closure, Const,
            Continue, Field, ForLoop, Group, If, Index, Infer, Let, Lit, Loop, Macro, Match,
            MethodCall, Paren, Path, Range, RawAddr, Reference, Repeat, Return, Struct, Try,
            TryBlock, Tuple, Unary, Unsafe, While, Yield
        );
        if attributes.is_some_and(|attributes| !self.enabled(attributes)) {
            *node = syn::Expr::Verbatim(Default::default());
            return;
        }
        visit_mut::visit_expr_mut(self, node);
    }
    fn visit_signature_mut(&mut self, node: &mut syn::Signature) {
        node.inputs = std::mem::take(&mut node.inputs)
            .into_iter()
            .filter_map(|mut argument| {
                let attributes = match &mut argument {
                    syn::FnArg::Receiver(argument) => &mut argument.attrs,
                    syn::FnArg::Typed(argument) => &mut argument.attrs,
                };
                self.enabled(attributes).then_some(argument)
            })
            .collect();
        visit_mut::visit_signature_mut(self, node);
    }
    fn visit_block_mut(&mut self, node: &mut syn::Block) {
        node.stmts.retain_mut(|statement| match statement {
            syn::Stmt::Item(item) => attributes(item).is_none_or(|a| self.enabled(a)),
            syn::Stmt::Local(local) => self.enabled(&mut local.attrs),
            syn::Stmt::Macro(item) => self.enabled(&mut item.attrs),
            _ => true,
        });
        visit_mut::visit_block_mut(self, node);
    }
    fn visit_item_trait_mut(&mut self, node: &mut syn::ItemTrait) {
        node.items.retain_mut(|item| match item {
            syn::TraitItem::Fn(item) => self.enabled(&mut item.attrs),
            syn::TraitItem::Type(item) => self.enabled(&mut item.attrs),
            syn::TraitItem::Const(item) => self.enabled(&mut item.attrs),
            _ => true,
        });
        visit_mut::visit_item_trait_mut(self, node);
    }
    fn visit_fields_named_mut(&mut self, node: &mut syn::FieldsNamed) {
        node.named = std::mem::take(&mut node.named)
            .into_iter()
            .filter_map(|mut field| self.enabled(&mut field.attrs).then_some(field))
            .collect();
        visit_mut::visit_fields_named_mut(self, node);
    }
    fn visit_fields_unnamed_mut(&mut self, node: &mut syn::FieldsUnnamed) {
        node.unnamed = std::mem::take(&mut node.unnamed)
            .into_iter()
            .filter_map(|mut field| self.enabled(&mut field.attrs).then_some(field))
            .collect();
        visit_mut::visit_fields_unnamed_mut(self, node);
    }
    fn visit_expr_match_mut(&mut self, node: &mut syn::ExprMatch) {
        node.arms.retain_mut(|arm| self.enabled(&mut arm.attrs));
        visit_mut::visit_expr_match_mut(self, node);
    }
    fn visit_file_mut(&mut self, node: &mut syn::File) {
        if !self.enabled(&mut node.attrs) {
            node.items.clear();
            return;
        }
        node.items
            .retain_mut(|i| attributes(i).is_none_or(|a| self.enabled(a)));
        visit_mut::visit_file_mut(self, node);
    }
    fn visit_item_mod_mut(&mut self, node: &mut syn::ItemMod) {
        if let Some((_, items)) = &mut node.content {
            items.retain_mut(|i| attributes(i).is_none_or(|a| self.enabled(a)));
        }
        visit_mut::visit_item_mod_mut(self, node);
    }
    fn visit_item_impl_mut(&mut self, node: &mut syn::ItemImpl) {
        node.items.retain_mut(|i| match i {
            syn::ImplItem::Fn(i) => self.enabled(&mut i.attrs),
            syn::ImplItem::Const(i) => self.enabled(&mut i.attrs),
            syn::ImplItem::Type(i) => self.enabled(&mut i.attrs),
            _ => true,
        });
        visit_mut::visit_item_impl_mut(self, node);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nested_cfg_attributes_and_expression_gates_do_not_inflate_metrics() {
        let source = r#"
            #[cfg_attr(all(), cfg_attr(all(), cfg(any())))] fn disabled() {}
            fn active(#[cfg(any())] unused:u8) {
                #[cfg(any())] if true { if true {} }
                #[cfg(all())] if false {}
            }"#;
        let parsed = crate::metrics::parse_named("lib.rs", source, Some(&[]), "").unwrap();
        assert_eq!(parsed.file.methods.len(), 1);
        assert_eq!(parsed.file.methods[0].complexity, 2);
        assert_eq!(parsed.file.methods[0].parameter_count, 0);
    }
    #[test]
    fn exclusive_modules_and_conditional_paths_follow_actual_cfg() {
        let mut file = syn::parse_file("#[cfg(unix)] mod unix; #[cfg(windows)] #[cfg_attr(feature=\"alternate\", path=\"alt.rs\")] mod windows;").unwrap();
        Configuration::new(&["windows".into(), "feature=\"alternate\"".into()]).apply(&mut file);
        assert_eq!(file.items.len(), 1);
        let syn::Item::Mod(module) = &file.items[0] else {
            panic!()
        };
        assert_eq!(module.ident, "windows");
        assert!(module.attrs.iter().any(|a| a.path().is_ident("path")));
    }
}
