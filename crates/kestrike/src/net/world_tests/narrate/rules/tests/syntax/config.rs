//! A node's attributes determine whether the rule scan includes the node.
//! A module declaration's `path` attribute names its source file.
//!
//! Unknown configuration predicates keep code in the rule scan.

use syn::ext::IdentExt;
use syn::punctuated::Punctuated;
use syn::{Attribute, Expr, Lit, Meta, Token, parse::ParseStream};

pub(super) fn key(path: &syn::Path, expected: &str) -> bool {
    path.get_ident()
        .is_some_and(|ident| ident.unraw() == expected)
}

/// A `cfg` or `cfg_attr` attribute makes the node's presence depend on the build.
pub(super) fn conditional(attrs: &[Attribute]) -> bool {
    attrs
        .iter()
        .any(|attr| key(attr.path(), "cfg") || key(attr.path(), "cfg_attr"))
}

fn predicate(input: ParseStream<'_>) -> syn::Result<Meta> {
    if input.peek(syn::LitBool) {
        let lit = input.parse::<syn::LitBool>()?;
        let word = if lit.value { "true" } else { "false" };
        Ok(Meta::Path(syn::Ident::new(word, lit.span()).into()))
    } else {
        input.parse()
    }
}

fn args(meta: &Meta) -> syn::Result<Punctuated<Meta, Token![,]>> {
    meta.require_list()?
        .parse_args_with(|input: ParseStream<'_>| {
            Punctuated::parse_terminated_with(input, predicate)
        })
}

fn truth(meta: &Meta) -> syn::Result<Option<bool>> {
    match meta {
        Meta::Path(path) if path.is_ident("true") => Ok(Some(true)),
        Meta::Path(path) if path.is_ident("false") => Ok(Some(false)),
        Meta::Path(_) => Ok(None),
        Meta::NameValue(value) if matches!(&value.value, Expr::Lit(lit) if matches!(lit.lit, Lit::Str(_))) => {
            Ok(None)
        }
        Meta::List(list) if key(&list.path, "not") => {
            let terms = args(meta)?;
            if terms.len() != 1 {
                return Err(syn::Error::new_spanned(meta, "not takes one cfg predicate"));
            }
            Ok(truth(&terms[0])?.map(|value| !value))
        }
        Meta::List(list) if key(&list.path, "all") || key(&list.path, "any") => {
            let neutral = key(&list.path, "all");
            let mut value = Some(neutral);
            for term in args(meta)? {
                match truth(&term)? {
                    Some(term) if term != neutral => value = Some(term),
                    None if value == Some(neutral) => value = None,
                    _ => {}
                }
            }
            Ok(value)
        }
        _ => Err(syn::Error::new_spanned(meta, "unsupported cfg predicate")),
    }
}

fn path_value(meta: &Meta) -> syn::Result<String> {
    if let Expr::Lit(lit) = &meta.require_name_value()?.value
        && let Lit::Str(lit) = &lit.lit
        && lit.suffix().is_empty()
    {
        Ok(lit.value())
    } else {
        Err(syn::Error::new_spanned(
            meta,
            "expected a module path literal",
        ))
    }
}

pub(super) struct Attributes {
    pub(super) active: bool,
    path: Option<syn::Result<String>>,
}

impl Attributes {
    pub(super) fn read(attrs: &[Attribute]) -> syn::Result<Self> {
        let mut policy = Self {
            active: true,
            path: None,
        };
        for attr in attrs {
            policy.apply(&attr.meta, true)?;
        }
        Ok(policy)
    }

    pub(super) fn module_path(self) -> syn::Result<Option<String>> {
        self.path.transpose()
    }

    fn apply(&mut self, meta: &Meta, applied: bool) -> syn::Result<()> {
        let path = meta.path();
        if key(path, "cfg") {
            let value = truth(&meta.require_list()?.parse_args_with(predicate)?)?;
            self.active &= !applied || value != Some(false);
        } else if key(path, "test")
            || path.segments.len() == 4
                && ["core", "prelude", "v1", "test"]
                    .into_iter()
                    .zip(&path.segments)
                    .all(|(name, seg)| seg.ident == name)
        {
            self.active &= !applied;
        } else if key(path, "path") {
            self.path = Some(if self.path.is_some() {
                Err(syn::Error::new_spanned(meta, "duplicate module path"))
            } else if applied {
                path_value(meta)
            } else {
                Err(syn::Error::new_spanned(meta, "conditional module path"))
            });
        } else if key(path, "cfg_attr") {
            let terms = args(meta)?;
            let mut terms = terms.iter();
            let predicate = terms
                .next()
                .ok_or_else(|| syn::Error::new_spanned(meta, "cfg_attr requires a predicate"))?;
            let value = truth(predicate)?;
            if value != Some(false) {
                for attr in terms {
                    self.apply(attr, applied && value == Some(true))?;
                }
            }
        }
        Ok(())
    }
}
