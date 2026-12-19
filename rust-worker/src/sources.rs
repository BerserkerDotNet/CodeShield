use crate::{compiler::Invocation, metrics, snapshot};
use anyhow::{bail, Context, Result};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

pub fn collect(root: &Path, invocation: &Invocation) -> Result<BTreeMap<String, metrics::Parsed>> {
    let mut files = BTreeMap::new();
    source(
        root,
        &invocation.source,
        invocation
            .source
            .parent()
            .context("Missing crate directory")?,
        "",
        invocation,
        &mut files,
    )?;
    Ok(files)
}

fn source(
    root: &Path,
    path: &Path,
    module_dir: &Path,
    namespace: &str,
    invocation: &Invocation,
    files: &mut BTreeMap<String, metrics::Parsed>,
) -> Result<()> {
    let path =
        fs::canonicalize(path).with_context(|| format!("Cannot read module {}", path.display()))?;
    let Some(relative) = snapshot::relative(root, &path) else {
        return Ok(());
    };
    if files.contains_key(&relative) {
        bail!("Source {relative} is included more than once in one compilation; ownership is ambiguous");
    }
    let text = fs::read_to_string(&path)?;
    let parsed = metrics::parse_named(&relative, &text, Some(&invocation.cfg), namespace)?;
    let items = parsed.syntax.items.clone();
    files.insert(relative, parsed);
    items_in(
        root,
        path.parent().context("No source parent")?,
        module_dir,
        namespace,
        &items,
        invocation,
        files,
    )
}

fn items_in(
    root: &Path,
    file_dir: &Path,
    module_dir: &Path,
    namespace: &str,
    items: &[syn::Item],
    invocation: &Invocation,
    files: &mut BTreeMap<String, metrics::Parsed>,
) -> Result<()> {
    for item in items {
        match item {
            syn::Item::Mod(module) => {
                let name = if namespace.is_empty() {
                    module.ident.to_string()
                } else {
                    format!("{namespace}::{}", module.ident)
                };
                let directory = module_dir.join(module.ident.to_string());
                if let Some((_, inner)) = &module.content {
                    items_in(
                        root, &directory, &directory, &name, inner, invocation, files,
                    )?;
                } else {
                    let declared = module.attrs.iter().find_map(|attr| {
                        if attr.path().is_ident("path") {
                            if let syn::Meta::NameValue(value) = &attr.meta {
                                if let syn::Expr::Lit(syn::ExprLit {
                                    lit: syn::Lit::Str(path),
                                    ..
                                }) = &value.value
                                {
                                    return Some(file_dir.join(path.value()));
                                }
                            }
                            None
                        } else {
                            None
                        }
                    });
                    let path = declared.unwrap_or_else(|| {
                        let ordinary = module_dir.join(format!("{}.rs", module.ident));
                        if ordinary.exists() {
                            ordinary
                        } else {
                            directory.join("mod.rs")
                        }
                    });
                    let nested = if path.file_name().is_some_and(|p| p == "mod.rs") {
                        path.parent().unwrap().to_path_buf()
                    } else {
                        path.with_extension("")
                    };
                    source(root, &path, &nested, &name, invocation, files)?;
                }
            }
            syn::Item::Macro(item) if item.mac.path.is_ident("include") => {
                let expression = syn::parse2::<syn::Expr>(item.mac.tokens.clone())?;
                let path = include_path(&expression, invocation)
                    .context("Cannot resolve include! source ownership")?;
                let path = file_dir.join(path);
                source(root, &path, module_dir, namespace, invocation, files)?;
            }
            _ => {}
        }
    }
    Ok(())
}

fn include_path(expression: &syn::Expr, invocation: &Invocation) -> Option<PathBuf> {
    use syn::{parse::Parser, punctuated::Punctuated, Token};
    match expression {
        syn::Expr::Lit(syn::ExprLit {
            lit: syn::Lit::Str(value),
            ..
        }) => Some(value.value().into()),
        syn::Expr::Macro(expr) if expr.mac.path.is_ident("env") => {
            let key = syn::parse2::<syn::LitStr>(expr.mac.tokens.clone()).ok()?;
            if key.value() == "OUT_DIR" {
                invocation.out_dir.clone()
            } else if key.value() == "CARGO_MANIFEST_DIR" {
                Some(invocation.manifest_dir.clone())
            } else {
                None
            }
        }
        syn::Expr::Macro(expr) if expr.mac.path.is_ident("concat") => {
            let pieces = Punctuated::<syn::Expr, Token![,]>::parse_terminated
                .parse2(expr.mac.tokens.clone())
                .ok()?;
            let strings = pieces
                .iter()
                .map(|piece| {
                    include_path(piece, invocation).map(|p| p.to_string_lossy().into_owned())
                })
                .collect::<Option<Vec<_>>>()?;
            Some(strings.concat().into())
        }
        _ => None,
    }
}
