/// `form_functions` returns top-level functions in source order, pairing each name with its signature text normalized to single spaces between whitespace-separated tokens.
///
/// # Errors
///
/// `form_functions` returns `Err` on a Rust parse error, a `cfg` or `cfg_attr` attribute or `cfg!` invocation anywhere in the parsed syntax tree, or a violation of the `pub(super)` visibility requirement for top-level functions.
pub(super) fn form_functions(source: &str) -> Result<Vec<(String, String)>, String> {
    use syn::spanned::Spanned;
    use syn::visit::Visit;
    struct Selects(Vec<&'static str>);
    impl<'ast> Visit<'ast> for Selects {
        fn visit_attribute(&mut self, attribute: &'ast syn::Attribute) {
            if attribute.path().is_ident("cfg") || attribute.path().is_ident("cfg_attr") {
                self.0.push("an attribute `cfg`");
            }
            syn::visit::visit_attribute(self, attribute);
        }
        fn visit_macro(&mut self, called: &'ast syn::Macro) {
            if called
                .path
                .segments
                .last()
                .is_some_and(|last| last.ident == "cfg")
            {
                self.0.push("a macro `cfg!`");
            }
            selects_in(called.tokens.clone(), &mut self.0);
            syn::visit::visit_macro(self, called);
        }
    }
    fn selects_in(tokens: proc_macro2::TokenStream, found: &mut Vec<&'static str>) {
        use proc_macro2::{Delimiter, TokenTree};
        let trees: Vec<TokenTree> = tokens.into_iter().collect();
        let punct = |tree: Option<&TokenTree>, mark: char| matches!(tree, Some(TokenTree::Punct(punct)) if punct.as_char() == mark);
        for (at, tree) in trees.iter().enumerate() {
            match tree {
                TokenTree::Ident(ident) if ident == "cfg" && punct(trees.get(at + 1), '!') => {
                    found.push("a macro `cfg!`");
                }
                TokenTree::Punct(hash) if hash.as_char() == '#' => {
                    let inner = usize::from(punct(trees.get(at + 1), '!'));
                    if let Some(TokenTree::Group(group)) = trees.get(at + 1 + inner)
                        && group.delimiter() == Delimiter::Bracket
                        && matches!(group.stream().into_iter().next(),
                            Some(TokenTree::Ident(name)) if name == "cfg" || name == "cfg_attr")
                    {
                        found.push("an attribute `cfg`");
                    }
                }
                TokenTree::Group(group) => selects_in(group.stream(), found),
                _ => {}
            }
        }
    }
    let file =
        syn::parse_file(source).map_err(|error| format!("the form does not parse: {error}"))?;
    let mut selects = Selects(Vec::new());
    selects.visit_file(&file);
    if let Some(first) = selects.0.first() {
        return Err(format!("the form selects by {first}"));
    }
    let mut found = Vec::new();
    for item in &file.items {
        let syn::Item::Fn(function) = item else {
            continue;
        };
        let name = function.sig.ident.to_string();
        let own = matches!(&function.vis, syn::Visibility::Restricted(to)
            if to.in_token.is_none() && to.path.is_ident("super"));
        if !own {
            return Err(format!("{name}: a function other than `pub(super)`"));
        }
        let text = (source.get(function.sig.span().byte_range()))
            .ok_or_else(|| format!("{name}: the signature's span lies outside the form"))?;
        found.push((name, text.split_whitespace().collect::<Vec<_>>().join(" ")));
    }
    Ok(found)
}

/// The extracted text includes the outer attributes of the top-level function named `name`.
fn function_text<'s>(source: &'s str, name: &str) -> &'s str {
    use syn::spanned::Spanned;
    let file = syn::parse_file(source).expect("the form parses");
    let item =
        (file.items.iter()).find(|item| matches!(item, syn::Item::Fn(f) if f.sig.ident == name));
    &source[item.expect("the function").span().byte_range()]
}

pub(super) fn block_commented(source: &str, name: &str) -> String {
    let text = function_text(source, name);
    source.replacen(text, &format!("/*\n{text}\n*/"), 1)
}

pub(super) fn doubled(source: &str, name: &str) -> String {
    format!("{source}\n{}\n", function_text(source, name))
}
