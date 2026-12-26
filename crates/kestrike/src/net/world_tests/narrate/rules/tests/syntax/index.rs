//! The rule scan records events from one source file's syntax tree.
//!
//! Each rule expression resolves against the bindings in scope at that use.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, atomic::Ordering::Relaxed};

use proc_macro2::{Spacing, Span, TokenStream, TokenTree};
use syn::ext::IdentExt;
use syn::parse::Parser;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::{
    Attribute, Block, Expr, FnArg, Ident, Item, Lit, Member, Pat, Signature, Stmt, Visibility,
};

use super::{
    Bound, Call, Event, File, Function, Hiding, MACRO_CONSTANT, Owner, Site, Value, config,
    config::Attributes, modules,
};

mod bindings;
use bindings::{borrows_mut, peel, single_name};

const CONDITIONAL: &str = "conditional rule binding";
const QUALIFIER: &str = "a block item can rebind the module of the rule path";

macro_rules! attrs {
    ($node:expr, $kind:ident, $($variant:ident),+ $(,)?) => {
        match $node {
            $($kind::$variant(node) => &node.attrs,)+
            _ => &[],
        }
    };
}

fn expr_attrs(expr: &Expr) -> &[Attribute] {
    attrs!(
        expr, Expr, Array, Assign, Async, Await, Binary, Block, Break, Call, Cast, Closure, Const,
        Continue, Field, ForLoop, Group, If, Index, Infer, Let, Lit, Loop, Macro, Match,
        MethodCall, Paren, Path, Range, RawAddr, Reference, Repeat, Return, Struct, Try, TryBlock,
        Tuple, Unary, Unsafe, While, Yield
    )
}

fn pat_attrs(pat: &Pat) -> &[Attribute] {
    attrs!(
        pat,
        Pat,
        Const,
        Ident,
        Lit,
        Macro,
        Or,
        Paren,
        Path,
        Range,
        Reference,
        Rest,
        Slice,
        Struct,
        Tuple,
        TupleStruct,
        Type,
        Wild
    )
}

fn disabled(attrs: &[Attribute]) -> bool {
    Attributes::read(attrs).is_ok_and(|attrs| !attrs.active)
}

/// Whether a macro path names the library macro `expected`: `::core::` or
/// `::std::` rooted, or the bare name where the file defines and imports
/// no macro of that name. A relative `core::` path can name a local module.
fn library_macro(mac: &syn::Macro, expected: &str, shadowed: &BTreeSet<String>) -> bool {
    let path = &mac.path.segments;
    path.last()
        .is_some_and(|last| last.ident.unraw() == expected)
        && match path.len() {
            1 => mac.path.leading_colon.is_none() && !shadowed.contains(expected),
            2 => {
                mac.path.leading_colon.is_some()
                    && (path[0].ident == "core" || path[0].ident == "std")
            }
            _ => false,
        }
}

fn diverging_macro(mac: &syn::Macro, shadowed: &BTreeSet<String>) -> bool {
    library_macro(mac, "panic", shadowed) || library_macro(mac, "unreachable", shadowed)
}

/// The names a file's own items, imports and generic parameters bind, which
/// can shadow a library macro, a library type or a prelude value.
#[derive(Default)]
struct Spellings {
    shadowed: BTreeSet<String>,
    macros: BTreeSet<String>,
    /// A glob import stands as `*`, since it can bind any name over the
    /// prelude's.
    values: BTreeSet<String>,
    type_params: BTreeSet<String>,
}

impl<'ast> Visit<'ast> for Spellings {
    fn visit_item_macro(&mut self, item: &'ast syn::ItemMacro) {
        if let Some(ident) = &item.ident {
            self.shadowed.insert(name(ident));
            self.macros.insert(name(ident));
        } else {
            // An item macro can declare a value under a word of its input.
            let mut words = BTreeSet::new();
            collect_words(&item.mac.tokens, &mut words);
            let variants = ["Some", "None"].map(str::to_owned);
            self.values
                .extend(variants.into_iter().filter(|word| words.contains(word)));
        }
        visit::visit_item_macro(self, item);
    }

    fn visit_item_struct(&mut self, item: &'ast syn::ItemStruct) {
        self.shadowed.insert(name(&item.ident));
    }

    fn visit_item_enum(&mut self, item: &'ast syn::ItemEnum) {
        self.shadowed.insert(name(&item.ident));
    }

    fn visit_item_type(&mut self, item: &'ast syn::ItemType) {
        self.shadowed.insert(name(&item.ident));
    }

    fn visit_item_union(&mut self, item: &'ast syn::ItemUnion) {
        self.shadowed.insert(name(&item.ident));
    }

    fn visit_item_trait(&mut self, item: &'ast syn::ItemTrait) {
        self.shadowed.insert(name(&item.ident));
        visit::visit_item_trait(self, item);
    }

    fn visit_item_mod(&mut self, item: &'ast syn::ItemMod) {
        self.shadowed.insert(name(&item.ident));
        visit::visit_item_mod(self, item);
    }

    fn visit_item_const(&mut self, item: &'ast syn::ItemConst) {
        self.values.insert(name(&item.ident));
        visit::visit_item_const(self, item);
    }

    fn visit_item_static(&mut self, item: &'ast syn::ItemStatic) {
        self.values.insert(name(&item.ident));
        visit::visit_item_static(self, item);
    }

    fn visit_foreign_item_static(&mut self, item: &'ast syn::ForeignItemStatic) {
        self.values.insert(name(&item.ident));
    }

    fn visit_item_fn(&mut self, item: &'ast syn::ItemFn) {
        self.values.insert(name(&item.sig.ident));
        visit::visit_item_fn(self, item);
    }

    fn visit_use_name(&mut self, leaf: &'ast syn::UseName) {
        self.shadowed.insert(name(&leaf.ident));
        self.values.insert(name(&leaf.ident));
    }

    fn visit_use_rename(&mut self, alias: &'ast syn::UseRename) {
        self.shadowed.insert(name(&alias.rename));
        self.values.insert(name(&alias.rename));
    }

    fn visit_use_glob(&mut self, _: &'ast syn::UseGlob) {
        self.values.insert("*".to_owned());
    }

    fn visit_type_param(&mut self, param: &'ast syn::TypeParam) {
        self.type_params.insert(name(&param.ident));
        if param.ident.unraw() == "Option" {
            self.shadowed.insert(name(&param.ident));
        }
        visit::visit_type_param(self, param);
    }

    fn visit_const_param(&mut self, param: &'ast syn::ConstParam) {
        self.values.insert(name(&param.ident));
        visit::visit_const_param(self, param);
    }
}

fn conditional(attrs: &[Attribute]) -> bool {
    Attributes::read(attrs).is_ok_and(|attrs| attrs.conditional)
}

fn boolean(expr: &Expr) -> bool {
    use syn::BinOp::{And, Eq, Ge, Gt, Le, Lt, Ne, Or};
    match peel(expr) {
        Expr::Lit(node) => matches!(node.lit, Lit::Bool(_)),
        Expr::Binary(node) => matches!(
            node.op,
            Eq(_) | Ne(_) | Lt(_) | Le(_) | Gt(_) | Ge(_) | And(_) | Or(_)
        ),
        Expr::Unary(node) => matches!(node.op, syn::UnOp::Not(_)) && boolean(&node.expr),
        Expr::MethodCall(call) => call.method.unraw() == "any",
        _ => false,
    }
}

fn type_ends(ty: &syn::Type, expected: &str) -> bool {
    match ty {
        syn::Type::Paren(ty) => type_ends(&ty.elem, expected),
        syn::Type::Group(ty) => type_ends(&ty.elem, expected),
        syn::Type::Path(ty) => ty
            .path
            .segments
            .last()
            .is_some_and(|seg| seg.ident.unraw() == expected),
        _ => false,
    }
}

fn type_name(ty: &syn::Type) -> Option<String> {
    match ty {
        syn::Type::Paren(ty) => type_name(&ty.elem),
        syn::Type::Group(ty) => type_name(&ty.elem),
        syn::Type::Reference(ty) => type_name(&ty.elem),
        syn::Type::Path(ty) if ty.qself.is_none() => ty
            .path
            .segments
            .last()
            .map(|seg| seg.ident.unraw().to_string()),
        _ => None,
    }
}

fn stmt_attrs(stmt: &Stmt) -> &[Attribute] {
    match stmt {
        Stmt::Local(local) => &local.attrs,
        Stmt::Item(item) => item_attrs(item),
        Stmt::Expr(expr, _) => expr_attrs(expr),
        Stmt::Macro(node) => &node.attrs,
    }
}

fn item_attrs(item: &Item) -> &[Attribute] {
    attrs!(
        item,
        Item,
        Const,
        Enum,
        ExternCrate,
        Fn,
        ForeignMod,
        Impl,
        Macro,
        Mod,
        Static,
        Struct,
        Trait,
        TraitAlias,
        Type,
        Union,
        Use
    )
}

#[derive(Clone)]
enum Binding {
    Rule(Arc<Bound>, bool),
    Callable(usize, Callee),
    /// The name may refer to an unresolved binding or to the callable it
    /// shadows. If the callable is local, the index identifies it.
    Undetermined(Option<usize>, Hiding),
}

#[derive(Clone, Copy)]
enum Callee {
    /// A `fn` item that a block declares.
    Item,
    /// A closure that a `let` binds.
    Closure { mutable: bool },
}

impl Binding {
    /// A rule binding declared `mut` starts changed, whether or not a write reaches it.
    /// A sink that reads a changed binding reports "rule binding can be changed".
    fn rule(value: Value, mutable: bool) -> Self {
        Self::bound(value, mutable, false)
    }

    fn item(value: Value) -> Self {
        Self::bound(value, false, true)
    }

    fn bound(value: Value, mutable: bool, item: bool) -> Self {
        Self::Rule(
            Arc::new(Bound {
                value,
                changed: mutable.into(),
            }),
            item,
        )
    }

    /// Whether the binding can stand for a module of its name: a block
    /// import, or an item that a macro expansion may declare.
    fn rebinds_module(&self) -> bool {
        match self {
            Self::Undetermined(_, Hiding::Import) => true,
            Self::Rule(bound, true) => match &bound.value {
                Value::Unknown(reason) => *reason == MACRO_CONSTANT,
                Value::Declared(_) => true,
                _ => false,
            },
            _ => false,
        }
    }
}

#[derive(Default)]
struct Scope {
    locals: BTreeMap<String, Binding>,
    items: BTreeMap<String, Binding>,
    /// A name in `qualifiers` can denote a module alongside its binding in
    /// `locals` or `items`.
    qualifiers: BTreeSet<String>,
    /// The identity of each inline module the block declares, by name.
    modules: BTreeMap<String, String>,
    /// `types` maps bound names to type names.
    types: BTreeMap<String, String>,
    words: BTreeMap<String, BTreeSet<String>>,
    /// `handed` holds words from the block's active statement macro inputs.
    handed: BTreeSet<String>,
}

enum OpaqueSource {
    /// Unparsed syntax, whose declarations stay in its block.
    Syntax,
    /// An attribute's tokens, whose declarations the scan reads across the
    /// attribute's module.
    Attribute,
    /// A macro's tokens. A definition's `Self` stands for the type of each
    /// impl where the macro expands.
    Macro { item: bool, definition: bool },
}

struct Slots<T> {
    values: Vec<T>,
    first_conditional: Option<usize>,
    min_arity: usize,
}

impl<T> Slots<T> {
    fn stable(&self, index: usize) -> bool {
        self.first_conditional.is_none_or(|first| index < first)
    }

    fn contains_arity(&self, n: usize) -> bool {
        (self.min_arity..=self.values.len()).contains(&n)
    }
}

struct Index {
    file: File,
    owner: usize,
    function: Option<usize>,
    observing_return: bool,
    block: Option<(super::Place, super::Place)>,
    scopes: Vec<Scope>,
    block_functions: BTreeMap<*const Signature, usize>,
    attribute_owners: BTreeMap<usize, usize>,
    /// The inline modules that enclose the visited node, outermost first.
    /// Each entry pairs the module's declaration part with the identity
    /// that `inline_name` joins.
    inline: Vec<(modules::Part, String)>,
    history_ending: bool,
    test_gated: bool,
    /// Whether the `use` item being read stands under an undecided `cfg`.
    conditional_import: bool,
    /// The macro names the file defines or imports.
    shadowed: BTreeSet<String>,
    values: BTreeSet<String>,
    is_failure_impl: bool,
    is_violation_impl: bool,
    /// Whether the nearest impl, trait or inline module that encloses the
    /// visited node is a trait or a trait impl. The scan treats the methods
    /// and the macro-written functions there as reachable from outside the
    /// scanned sources. An expression or type macro clears it, since the
    /// functions it writes stand outside the item list.
    is_trait_impl: bool,
    /// Whether an enclosing impl stands under a `cfg` predicate the scan
    /// cannot decide.
    conditional_impl: bool,
    /// Whether the file or an enclosing item stands under a `cfg` predicate
    /// the scan cannot decide.
    conditional_item: bool,
    impl_owner: Option<Vec<String>>,
    /// The names of the macros whose parsed inputs enclose the visited
    /// node, outermost first.
    macro_names: Vec<String>,
    /// The block that holds the outermost macro of `macro_names`.
    macro_block: Option<(super::Place, super::Place)>,
    /// The pruning owner of the outermost macro of `macro_names`.
    macro_owner: usize,
    /// The inline modules that enclose the outermost macro of
    /// `macro_names`, as `inline_name` joins them.
    macro_inline: String,
    /// Each set holds the constant names of one enclosing block's macros and each name in the
    /// tokens of that block's macro definitions.
    macro_defined: Vec<BTreeSet<String>>,
    /// `definitions` maps each macro name to the words of its
    /// `macro_rules!` definitions in the scanned sources.
    definitions: Arc<Definitions>,
}

pub(super) type Definitions = BTreeMap<String, BTreeSet<String>>;

/// When `text` lexes as a `TokenStream` that nests at most `MAX_NESTING`
/// deep, `definitions` adds each `macro_rules!` body's words to `out`
/// under the macro's name.
pub(super) fn definitions(text: &str, out: &mut Definitions) {
    if !text.contains("macro_rules") {
        return;
    }
    let Ok(tokens) = text.parse::<TokenStream>() else {
        return;
    };
    if nesting(&tokens) > MAX_NESTING {
        return;
    }
    for level in token_levels(&tokens) {
        for window in level.windows(4) {
            if let [
                TokenTree::Ident(keyword),
                TokenTree::Punct(bang),
                TokenTree::Ident(ident),
                TokenTree::Group(body),
            ] = window
                && keyword == "macro_rules"
                && bang.as_char() == '!'
            {
                candidate_words(&body.stream(), out.entry(name(ident)).or_default());
            }
        }
    }
}

pub(super) fn parse(path: &str, text: &str, definitions: &Arc<Definitions>) -> File {
    let mut index = Index {
        file: File {
            path: path.to_owned(),
            found: Vec::new(),
            owners: vec![Owner::default()],
            functions: Vec::new(),
            modules: Vec::new(),
            includes: Vec::new(),
            include_modules: Vec::new(),
            conditional_includes: BTreeSet::new(),
            possible_modules: BTreeSet::new(),
            item_macros: BTreeMap::new(),
            macros: BTreeSet::new(),
            type_params: BTreeSet::new(),
            guarded: Vec::new(),
        },
        owner: 0,
        function: None,
        observing_return: false,
        block: None,
        scopes: Vec::new(),
        block_functions: BTreeMap::new(),
        attribute_owners: BTreeMap::new(),
        inline: Vec::new(),
        history_ending: false,
        test_gated: false,
        conditional_import: false,
        shadowed: BTreeSet::new(),
        values: BTreeSet::new(),
        is_failure_impl: false,
        is_violation_impl: false,
        is_trait_impl: false,
        conditional_impl: false,
        conditional_item: false,
        impl_owner: None,
        macro_names: Vec::new(),
        macro_block: None,
        macro_owner: 0,
        macro_inline: String::new(),
        macro_defined: Vec::new(),
        definitions: Arc::clone(definitions),
    };
    if let Ok(tokens) = text.parse::<TokenStream>()
        && nesting(&tokens) > MAX_NESTING
    {
        index.error(
            Span::call_site(),
            format!("source nests delimiters deeper than {MAX_NESTING}"),
        );
        return index.file;
    }
    match syn::parse_file(text) {
        Ok(file) if disabled(&file.attrs) => {
            for item in &file.items {
                index.inactive_item(item);
            }
        }
        Ok(file) if index.active(&file.attrs) => {
            let mut spellings = Spellings::default();
            spellings.visit_file(&file);
            index.shadowed = spellings.shadowed;
            index.values = spellings.values;
            index.file.macros = spellings.macros;
            index.file.type_params = spellings.type_params;
            index.visit_file(&file)
        }
        Ok(_) => {}
        Err(error) => index.error(error.span(), format!("cannot parse Rust source: {error}")),
    }
    index.file
}

fn name(ident: &Ident) -> String {
    ident.unraw().to_string()
}

/// The parser and the token walkers recurse per nested group.
const MAX_NESTING: usize = 128;

/// The `pending` stack keeps the walk's call depth constant even when
/// nesting exceeds `MAX_NESTING`.
fn nesting(tokens: &TokenStream) -> usize {
    let mut deepest = 0;
    let mut pending = vec![(tokens.clone(), 0)];
    while let Some((stream, depth)) = pending.pop() {
        deepest = usize::max(deepest, depth);
        for token in stream {
            if let TokenTree::Group(group) = token {
                pending.push((group.stream(), depth + 1));
            }
        }
    }
    deepest
}

fn rule_name(word: &str) -> bool {
    word.len() > 1
        && word
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
}

/// The names a macro's tokens write after `fn` or between `use` and `;`,
/// through their groups.
fn macro_callables(tokens: &TokenStream) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    let mut in_use = false;
    let mut after_fn = false;
    for token in tokens.clone() {
        match token {
            TokenTree::Ident(ident) => {
                let word = name(&ident);
                if after_fn || in_use && word != "use" && !module_keyword(&ident) {
                    names.insert(word.clone());
                }
                after_fn = word == "fn";
                in_use |= word == "use";
            }
            TokenTree::Group(group) => {
                if in_use {
                    let mut inner = BTreeSet::new();
                    collect_words(&group.stream(), &mut inner);
                    names.extend(inner);
                }
                names.extend(macro_callables(&group.stream()));
                after_fn = false;
            }
            TokenTree::Punct(punct) => {
                if punct.as_char() == ';' {
                    in_use = false;
                }
                after_fn = false;
            }
            TokenTree::Literal(_) => after_fn = false,
        }
    }
    names
}

fn pat_names(pat: &Pat, out: &mut Vec<String>) {
    struct Names<'a>(&'a mut Vec<String>);
    impl<'ast> Visit<'ast> for Names<'_> {
        fn visit_pat_ident(&mut self, pat: &'ast syn::PatIdent) {
            self.0.push(name(&pat.ident));
            visit::visit_pat_ident(self, pat);
        }
    }
    Names(out).visit_pat(pat);
}

/// `nested_items` returns the first nested `Item` on each syntax path
/// through `item`.
fn nested_items(item: &Item) -> Vec<&Item> {
    struct Items<'a>(Vec<&'a Item>);
    impl<'ast> Visit<'ast> for Items<'ast> {
        fn visit_item(&mut self, item: &'ast Item) {
            self.0.push(item);
        }
    }
    let mut items = Items(Vec::new());
    visit::visit_item(&mut items, item);
    items.0
}

fn macro_glob(tokens: &TokenStream) -> bool {
    let mut in_use = false;
    for token in tokens.clone() {
        match token {
            TokenTree::Ident(ident) => in_use |= ident == "use",
            TokenTree::Punct(punct) if punct.as_char() == '*' && in_use => return true,
            TokenTree::Punct(punct) if punct.as_char() == ';' => in_use = false,
            TokenTree::Group(group)
                if macro_glob(&group.stream())
                    || in_use && group.stream().to_string().contains('*') =>
            {
                return true;
            }
            _ => {}
        }
    }
    false
}

/// Block macros can declare both modules and types.
fn macro_modules(tokens: &TokenStream, names: &mut BTreeSet<String>) {
    let mut after_mod = false;
    for token in tokens.clone() {
        match token {
            TokenTree::Ident(ident) => {
                let word = name(&ident);
                if after_mod {
                    names.insert(word.clone());
                }
                after_mod = matches!(
                    word.as_str(),
                    "mod" | "struct" | "enum" | "union" | "trait" | "type"
                );
            }
            TokenTree::Group(group) => {
                macro_modules(&group.stream(), names);
                after_mod = false;
            }
            _ => after_mod = false,
        }
    }
}

/// Each identifier of an expression, the tokens of its macros included.
fn expr_words(expr: &Expr) -> BTreeSet<String> {
    struct Words(BTreeSet<String>);
    impl<'ast> Visit<'ast> for Words {
        fn visit_ident(&mut self, ident: &'ast Ident) {
            self.0.insert(name(ident));
        }

        fn visit_macro(&mut self, mac: &'ast syn::Macro) {
            visit::visit_macro(self, mac);
            collect_words(&mac.tokens, &mut self.0);
        }
    }
    let mut words = Words(BTreeSet::new());
    words.visit_expr(expr);
    words.0
}

/// Each identifier of a token stream, through its groups.
fn collect_words(tokens: &TokenStream, words: &mut BTreeSet<String>) {
    for token in tokens.clone() {
        match token {
            TokenTree::Ident(ident) => {
                words.insert(name(&ident));
            }
            TokenTree::Group(group) => collect_words(&group.stream(), words),
            _ => {}
        }
    }
}

fn candidate_words(tokens: &TokenStream, words: &mut BTreeSet<String>) {
    for token in tokens.clone() {
        match token {
            TokenTree::Ident(ident) => {
                let spelled = ident.to_string();
                if spelled.starts_with("r#") {
                    words.insert(spelled);
                }
                words.insert(name(&ident));
            }
            TokenTree::Group(group) => candidate_words(&group.stream(), words),
            _ => {}
        }
    }
}

fn applied(meta: &syn::Meta, each: &mut impl FnMut(&syn::Meta)) {
    if config::key(meta.path(), "cfg_attr") {
        if let Ok((condition, attrs)) = config::cfg_attr(meta)
            && condition != Some(false)
        {
            for meta in &attrs {
                applied(meta, each);
            }
        }
    } else if !["cfg", "path", "test"]
        .iter()
        .any(|name| config::key(meta.path(), name))
    {
        each(meta);
    }
}

/// `Declared` tracks declarations and potential rule sinks in known-false
/// macro input.
#[derive(Default)]
struct Declared {
    names: Vec<Ident>,
    streams: Vec<TokenStream>,
    modules: Vec<Span>,
    /// `sinks` marks each `Violation` identifier as a potential rule sink.
    sinks: Vec<Span>,
}

impl<'ast> Visit<'ast> for Declared {
    fn visit_ident(&mut self, ident: &'ast Ident) {
        if ident.unraw() == "Violation" {
            self.sinks.push(ident.span());
        }
    }

    fn visit_item_const(&mut self, item: &'ast syn::ItemConst) {
        self.names.push(item.ident.clone());
        visit::visit_item_const(self, item);
    }

    fn visit_item_static(&mut self, item: &'ast syn::ItemStatic) {
        self.names.push(item.ident.clone());
        visit::visit_item_static(self, item);
    }

    fn visit_foreign_item_static(&mut self, item: &'ast syn::ForeignItemStatic) {
        self.names.push(item.ident.clone());
    }

    fn visit_trait_item_const(&mut self, item: &'ast syn::TraitItemConst) {
        self.names.push(item.ident.clone());
        visit::visit_trait_item_const(self, item);
    }

    fn visit_impl_item_const(&mut self, item: &'ast syn::ImplItemConst) {
        self.names.push(item.ident.clone());
        visit::visit_impl_item_const(self, item);
    }

    fn visit_item_use(&mut self, item: &'ast syn::ItemUse) {
        let mut renames = Vec::new();
        rule_renames(&item.tree, true, &mut renames);
        self.names.extend(renames.into_iter().cloned());
        visit::visit_item_use(self, item);
    }

    fn visit_item_mod(&mut self, item: &'ast syn::ItemMod) {
        if item.content.is_none()
            || Attributes::read(&item.attrs)
                .and_then(Attributes::module_path)
                .map_or(true, |path| path.is_some())
        {
            self.modules.push(item.ident.span());
        }
        visit::visit_item_mod(self, item);
    }

    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        self.streams.push(mac.tokens.clone());
    }

    fn visit_token_stream(&mut self, tokens: &'ast TokenStream) {
        self.streams.push(tokens.clone());
    }
}

/// Whether verbatim tokens hold a `use` item, which the parser keeps as
/// verbatim where a group has a `::`-rooted member.
fn verbatim_use(tokens: &TokenStream) -> bool {
    (|input: syn::parse::ParseStream<'_>| {
        input.call(Attribute::parse_outer)?;
        input.parse::<Visibility>()?;
        input.parse::<syn::Token![use]>()?;
        input.parse::<TokenStream>()
    })
    .parse2(tokens.clone())
    .is_ok()
}

/// The outer attributes and the name of a foreign static written with a
/// `safe` or `unsafe` qualifier.
fn verbatim_static(tokens: &TokenStream) -> Option<(Vec<Attribute>, Ident)> {
    (|input: syn::parse::ParseStream<'_>| {
        let attrs = input.call(Attribute::parse_outer)?;
        input.parse::<Visibility>()?;
        if input.peek(syn::Token![unsafe]) {
            input.parse::<syn::Token![unsafe]>()?;
        } else if input
            .fork()
            .parse::<Ident>()
            .is_ok_and(|word| word == "safe")
        {
            input.parse::<Ident>()?;
        }
        input.parse::<syn::Token![static]>()?;
        if input.peek(syn::Token![mut]) {
            input.parse::<syn::Token![mut]>()?;
        }
        let ident = input.parse::<Ident>()?;
        input.parse::<TokenStream>()?;
        Ok((attrs, ident))
    })
    .parse2(tokens.clone())
    .ok()
}

/// The relative path of an `include!` of the core or standard library.
fn included_path(mac: &syn::Macro, shadowed: &BTreeSet<String>) -> Option<String> {
    let library = library_macro(mac, "include", shadowed);
    let path = syn::parse2::<syn::LitStr>(mac.tokens.clone()).ok()?;
    (library && path.suffix().is_empty()).then(|| path.value())
}

fn macro_constant(name: &str) -> Value {
    if rule_name(name) {
        Value::Declared(name.to_owned())
    } else {
        Value::Unknown(MACRO_CONSTANT)
    }
}

/// A `use` alias for `self`, `crate` or `super` binds only in the type
/// namespace.
fn module_keyword(ident: &Ident) -> bool {
    ident == "self" || ident == "crate" || ident == "super"
}

/// The names an import binds, with `*` for a glob. A `self` leaf binds
/// the name of its parent path segment.
fn bound_names(tree: &syn::UseTree, parent: Option<&Ident>, out: &mut Vec<String>) {
    use syn::UseTree;
    match tree {
        UseTree::Path(path) => bound_names(&path.tree, Some(&path.ident), out),
        UseTree::Group(group) => {
            for tree in &group.items {
                bound_names(tree, parent, out);
            }
        }
        UseTree::Name(leaf) if leaf.ident == "self" => out.extend(parent.map(name)),
        UseTree::Name(leaf) => out.push(name(&leaf.ident)),
        UseTree::Rename(alias) if alias.rename != "_" => out.push(name(&alias.rename)),
        UseTree::Rename(_) => {}
        UseTree::Glob(_) => out.push("*".to_owned()),
    }
}

/// `{name}@?` marks an undetermined module binding. Paths through that
/// binding remain unresolved.
fn undetermined_module(name: &str) -> String {
    format!("{name}@?")
}

/// The rule-named names an import binds by a rename of another spelling.
/// In a macro's input, where the expansion decides what the import binds,
/// a same-spelling rename and a plain import count as well.
fn rule_renames<'a>(tree: &'a syn::UseTree, quoted: bool, out: &mut Vec<&'a Ident>) {
    use syn::UseTree;
    match tree {
        UseTree::Path(path) => rule_renames(&path.tree, quoted, out),
        UseTree::Group(group) => {
            for tree in &group.items {
                rule_renames(tree, quoted, out);
            }
        }
        UseTree::Rename(alias)
            if !module_keyword(&alias.ident)
                && (quoted || name(&alias.ident) != name(&alias.rename))
                && rule_name(&name(&alias.rename)) =>
        {
            out.push(&alias.rename);
        }
        UseTree::Name(leaf) if quoted && rule_name(&name(&leaf.ident)) => out.push(&leaf.ident),
        _ => {}
    }
}

fn compound_write(op: &syn::BinOp) -> bool {
    use syn::BinOp::*;
    matches!(
        op,
        AddAssign(_)
            | SubAssign(_)
            | MulAssign(_)
            | DivAssign(_)
            | RemAssign(_)
            | BitXorAssign(_)
            | BitAndAssign(_)
            | BitOrAssign(_)
            | ShlAssign(_)
            | ShrAssign(_)
    )
}

fn path_names(path: &syn::Path) -> Vec<String> {
    path.segments.iter().map(|seg| name(&seg.ident)).collect()
}

fn fact_path(path: &syn::Path) -> Vec<String> {
    let mut names = path_names(path);
    if path.leading_colon.is_some() {
        names.insert(0, String::new());
    }
    names
}

fn inherent_owner(item: &syn::ItemImpl) -> Option<Vec<String>> {
    if item.trait_.is_none()
        && let syn::Type::Path(owner) = &*item.self_ty
        && owner.qself.is_none()
        && owner.path.leading_colon.is_none()
        && owner
            .path
            .segments
            .iter()
            .all(|seg| seg.arguments.is_empty())
    {
        Some(path_names(&owner.path))
    } else {
        None
    }
}

fn ends(path: &syn::Path, prefix: &str, last: &str) -> bool {
    let mut parts = path.segments.iter().rev();
    parts.next().is_some_and(|part| part.ident.unraw() == last)
        && parts
            .next()
            .is_some_and(|part| part.ident.unraw() == prefix)
}

fn literal(expr: &Expr) -> Option<String> {
    if let Expr::Lit(expr) = expr
        && let Lit::Str(lit) = &expr.lit
        && !lit.token().to_string().starts_with('r')
    {
        Some(lit.value())
    } else {
        None
    }
}

impl Index {
    /// A module that a block declares is private to that block. The
    /// identifier's starting byte offset distinguishes the same-named
    /// modules of a file's blocks.
    fn module_identity(&self, ident: &Ident) -> String {
        if self.scopes.is_empty() {
            name(ident)
        } else {
            format!("{}@{}", name(ident), ident.span().byte_range().start)
        }
    }

    /// An inline declaration's label ends in the module's identity; an
    /// external declaration's label ends in its name, the file's module.
    fn declaration(
        &self,
        item: &syn::ItemMod,
        external: modules::Part,
        identity: &str,
        is_inline: bool,
        active: bool,
    ) -> modules::Declaration {
        let last = if is_inline { identity } else { &external.name };
        let label = format!("{}{last}/", self.inline_name());
        modules::Declaration {
            inline: self.inline.iter().map(|(part, _)| part.clone()).collect(),
            place: item.ident.span().into(),
            external,
            label,
            is_inline,
            active,
            test_gated: self.test_gated || Attributes::test_only(&item.attrs),
            conditional: conditional(&item.attrs),
        }
    }

    fn inline_name(&self) -> String {
        self.inline
            .iter()
            .map(|(_, identity)| format!("{identity}/"))
            .collect()
    }

    fn site(&self, span: Span) -> Site {
        Site {
            place: span.into(),
            owner: self.owner,
            inline: self.inline_name(),
            impl_owner: self.impl_owner.clone(),
        }
    }

    fn push(&mut self, span: Span, event: Event) {
        self.file.found.push((self.site(span), event));
    }

    /// A possible declaration of a macro's parsed input stands in the
    /// invocation's module and block, since the expansion can lift it out
    /// of an inline module or a block of the input, and in the block that
    /// holds it.
    fn push_quoted(
        &mut self,
        span: Span,
        event: impl Fn(Option<(super::Place, super::Place)>) -> Option<Event>,
    ) {
        let mut placed = Vec::new();
        if self.macro_names.is_empty() {
            placed.push((self.site(span), self.block));
        } else {
            let mut invocation = self.site(span);
            invocation.owner = self.macro_owner;
            if self.macro_inline != self.inline_name() {
                let mut site = self.site(span);
                site.inline = self.macro_inline.clone();
                site.owner = self.macro_owner;
                placed.push((site, self.macro_block));
            }
            placed.push((invocation, self.macro_block));
            if self.block != self.macro_block {
                placed.push((self.site(span), self.block));
            }
        }
        for (site, block) in placed {
            if let Some(event) = event(block) {
                self.file.found.push((site, event));
            }
        }
    }

    fn error(&mut self, span: Span, message: impl Into<String>) {
        self.push(span, Event::Error(message.into()));
    }

    fn checked_attrs(&mut self, attrs: &[Attribute]) -> Option<Attributes> {
        match Attributes::read(attrs) {
            Ok(attrs) => attrs.active.then_some(attrs),
            Err(err) => {
                self.error(err.span(), err.to_string());
                None
            }
        }
    }

    fn active(&mut self, attrs: &[Attribute]) -> bool {
        self.checked_attrs(attrs).is_some()
    }

    /// A path whose first segment names an inline module of an enclosing
    /// block names that module's identity. An expression's single segment
    /// is a value; an import's single segment can name the module. A block
    /// glob can bind an ordinary first segment that no enclosing block
    /// declares, so that segment stays undetermined.
    fn block_path(&self, mut parts: Vec<String>) -> Vec<String> {
        if parts.len() > 1 {
            let declared = self
                .scopes
                .iter()
                .any(|scope| scope.modules.contains_key(&parts[0]));
            parts = self.module_path(parts);
            let ordinary = !matches!(parts[0].as_str(), "" | "crate" | "self" | "super" | "Self");
            if !declared
                && ordinary
                && self
                    .scopes
                    .iter()
                    .any(|scope| scope.modules.contains_key("*"))
            {
                parts[0] = undetermined_module(&parts[0]);
            }
        }
        parts
    }

    fn module_path(&self, mut parts: Vec<String>) -> Vec<String> {
        let Some(first) = parts.first() else {
            return parts;
        };
        let mut glob = false;
        for scope in self.scopes.iter().rev() {
            if let Some(identity) = scope.modules.get(first) {
                parts[0] = if glob {
                    undetermined_module(first)
                } else {
                    identity.clone()
                };
                return parts;
            }
            glob |= scope.modules.contains_key("*");
        }
        parts
    }

    fn lookup(&self, name: &str) -> Option<&Binding> {
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| scope.locals.get(name).or_else(|| scope.items.get(name)))
    }

    /// The type a method call's receiver names: the impl's own type for
    /// `self`, and for a plain name the type its nearest binding records.
    /// `receiver_type` returns `None` when `peel(receiver)` yields anything
    /// other than an unqualified identifier, or when the nearest binding
    /// records no type.
    fn receiver_type(&self, receiver: &Expr) -> Option<String> {
        let Expr::Path(path) = peel(receiver) else {
            return None;
        };
        let ident = path.path.get_ident().filter(|_| path.qself.is_none())?;
        if ident == "self" {
            return self.impl_owner.as_ref()?.last().cloned();
        }
        let key = name(ident);
        let scope = self
            .scopes
            .iter()
            .rev()
            .find(|scope| scope.locals.contains_key(&key) || scope.items.contains_key(&key))?;
        scope.types.get(&key).cloned()
    }

    /// Records in the innermost scope the type that a `let` gives the names
    /// it binds: `ty` for a typed single-name pattern, and an unknown type
    /// for each other name, so each new binding shadows the earlier
    /// binding's type along with its name.
    fn retype(&mut self, names: &[String], ty: Option<String>) {
        let Some(scope) = self.scopes.last_mut() else {
            return;
        };
        for bound in names {
            scope.types.remove(bound);
        }
        if let (Some(ty), [bound]) = (ty, names) {
            scope.types.insert(bound.clone(), ty);
        }
    }

    fn reword(&mut self, words: Option<(String, BTreeSet<String>)>) {
        if let (Some((bound, words)), Some(scope)) = (words, self.scopes.last_mut()) {
            scope.words.insert(bound, words);
        }
    }

    fn let_words(&self, name: &str) -> Option<&BTreeSet<String>> {
        self.scopes
            .iter()
            .rev()
            .find(|scope| scope.locals.contains_key(name) || scope.items.contains_key(name))?
            .words
            .get(name)
    }

    /// `glob_over_binding` returns true when the first relevant scope
    /// outward contains a block glob. A local or item named `name` takes
    /// precedence over a glob in the same scope.
    fn glob_over_binding(&self, name: &str) -> bool {
        for scope in self.scopes.iter().rev() {
            if scope.locals.contains_key(name) || scope.items.contains_key(name) {
                return false;
            }
            if scope.modules.contains_key("*") {
                return true;
            }
        }
        false
    }

    fn register(
        &mut self,
        attrs: &[Attribute],
        sig: &Signature,
        visible: bool,
        associated: bool,
    ) -> usize {
        let id = self.file.functions.len();
        let site = self.site(sig.ident.span());
        let inputs = self.active_params(sig);
        let arity = inputs.values.len();
        let min_arity = inputs.min_arity;
        self.file.functions.push(Function {
            name: name(&sig.ident),
            site,
            visible,
            // A known-false receiver leaves the function a free one.
            method: sig
                .receiver()
                .is_some_and(|receiver| !disabled(&receiver.attrs)),
            associated,
            arity,
            min_arity,
            local: !self.scopes.is_empty(),
            // A trait's default method stands in the trait, outside the
            // module's free functions, so it shadows no helper for certain.
            definite: self.macro_names.is_empty()
                && !conditional(attrs)
                && !self.conditional_impl
                && !(self.is_trait_impl && !associated),
            changed: false,
            returns: Vec::new(),
        });
        id
    }

    fn function(
        &mut self,
        attrs: &[Attribute],
        sig: &Signature,
        body: &Block,
        visible: bool,
        associated: bool,
    ) {
        let local_impl = associated && !self.scopes.is_empty();
        let quoted = !self.macro_names.is_empty() && !self.scopes.is_empty();
        let saved_owner = self.impl_owner.clone();
        if !associated {
            self.impl_owner = None;
        }
        let id = self
            .block_functions
            .remove(&std::ptr::from_ref(sig))
            .unwrap_or_else(|| self.register(attrs, sig, visible, associated));
        let previous = self.function.replace(id);
        let saved_return = std::mem::replace(&mut self.observing_return, false);
        // A nested function sees each enclosing block's items, modules and
        // module qualifiers in that block's own scope, nearest last, and
        // binds its parameters in a scope of its own.
        let mut visible: Vec<Scope> = self
            .scopes
            .iter()
            .map(|scope| Scope {
                items: scope.items.clone(),
                modules: scope.modules.clone(),
                qualifiers: scope.qualifiers.clone(),
                handed: scope.handed.clone(),
                ..Scope::default()
            })
            .collect();
        visible.push(Scope::default());
        let scopes = std::mem::replace(&mut self.scopes, visible);
        self.visit_signature(sig);
        let inputs = self.active_params(sig);
        for (arg, input) in inputs.values.iter().enumerate() {
            self.bind_pattern(input, |_, projection| match projection {
                Some([]) if quoted => Value::Unknown("opaque block helper binding"),
                Some([]) if local_impl => Value::Unknown("local impl helper calls are unresolved"),
                Some([]) if inputs.stable(arg) => Value::Parameter(id, arg),
                Some([]) => Value::Unknown("conditional rule parameter slot"),
                _ => Value::Unknown("unsupported parameter pattern"),
            });
        }
        for input in &sig.inputs {
            if let FnArg::Typed(input) = input
                && let Some(pat) = single_name(&input.pat)
                && let Some(ty) = type_name(&input.ty)
                && let Some(scope) = self.scopes.last_mut()
            {
                scope.types.insert(name(&pat.ident), ty);
            }
        }
        let inspect = super::super::FORWARDS.iter().any(|(path, _, _, how)| {
            *path == self.file.path && matches!(how, super::super::Forward::Returns(target) if *target == self.file.functions[id].name)
        });
        self.observing_return = inspect;
        self.walk_block(body, inspect);
        self.scopes = scopes;
        self.function = previous;
        self.observing_return = saved_return;
        self.impl_owner = saved_owner;
    }

    fn named_closure(&mut self, ident: &Ident, closure: &syn::ExprClosure) -> usize {
        let id = self.file.functions.len();
        let inputs = self.slots(closure.inputs.iter().map(|pat| (pat, pat_attrs(pat))));
        let arity = inputs.values.len();
        let min_arity = inputs.min_arity;
        self.file.functions.push(Function {
            name: name(ident),
            site: self.site(ident.span()),
            visible: false,
            method: false,
            associated: false,
            arity,
            min_arity,
            local: true,
            definite: true,
            changed: false,
            returns: Vec::new(),
        });
        self.closure(closure, Some(id));
        id
    }

    fn closure(&mut self, closure: &syn::ExprClosure, id: Option<usize>) {
        let saved_return = std::mem::replace(&mut self.observing_return, false);
        for attr in &closure.attrs {
            self.visit_attribute(attr);
        }
        if let Some(lifetimes) = &closure.lifetimes {
            self.visit_bound_lifetimes(lifetimes);
        }
        for pat in &closure.inputs {
            self.visit_pat(pat);
        }
        self.visit_return_type(&closure.output);
        let previous = self.function;
        if id.is_some() {
            self.function = id;
        }
        self.scopes.push(Scope::default());
        let inputs = self.slots(closure.inputs.iter().map(|pat| (pat, pat_attrs(pat))));
        for (index, pat) in inputs.values.iter().enumerate() {
            self.bind_pattern(pat, |ident, projection| match (id, projection) {
                (Some(id), Some([])) if inputs.stable(index) => Value::Parameter(id, index),
                (Some(_), Some([])) => Value::Unknown("conditional rule parameter slot"),
                (None, _) => Value::Unbound(name(ident), previous, None),
                _ => Value::Unknown("unsupported closure parameter"),
            });
        }
        self.visit_expr(&closure.body);
        self.scopes.pop();
        self.function = previous;
        self.observing_return = saved_return;
    }

    fn visit_owned_item(&mut self, item: &Item) {
        if !self.active(item_attrs(item)) {
            return self.inactive_item(item);
        }
        let candidate = match item {
            Item::Fn(item) if matches!(item.vis, Visibility::Inherited) => Some(&item.sig.ident),
            Item::Const(item) if matches!(item.vis, Visibility::Inherited) => Some(&item.ident),
            Item::Static(item) if matches!(item.vis, Visibility::Inherited) => Some(&item.ident),
            _ => None,
        };
        let previous = self.owner;
        if self.owner == 0
            && let Some(candidate) = candidate
        {
            for attr in item_attrs(item) {
                if matches!(attr.style, syn::AttrStyle::Outer) {
                    self.attribute_owners
                        .insert(attr.span().byte_range().start, previous);
                }
            }
            self.owner = self.file.owners.len();
            self.file.owners.push(Owner {
                candidate: Some(name(candidate)),
                ..Owner::default()
            });
        }
        self.active_item(item);
        if self.owner != previous {
            for attr in item_attrs(item) {
                self.attribute_owners
                    .remove(&attr.span().byte_range().start);
            }
        }
        self.owner = previous;
    }

    /// Records each external module that a known-false item declares,
    /// including declarations in nested inline modules and body-local
    /// items, as an inactive build route.
    fn inactive_item(&mut self, item: &Item) {
        if !self.macro_names.is_empty() {
            return self.disabled_input(|declared| declared.visit_item(item));
        }
        let item = match item {
            Item::Mod(item) => item,
            item => {
                for nested in nested_items(item) {
                    self.inactive_item(nested);
                }
                return;
            }
        };
        let path = match Attributes::read(&item.attrs).and_then(Attributes::module_path) {
            Ok(path) => path,
            // An attribute error leaves the module target unknown.
            Err(err) => return self.error(err.span(), err.to_string()),
        };
        let part = modules::Part {
            name: name(&item.ident),
            path,
        };
        let identity = self.module_identity(&item.ident);
        match &item.content {
            None => {
                let declaration = self.declaration(item, part, &identity, false, false);
                self.file.modules.push(declaration);
            }
            Some((_, items)) => {
                self.inline.push((part, identity));
                for item in items {
                    self.inactive_item(item);
                }
                self.inline.pop();
            }
        }
    }

    /// A known-false part of a macro's input is a possible declaration of
    /// each name it holds, since the expansion decides which attributes the
    /// part keeps: its constants, statics and imports, and each rule-named
    /// word of its macros and unparsed syntax, which an item-position macro
    /// can declare. The scan reports an error for each module declaration
    /// or rule sink that `walk` records in `Declared`.
    fn disabled_input(&mut self, walk: impl FnOnce(&mut Declared)) {
        let Some(origin) = self.macro_names.last().cloned() else {
            return;
        };
        let mut declared = Declared::default();
        walk(&mut declared);
        for ident in &declared.names {
            self.quoted(ident);
        }
        for tokens in &declared.streams {
            self.opaque_at(tokens.span(), &origin, tokens, OpaqueSource::Syntax);
            let mut words = BTreeSet::new();
            collect_words(tokens, &mut words);
            words.retain(|word| rule_name(word));
            if !words.is_empty() {
                self.push_quoted(tokens.span(), |block| {
                    Some(Event::Opaque {
                        name: origin.clone(),
                        words: words.clone(),
                        constants: BTreeSet::new(),
                        sink: false,
                        module: false,
                        item: true,
                        block,
                        wide: false,
                        definition: false,
                    })
                });
            }
        }
        for span in declared.modules {
            self.error(
                span,
                format!("opaque {origin} can hide a module declaration"),
            );
        }
        for span in declared.sinks {
            self.error(span, format!("opaque {origin} can hide a rule sink"));
        }
    }

    fn active_item(&mut self, item: &Item) {
        let enclosing = self.conditional_item;
        self.conditional_item |= conditional(item_attrs(item));
        if let Item::Verbatim(tokens) = item {
            if self.verbatim_active(tokens) {
                // The scan reads no import it cannot parse, so such an
                // import fails the scan.
                if verbatim_use(tokens) {
                    self.error(item.span(), "unsupported use form");
                }
                self.opaque(item.span(), "unparsed item", tokens);
            }
        } else {
            visit::visit_item(self, item);
        }
        self.conditional_item = enclosing;
    }

    fn constant(
        &mut self,
        ident: &Ident,
        expr: &Expr,
        ty: &syn::Type,
        local: bool,
        conditional: bool,
    ) {
        // The macro decides what its input expands to, so a header there
        // counts as a possible declaration of the constant.
        if !self.macro_names.is_empty() {
            return self.quoted(ident);
        }
        if self.macro_defines(ident) {
            return self.possible("macro definition", ident);
        }
        let value = literal(expr);
        let string_type = matches!(ty, syn::Type::Reference(ty) if matches!(&*ty.elem, syn::Type::Path(path) if path.path.is_ident("str")));
        self.push(
            ident.span(),
            Event::Const {
                name: name(ident),
                value,
                local,
                string_type,
                conditional,
            },
        );
    }
}

impl<'ast> Visit<'ast> for Index {
    fn visit_file(&mut self, file: &'ast syn::File) {
        self.test_gated = Attributes::test_only(&file.attrs);
        self.conditional_item = conditional(&file.attrs);
        for attr in &file.attrs {
            self.visit_attribute(attr);
        }
        for item in &file.items {
            self.visit_owned_item(item);
        }
    }

    fn visit_item(&mut self, item: &'ast Item) {
        if self.active(item_attrs(item)) {
            self.active_item(item);
        } else {
            self.inactive_item(item);
        }
    }

    fn visit_expr(&mut self, expr: &'ast Expr) {
        if self.active(expr_attrs(expr)) {
            self.mark_place(expr);
            if let Expr::Verbatim(tokens) = expr {
                if self.verbatim_active(tokens) {
                    self.opaque(expr.span(), "unparsed expression", tokens);
                }
            } else {
                visit::visit_expr(self, expr);
            }
        } else {
            self.disabled_input(|declared| declared.visit_expr(expr));
        }
    }

    fn visit_item_mod(&mut self, item: &'ast syn::ItemMod) {
        let path = match Attributes::read(&item.attrs).and_then(Attributes::module_path) {
            Ok(path) => path,
            Err(err) => return self.error(err.span(), err.to_string()),
        };
        for attr in &item.attrs {
            self.visit_attribute(attr);
        }
        // The macro's expansion decides which modules its input declares.
        if let Some(origin) = self.macro_names.last() {
            // A macro expansion can emit an external `mod` outside its
            // enclosing inline module in the macro input.
            if path.is_some() || item.content.is_none() && self.macro_inline != self.inline_name() {
                self.error(
                    item.ident.span(),
                    format!("opaque {origin} can hide a module declaration"),
                );
            }
            if item.content.is_none() {
                let label = format!("{}{}/", self.inline_name(), name(&item.ident));
                self.file.possible_modules.insert(label);
                return;
            }
        }
        let part = modules::Part {
            name: name(&item.ident),
            path,
        };
        let identity = self.module_identity(&item.ident);
        if self.macro_names.is_empty() {
            let declaration =
                self.declaration(item, part.clone(), &identity, item.content.is_some(), true);
            // A macro of an enclosing block can expand to constants of an
            // out-of-line module the block declares.
            if item.content.is_none() && self.macro_defined.iter().any(|names| !names.is_empty()) {
                self.file.guarded.push(declaration.label.clone());
            }
            self.file.modules.push(declaration);
        }
        if let Some((_, items)) = &item.content {
            self.inline.push((part, identity));
            let enclosing_block = self.block.take();
            let enclosing_impl = self.impl_owner.take();
            let scopes = std::mem::take(&mut self.scopes);
            let trait_impl = std::mem::replace(&mut self.is_trait_impl, false);
            let test_gated = self.test_gated;
            self.test_gated |= Attributes::test_only(&item.attrs);
            for item in items {
                self.visit_owned_item(item);
            }
            self.test_gated = test_gated;
            self.is_trait_impl = trait_impl;
            self.scopes = scopes;
            self.block = enclosing_block;
            self.impl_owner = enclosing_impl;
            self.inline.pop();
        }
    }

    fn visit_impl_item(&mut self, node: &'ast syn::ImplItem) {
        use syn::ImplItem;
        if self.active(attrs!(node, ImplItem, Const, Fn, Type, Macro)) {
            visit::visit_impl_item(self, node);
        } else {
            self.disabled_input(|declared| declared.visit_impl_item(node));
        }
    }

    fn visit_trait_item(&mut self, node: &'ast syn::TraitItem) {
        use syn::TraitItem;
        if self.active(attrs!(node, TraitItem, Const, Fn, Type, Macro)) {
            visit::visit_trait_item(self, node);
        } else {
            self.disabled_input(|declared| declared.visit_trait_item(node));
        }
    }

    fn visit_foreign_item(&mut self, node: &'ast syn::ForeignItem) {
        use syn::ForeignItem;
        if self.active(attrs!(node, ForeignItem, Fn, Static, Type, Macro)) {
            visit::visit_foreign_item(self, node);
        } else {
            self.disabled_input(|declared| declared.visit_foreign_item(node));
        }
    }

    fn visit_item_fn(&mut self, item: &'ast syn::ItemFn) {
        for attr in &item.attrs {
            self.visit_attribute(attr);
        }
        self.function(
            &item.attrs,
            &item.sig,
            &item.block,
            self.is_trait_impl || !matches!(item.vis, Visibility::Inherited),
            false,
        );
    }

    fn visit_impl_item_fn(&mut self, item: &'ast syn::ImplItemFn) {
        if self.active(&item.attrs) {
            for attr in &item.attrs {
                self.visit_attribute(attr);
            }
            self.function(
                &item.attrs,
                &item.sig,
                &item.block,
                self.is_trait_impl || !matches!(item.vis, Visibility::Inherited),
                true,
            );
        }
    }

    fn visit_fn_arg(&mut self, arg: &'ast FnArg) {
        let attrs = match arg {
            FnArg::Receiver(receiver) => &receiver.attrs,
            FnArg::Typed(typed) => &typed.attrs,
        };
        if self.active(attrs) {
            visit::visit_fn_arg(self, arg);
        } else {
            self.disabled_input(|declared| declared.visit_fn_arg(arg));
        }
    }

    fn visit_trait_item_fn(&mut self, item: &'ast syn::TraitItemFn) {
        if let Some(body) = &item.default {
            for attr in &item.attrs {
                self.visit_attribute(attr);
            }
            self.function(&item.attrs, &item.sig, body, true, false);
        } else {
            visit::visit_trait_item_fn(self, item);
        }
    }

    fn visit_item_impl(&mut self, item: &'ast syn::ItemImpl) {
        let previous_trait = std::mem::replace(&mut self.is_trait_impl, item.trait_.is_some());
        let conditional_impl = self.conditional_impl || conditional(&item.attrs);
        let previous_conditional = std::mem::replace(&mut self.conditional_impl, conditional_impl);
        let owner = inherent_owner(item).map(|owner| self.module_path(owner));
        let previous_owner = std::mem::replace(&mut self.impl_owner, owner);
        let previous = self.is_failure_impl;
        self.is_failure_impl = type_ends(&item.self_ty, "Failure");
        let violation = std::mem::replace(
            &mut self.is_violation_impl,
            type_ends(&item.self_ty, "Violation"),
        );
        visit::visit_item_impl(self, item);
        self.is_violation_impl = violation;
        self.is_failure_impl = previous;
        self.is_trait_impl = previous_trait;
        self.conditional_impl = previous_conditional;
        self.impl_owner = previous_owner;
    }

    /// A trait's `Self` is the trait's own, also inside a `Failure` impl.
    fn visit_item_trait(&mut self, item: &'ast syn::ItemTrait) {
        let previous = std::mem::replace(&mut self.is_trait_impl, true);
        let failure = std::mem::replace(&mut self.is_failure_impl, false);
        let violation = std::mem::replace(&mut self.is_violation_impl, false);
        visit::visit_item_trait(self, item);
        self.is_violation_impl = violation;
        self.is_failure_impl = failure;
        self.is_trait_impl = previous;
    }

    fn visit_item_static(&mut self, item: &'ast syn::ItemStatic) {
        if !self.macro_names.is_empty() {
            self.quoted(&item.ident);
        } else if self.scopes.is_empty() {
            self.unavailable(&item.ident);
        }
        visit::visit_item_static(self, item);
    }

    fn visit_item_foreign_mod(&mut self, item: &'ast syn::ItemForeignMod) {
        let quoted = !self.macro_names.is_empty();
        if quoted || self.scopes.is_empty() {
            for (ident, _) in self.foreign_statics(item) {
                if quoted {
                    self.quoted(&ident);
                } else {
                    self.unavailable(&ident);
                }
            }
        }
        visit::visit_item_foreign_mod(self, item);
    }

    fn visit_item_const(&mut self, item: &'ast syn::ItemConst) {
        self.constant(
            &item.ident,
            &item.expr,
            &item.ty,
            !self.scopes.is_empty(),
            self.conditional_item || conditional(&item.attrs),
        );
        visit::visit_item_const(self, item);
    }

    fn visit_impl_item_const(&mut self, item: &'ast syn::ImplItemConst) {
        if self.active(&item.attrs) {
            self.constant(
                &item.ident,
                &item.expr,
                &item.ty,
                true,
                conditional(&item.attrs),
            );
            visit::visit_impl_item_const(self, item);
        }
    }

    fn visit_item_type(&mut self, item: &'ast syn::ItemType) {
        self.type_alias(&item.ty);
        let mut ty = &*item.ty;
        while let syn::Type::Paren(syn::TypeParen { elem, .. })
        | syn::Type::Group(syn::TypeGroup { elem, .. }) = ty
        {
            ty = elem;
        }
        let source = match ty {
            syn::Type::Path(ty)
                if ty.qself.is_none()
                    && ty.path.segments.iter().all(|seg| seg.arguments.is_none()) =>
            {
                self.block_path(fact_path(&ty.path))
            }
            // A single empty source segment marks the alias target as opaque
            // to path resolution.
            _ => vec![String::new()],
        };
        self.path_import(item.ident.span(), name(&item.ident), source, true);
        visit::visit_item_type(self, item);
    }

    fn visit_impl_item_type(&mut self, item: &'ast syn::ImplItemType) {
        self.type_alias(&item.ty);
        visit::visit_impl_item_type(self, item);
    }

    fn visit_trait_item_type(&mut self, item: &'ast syn::TraitItemType) {
        if let Some((_, ty)) = &item.default {
            self.type_alias(ty);
        }
        visit::visit_trait_item_type(self, item);
    }

    fn visit_trait_item_const(&mut self, item: &'ast syn::TraitItemConst) {
        // The macro decides what its input expands to, so a trait constant
        // there counts as a possible declaration of the name.
        if !self.macro_names.is_empty() {
            self.quoted(&item.ident);
        }
        visit::visit_trait_item_const(self, item);
    }

    /// An inherent impl's item macro whose input parses as impl items
    /// writes associated functions of that impl's owner.
    fn visit_impl_item_macro(&mut self, item: &'ast syn::ImplItemMacro) {
        self.item_macro(&item.mac);
        for attr in &item.attrs {
            self.visit_attribute(attr);
        }
        let path = path_names(&item.mac.path).join("::");
        let path_name = path.clone();
        let members = (|input: syn::parse::ParseStream<'_>| {
            let mut members = Vec::new();
            while !input.is_empty() {
                match input.parse::<syn::ImplItem>()? {
                    syn::ImplItem::Verbatim(_) => return Err(input.error("opaque impl item")),
                    member => members.push(member),
                }
            }
            Ok(members)
        })
        .parse2(item.mac.tokens.clone());
        match members {
            Ok(members)
                if self.impl_owner.is_some()
                    && !item.mac.tokens.is_empty()
                    && self.macro_names.len() < 32
                    && path.rsplit("::").next() != Some("stringify") =>
            {
                if self.macro_names.is_empty() {
                    self.macro_block = self.block;
                    self.macro_owner = self.owner;
                    self.macro_inline = self.inline_name();
                }
                self.macro_names.push(path);
                // The macro can discard or rewrite the members it receives,
                // so the visitor reports each rule sink in those members as
                // a potential hidden sink.
                let mut declared = Declared::default();
                for member in &members {
                    declared.visit_impl_item(member);
                }
                for span in declared.sinks {
                    self.error(span, format!("opaque {path_name} can hide a rule sink"));
                }
                let (events, functions) = (self.file.found.len(), self.file.functions.len());
                for member in &members {
                    self.visit_impl_item(member);
                }
                self.macro_names.pop();
                self.uncalled(&item.mac, &path_name, events, functions);
            }
            _ => self.macro_tokens(&item.mac, !self.macro_names.is_empty(), None, false),
        }
    }

    fn visit_foreign_item_macro(&mut self, item: &'ast syn::ForeignItemMacro) {
        for attr in &item.attrs {
            self.visit_attribute(attr);
        }
        self.macro_tokens(&item.mac, true, None, false);
    }

    fn visit_trait_item_macro(&mut self, item: &'ast syn::TraitItemMacro) {
        self.item_macro(&item.mac);
        for attr in &item.attrs {
            self.visit_attribute(attr);
        }
        self.macro_tokens(&item.mac, !self.macro_names.is_empty(), None, false);
    }

    fn visit_item_use(&mut self, item: &'ast syn::ItemUse) {
        let quoted = !self.macro_names.is_empty();
        if quoted || self.scopes.is_empty() {
            let mut renames = Vec::new();
            rule_renames(&item.tree, quoted, &mut renames);
            for ident in renames {
                if quoted {
                    self.quoted(ident);
                } else {
                    self.unavailable(ident);
                }
            }
        }
        let mut prefix = item
            .leading_colon
            .is_some()
            .then(String::new)
            .into_iter()
            .collect();
        let conditional = Attributes::read(&item.attrs).is_ok_and(|attrs| attrs.conditional);
        let saved = std::mem::replace(&mut self.conditional_import, conditional);
        self.import(&item.tree, &mut prefix);
        self.conditional_import = saved;
        visit::visit_item_use(self, item);
    }

    fn visit_expr_path(&mut self, expr: &'ast syn::ExprPath) {
        let parts = self.block_path(fact_path(&expr.path));
        self.projected_violation(&expr.path, expr.qself.as_ref());
        if self.failure_path(&expr.path, expr.qself.as_ref()) {
            self.error(expr.span(), "Failure::Violation not called");
        }
        // A history read names a catalog constant only through a bare name
        // that no enclosing block binds.
        if !self.history_ending
            && expr.path.leading_colon.is_none()
            && let [word] = parts.as_slice()
            && self.lookup(word).is_none()
        {
            self.push(expr.span(), Event::HistoryName(word.clone()));
        }
        let binding = match parts.as_slice() {
            [single] => self.lookup(single).cloned(),
            _ => None,
        };
        // A value use through a name that a block import, a block macro or
        // a nearer block glob can rebind also stands for the module's
        // helper of the name.
        let rebound = match (&binding, parts.as_slice()) {
            (Some(Binding::Undetermined(Some(_), Hiding::Import | Hiding::MacroInput)), _) => true,
            (Some(Binding::Callable(..)), [single]) => self.glob_over_binding(single),
            _ => false,
        };
        if let Some(Binding::Undetermined(_, Hiding::ConditionalItem)) = &binding {
            self.error(
                expr.span(),
                format!("{} may name {}", parts[0], Hiding::ConditionalItem),
            );
        }
        let local = match (parts.as_slice(), &binding) {
            (_, Some(Binding::Undetermined(_, Hiding::ConditionalItem))) => None,
            ([_], None | Some(Binding::Undetermined(None, _))) => Some(None),
            ([_], Some(Binding::Callable(id, _) | Binding::Undetermined(Some(id), _))) => {
                Some(Some(*id))
            }
            ([_], Some(Binding::Rule(..))) => None,
            _ => Some(None),
        };
        if rebound {
            self.push(expr.span(), Event::Reference(parts.clone(), None, None));
        }
        let module = self.rebound_path(&expr.path).then_some(Hiding::Rebound);
        if let Some(local) = local {
            self.push(expr.span(), Event::Reference(parts, local, module));
        }
        visit::visit_expr_path(self, expr);
    }

    fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
        for attr in &call.attrs {
            self.visit_attribute(attr);
        }
        let saved = self.history_ending;
        let args = self.active_args(&call.args);
        if let Expr::Path(callee) = peel(&call.func) {
            self.projected_violation(&callee.path, callee.qself.as_ref());
            if self.failure_path(&callee.path, callee.qself.as_ref()) {
                if !args.contains_arity(2) {
                    self.error(callee.span(), "a violation without two arguments");
                } else if !args.stable(1) {
                    self.error(callee.span(), "conditional rule argument slot");
                } else {
                    let value = self.value(args.values[1], &[]);
                    self.push(callee.span(), Event::Sink(value));
                }
            } else if ends(&callee.path, "Expect", "Violation") {
                self.history_ending = true;
            } else {
                let path = self.block_path(fact_path(&callee.path));
                let binding = if path.len() == 1 {
                    self.lookup(&path[0])
                } else {
                    None
                };
                let (local, undetermined) = match binding {
                    // A nearer block glob can bind the name in place of an
                    // enclosing block's callable.
                    Some(Binding::Callable(id, _)) if self.glob_over_binding(&path[0]) => {
                        (Some(*id), Some(Hiding::Import))
                    }
                    Some(Binding::Callable(id, _)) => (Some(*id), None),
                    Some(Binding::Undetermined(id, hiding)) => (*id, Some(*hiding)),
                    _ if self.rebound_path(&callee.path) => (None, Some(Hiding::Rebound)),
                    _ => (None, None),
                };
                let generic = callee.qself.is_some()
                    || callee
                        .path
                        .segments
                        .iter()
                        .any(|seg| !seg.arguments.is_empty());
                let conditional = matches!(
                    binding,
                    Some(Binding::Undetermined(_, Hiding::ConditionalItem))
                );
                let shadowed = conditional || matches!(binding, Some(Binding::Rule(..)));
                if conditional {
                    self.error(
                        callee.span(),
                        format!("{} may name {}", path[0], Hiding::ConditionalItem),
                    );
                }
                let undetermined = undetermined.filter(|_| !conditional);
                let min_arity = args.min_arity;
                let args = self.call_values(&args);
                self.push(
                    callee.span(),
                    Event::Call(Call {
                        path,
                        args,
                        min_arity,
                        generic,
                        method: false,
                        local,
                        shadowed,
                        undetermined,
                        receiver: None,
                    }),
                );
            }
            visit::visit_expr_path(self, callee);
        } else {
            self.visit_expr(&call.func);
        }
        for arg in &call.args {
            self.visit_expr(arg);
        }
        self.history_ending = saved;
    }

    fn visit_expr_method_call(&mut self, call: &'ast syn::ExprMethodCall) {
        let method = name(&call.method);
        let args = self.active_args(&call.args);
        let min_arity = args.min_arity;
        let args = self.call_values(&args);
        self.push(
            call.method.span(),
            Event::Call(Call {
                path: vec![method],
                args,
                min_arity,
                generic: call.turbofish.is_some(),
                method: true,
                local: None,
                shadowed: false,
                undetermined: None,
                receiver: self.receiver_type(&call.receiver),
            }),
        );
        visit::visit_expr_method_call(self, call);
    }

    fn visit_expr_struct(&mut self, expr: &'ast syn::ExprStruct) {
        if self.failure_path(&expr.path, expr.qself.as_ref()) {
            self.error(expr.path.span(), "Failure::Violation not called");
        }
        self.projected_violation(&expr.path, expr.qself.as_ref());
        if self.is_violation_impl && expr.qself.is_none() && expr.path.is_ident("Self") {
            self.error(
                expr.path.span(),
                "unsupported Self constructor in a Violation impl",
            );
        }
        let violation = expr
            .path
            .segments
            .last()
            .is_some_and(|seg| seg.ident.unraw() == "Violation");
        self.visit_path(&expr.path);
        for attr in &expr.attrs {
            self.visit_attribute(attr);
        }
        for field in &expr.fields {
            if self.active(&field.attrs) {
                if violation
                    && matches!(&field.member, Member::Named(member) if member.unraw() == "rule")
                {
                    let value = self.value(&field.expr, &[]);
                    self.push(field.span(), Event::Sink(value));
                }
                self.visit_field_value(field);
            } else {
                self.disabled_input(|declared| {
                    declared.visit_field_value(field);
                    if violation {
                        declared.sinks.push(field.span());
                    }
                });
            }
        }
        if let Some(rest) = &expr.rest {
            self.visit_expr(rest);
        }
    }

    fn visit_block(&mut self, block: &'ast Block) {
        self.walk_block(block, false);
    }

    fn visit_expr_return(&mut self, expr: &'ast syn::ExprReturn) {
        if self.observing_return {
            for attr in &expr.attrs {
                self.visit_attribute(attr);
            }
            if let Some(value) = &expr.expr {
                self.return_expr(value);
            } else {
                self.record_return(expr.span(), Value::Unknown("unsupported forwarded return"));
            }
        } else {
            visit::visit_expr_return(self, expr);
        }
    }

    fn visit_local(&mut self, local: &'ast syn::Local) {
        let Some(attrs) = self.checked_attrs(&local.attrs) else {
            return self.disabled_input(|declared| declared.visit_local(local));
        };
        let typed = match &local.pat {
            Pat::Type(pat) if !attrs.conditional => type_name(&pat.ty),
            _ => None,
        };
        let mut names = Vec::new();
        pat_names(&local.pat, &mut names);
        for attr in &local.attrs {
            self.visit_attribute(attr);
        }
        self.visit_pat(&local.pat);
        let words = local
            .init
            .as_ref()
            .filter(|_| !attrs.conditional)
            .zip(single_name(&local.pat).filter(|pat| pat.mutability.is_none()))
            .map(|(init, pat)| (name(&pat.ident), expr_words(&init.expr)));
        if let Some(init) = &local.init {
            if !attrs.conditional
                && let Expr::Closure(closure) = peel(&init.expr)
                && let Some(pat) = single_name(&local.pat)
                && self.active(&closure.attrs)
            {
                let id = self.named_closure(&pat.ident, closure);
                self.retype(&names, typed);
                let mutable = pat.mutability.is_some();
                self.bind(
                    &pat.ident,
                    Binding::Callable(id, Callee::Closure { mutable }),
                );
                self.reword(words);
                return;
            }
            self.visit_expr(&init.expr);
            if let Some((_, diverge)) = &init.diverge {
                self.visit_expr(diverge);
            }
            if borrows_mut(&local.pat) {
                self.mark_place_written(&init.expr);
            }
            self.retype(&names, typed);
            let refutable = init.diverge.is_some();
            self.bind_expr(&local.pat, &init.expr, attrs.conditional, refutable);
            self.reword(words);
            return;
        }
        self.retype(&names, typed);
        if attrs.conditional {
            self.bind_conditional(&local.pat);
        } else {
            self.mask(&local.pat);
        }
    }

    fn visit_arm(&mut self, arm: &'ast syn::Arm) {
        self.walk_arm(arm, false);
    }

    fn visit_expr_if(&mut self, node: &'ast syn::ExprIf) {
        self.walk_if(node, false);
    }

    fn visit_expr_while(&mut self, node: &'ast syn::ExprWhile) {
        for attr in &node.attrs {
            self.visit_attribute(attr);
        }
        self.scopes.push(Scope::default());
        self.condition(&node.cond);
        self.visit_block(&node.body);
        self.scopes.pop();
    }

    fn visit_expr_for_loop(&mut self, node: &'ast syn::ExprForLoop) {
        for attr in &node.attrs {
            self.visit_attribute(attr);
        }
        self.visit_expr(&node.expr);
        self.scopes.push(Scope::default());
        self.mask(&node.pat);
        self.visit_pat(&node.pat);
        self.visit_block(&node.body);
        self.scopes.pop();
    }

    fn visit_expr_async(&mut self, node: &'ast syn::ExprAsync) {
        let saved = std::mem::replace(&mut self.observing_return, false);
        visit::visit_expr_async(self, node);
        self.observing_return = saved;
    }

    fn visit_expr_closure(&mut self, closure: &'ast syn::ExprClosure) {
        self.closure(closure, None);
    }

    /// A statement macro can expand to an item of its block, so its words
    /// are possible declarations there.
    fn visit_stmt_macro(&mut self, node: &'ast syn::StmtMacro) {
        if self.active(&node.attrs) {
            // The expansion can assign or rebind each local the input names.
            self.mark_named(&node.mac.tokens);
            for attr in &node.attrs {
                self.visit_attribute(attr);
            }
            if let Some(last) = node.mac.path.segments.last() {
                let name = name(&last.ident);
                self.push_quoted(node.mac.path.span(), |block| {
                    block.map(|block| Event::Invocation {
                        name: name.clone(),
                        block,
                    })
                });
            }
            self.macro_return(&node.mac);
            self.macro_tokens(&node.mac, true, None, false);
            // A `let` of the input can rebind each local the input names
            // from this statement on.
            let mut words = BTreeSet::new();
            collect_words(&node.mac.tokens, &mut words);
            if words.contains("let") {
                for word in words {
                    if matches!(self.lookup(&word), Some(Binding::Rule(..))) {
                        // A macro-generated `let` can shadow a rule while
                        // its name remains a possible module qualifier.
                        let module = self.rebound(&word);
                        self.bind(
                            &Ident::new(&word, node.mac.path.span()),
                            Binding::rule(
                                Value::Unknown("a block macro can rebind the rule"),
                                false,
                            ),
                        );
                        if module && let Some(scope) = self.scopes.last_mut() {
                            scope.qualifiers.insert(word);
                        }
                    }
                }
            }
        } else {
            self.disabled_input(|declared| declared.visit_stmt_macro(node));
        }
    }

    fn visit_ident(&mut self, ident: &'ast Ident) {
        self.word(name(ident));
    }

    fn visit_generic_param(&mut self, param: &'ast syn::GenericParam) {
        let attrs = match param {
            syn::GenericParam::Lifetime(param) => &param.attrs,
            syn::GenericParam::Type(param) => &param.attrs,
            syn::GenericParam::Const(param) => &param.attrs,
        };
        if !disabled(attrs) {
            visit::visit_generic_param(self, param);
        }
    }

    fn visit_bare_fn_arg(&mut self, arg: &'ast syn::BareFnArg) {
        if !disabled(&arg.attrs) {
            visit::visit_bare_fn_arg(self, arg);
        }
    }

    fn visit_lit(&mut self, lit: &'ast Lit) {
        self.literal_words(lit);
        if let Lit::Str(lit) = lit
            && !lit.token().to_string().starts_with('r')
        {
            self.push(lit.span(), Event::Text(lit.value()));
        }
    }

    fn visit_attribute(&mut self, attr: &'ast Attribute) {
        let saved = self.owner;
        if let Some(owner) = self
            .attribute_owners
            .remove(&attr.span().byte_range().start)
        {
            self.owner = owner;
        }
        self.inspect_meta(&attr.meta, attr.span());
        self.owner = saved;
    }

    fn visit_pat(&mut self, pat: &'ast Pat) {
        if self.active(pat_attrs(pat)) {
            // An unparsed pattern can introduce a binding such as `box mut name`.
            if let Pat::Verbatim(tokens) = pat {
                self.error(pat.span(), "unparsed pattern can bind a rule name");
                self.mark_named(tokens);
            }
            visit::visit_pat(self, pat);
        } else {
            self.disabled_input(|declared| declared.visit_pat(pat));
        }
    }

    fn visit_field_pat(&mut self, field: &'ast syn::FieldPat) {
        if self.active(&field.attrs) {
            visit::visit_field_pat(self, field);
        } else {
            self.disabled_input(|declared| declared.visit_field_pat(field));
        }
    }

    fn visit_token_stream(&mut self, tokens: &'ast TokenStream) {
        if !self.verbatim_active(tokens) {
            return;
        }
        let description = self.macro_names.last().map_or_else(
            || "unparsed syntax".to_owned(),
            |name| format!("{name} (unparsed syntax)"),
        );
        self.opaque(tokens.span(), &description, tokens);
    }

    fn visit_item_macro(&mut self, item: &'ast syn::ItemMacro) {
        self.mark_named(&item.mac.tokens);
        if self.scopes.is_empty() {
            self.item_macro(&item.mac);
        }
        for attr in &item.attrs {
            self.visit_attribute(attr);
        }
        if let Some(ident) = &item.ident {
            self.visit_ident(ident);
        }
        let mut included = false;
        if self.macro_names.is_empty()
            && self.scopes.is_empty()
            && let Some(path) = included_path(&item.mac, &self.shadowed)
        {
            let base = std::path::Path::new(&self.file.path)
                .parent()
                .unwrap_or_else(|| std::path::Path::new(""));
            // The path takes the form of the module map's file keys.
            if let Some(path) = modules::joined(base, &path)
                && let Some(path) = path.to_str()
            {
                self.file.includes.push(path.to_owned());
                let inline = self.inline_name();
                self.file.include_modules.push((path.to_owned(), inline));
                if conditional(&item.attrs) {
                    self.file.conditional_includes.insert(path.to_owned());
                }
                included = true;
                if let Some(ident) = item.mac.path.get_ident() {
                    self.push(
                        item.mac.path.span(),
                        Event::Library {
                            name: name(ident),
                            method: false,
                        },
                    );
                }
            }
        }
        if self.scopes.is_empty() && item.ident.is_none() && !included {
            let path = path_names(&item.mac.path).join("::");
            self.file
                .item_macros
                .entry(self.inline_name())
                .or_insert(path);
        }
        self.macro_tokens(
            &item.mac,
            item.ident.is_none(),
            item.ident.as_ref(),
            included,
        );
    }

    /// In the crate root, an `extern crate` item that renames a crate to
    /// `core` or `std` rebinds the first segment of a rooted library path.
    fn visit_item_extern_crate(&mut self, item: &'ast syn::ItemExternCrate) {
        if let Some((_, alias)) = &item.rename
            && (alias.unraw() == "core" || alias.unraw() == "std")
        {
            self.error(
                alias.span(),
                format!("extern crate renames a crate to {}", alias.unraw()),
            );
        }
        visit::visit_item_extern_crate(self, item);
    }

    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        self.macro_tokens(mac, false, None, false);
    }

    fn visit_expr_macro(&mut self, node: &'ast syn::ExprMacro) {
        self.macro_return(&node.mac);
        let trait_items = std::mem::replace(&mut self.is_trait_impl, false);
        visit::visit_expr_macro(self, node);
        self.is_trait_impl = trait_items;
    }

    fn visit_type_macro(&mut self, node: &'ast syn::TypeMacro) {
        let trait_items = std::mem::replace(&mut self.is_trait_impl, false);
        visit::visit_type_macro(self, node);
        self.is_trait_impl = trait_items;
    }
}

impl Index {
    /// While tracking function returns, the scan treats a macro that can
    /// return as a possible source of a forwarded rule.
    fn macro_return(&mut self, mac: &syn::Macro) {
        if self.observing_return && !self.diverges(mac) {
            self.record_return(
                mac.path.span(),
                Value::Unknown("a macro can return a forwarded rule"),
            );
        }
    }

    fn macro_tokens(
        &mut self,
        mac: &syn::Macro,
        item: bool,
        definition: Option<&Ident>,
        included: bool,
    ) {
        let path = definition.map_or_else(|| path_names(&mac.path).join("::"), name);
        // A known-false `mod` can cause the scan to skip a file that an
        // unresolved `include!` would read.
        let include = mac
            .path
            .segments
            .last()
            .is_some_and(|last| last.ident.unraw() == "include");
        if definition.is_none() && !included && include {
            self.error(mac.path.span(), "unsupported include");
        }
        // A qualified or locally defined `stringify` can name a macro other
        // than the library's.
        if definition.is_none()
            && path.rsplit("::").next() == Some("stringify")
            && (self.shadowed.contains("stringify")
                || !library_macro(mac, "stringify", &self.shadowed))
        {
            self.error(mac.path.span(), "a stringify path the scan cannot place");
        }
        if mac.tokens.is_empty() {
            return;
        }
        if self.macro_names.len() < 32
            && path.rsplit("::").next() != Some("stringify")
            && let Ok(items) = (|input: syn::parse::ParseStream<'_>| {
                let mut items = Vec::new();
                while !input.is_empty() {
                    let item = input.parse::<Item>()?;
                    if matches!(item, Item::Verbatim(_)) {
                        return Err(input.error("opaque item in macro payload"));
                    }
                    items.push(item);
                }
                Ok(items)
            })
            .parse2(mac.tokens.clone())
        {
            if self.macro_names.is_empty() {
                self.macro_block = self.block;
                self.macro_owner = self.owner;
                self.macro_inline = self.inline_name();
            }
            // The macro can expand a name of its parsed input into a macro
            // invocation.
            let mut names = BTreeSet::new();
            collect_words(&mac.tokens, &mut names);
            if names.contains("include") {
                self.error(
                    mac.path.span(),
                    format!("opaque {path} can hide an include"),
                );
            }
            // An item-position macro can expand its input's names into items
            // of another kind, as a foreign static or a constant of a parsed
            // `struct NAME;`, so its words stand as possible items.
            let mut words = BTreeSet::new();
            if item {
                collect_words(&mac.tokens, &mut words);
                let mut declared = Declared::default();
                for item in &items {
                    declared.visit_item(item);
                }
                for ident in &declared.names {
                    words.remove(&name(ident));
                }
                words.retain(|word| rule_name(word));
            }
            if !words.is_empty() {
                let origin = path.clone();
                self.push_quoted(mac.path.span(), |block| {
                    Some(Event::Opaque {
                        name: origin.clone(),
                        words: words.clone(),
                        constants: BTreeSet::new(),
                        sink: false,
                        module: false,
                        item: true,
                        block,
                        wide: false,
                        definition: false,
                    })
                });
            }
            let (events, functions) = (self.file.found.len(), self.file.functions.len());
            self.macro_names.push(path);
            for item in &items {
                self.visit_item(item);
            }
            let origin = self.macro_names.pop().unwrap_or_default();
            self.uncalled(mac, &origin, events, functions);
        } else {
            self.opaque_at(
                mac.path.span(),
                &path,
                &mac.tokens,
                OpaqueSource::Macro {
                    item,
                    definition: definition.is_some(),
                },
            );
        }
    }

    fn uncalled(&mut self, mac: &syn::Macro, origin: &str, events: usize, functions: usize) {
        let mut uses = BTreeMap::<String, usize>::new();
        for word in token_names(&mac.tokens) {
            let count = uses.entry(word).or_default();
            *count = count.saturating_add(1);
        }
        let (owner, inline, nested) = (self.owner, self.inline_name(), !self.scopes.is_empty());
        let here = |site: &Site| site.owner == owner && site.inline == inline;
        for (site, event) in &self.file.found[events..] {
            let read = match event {
                Event::Call(call) if here(site) && call.path.len() == 1 && !call.method => {
                    call.path.last()
                }
                Event::Reference(path, ..) if here(site) && path.len() == 1 => path.last(),
                Event::Opaque {
                    words, constants, ..
                } => {
                    for word in words.iter().chain(constants) {
                        uses.remove(word);
                    }
                    None
                }
                _ => None,
            };
            if let Some(count) = read.and_then(|name| uses.get_mut(name)) {
                *count = count.saturating_sub(1);
            }
        }
        for function in &self.file.functions[functions..] {
            let free = !function.associated && !function.method && function.local == nested;
            if free
                && here(&function.site)
                && let Some(count) = uses.get_mut(&function.name)
            {
                *count = count.saturating_sub(1);
            }
        }
        uses.retain(|_, count| *count > 0);
        if uses.is_empty() {
            return;
        }
        let words: BTreeSet<String> = uses.into_keys().collect();
        self.push_quoted(mac.path.span(), |block| {
            Some(Event::Opaque {
                name: origin.to_owned(),
                words: words.clone(),
                constants: BTreeSet::new(),
                sink: false,
                module: false,
                item: false,
                block,
                wide: false,
                definition: false,
            })
        });
    }

    fn failure_path(&self, path: &syn::Path, qself: Option<&syn::QSelf>) -> bool {
        let owner = |ty: &syn::Type| {
            type_ends(ty, "Failure") || self.is_failure_impl && type_ends(ty, "Self")
        };
        ends(path, "Failure", "Violation")
            || self.is_failure_impl && ends(path, "Self", "Violation")
            || path.segments.len() == 1
                && path.segments[0].ident.unraw() == "Violation"
                && qself.is_some_and(|q| q.position == 0 && owner(&q.ty))
    }

    fn type_alias(&mut self, ty: &syn::Type) {
        if type_ends(ty, "Failure")
            || type_ends(ty, "Violation")
            || self.is_failure_impl && type_ends(ty, "Self")
        {
            self.error(ty.span(), "renames Failure or imports its variants");
        }
    }

    /// A projection such as `<<Self as T>::Error>` can name `Failure`
    /// through an associated type, so a `Violation` path through one fails
    /// the scan.
    fn projected_violation(&mut self, path: &syn::Path, qself: Option<&syn::QSelf>) {
        fn projection(ty: &syn::Type) -> bool {
            match ty {
                syn::Type::Paren(ty) => projection(&ty.elem),
                syn::Type::Group(ty) => projection(&ty.elem),
                syn::Type::Path(ty) => ty.qself.is_some(),
                _ => false,
            }
        }
        if path
            .segments
            .last()
            .is_some_and(|seg| seg.ident.unraw() == "Violation")
            && qself.is_some_and(|qself| qself.position == 0 && projection(&qself.ty))
        {
            self.error(path.span(), "unsupported Violation path");
        }
    }

    fn inspect_meta(&mut self, meta: &syn::Meta, span: Span) {
        use syn::Meta;
        let wrapped = config::key(meta.path(), "cfg_attr");
        let mut metas = Vec::new();
        applied(meta, &mut |meta| metas.push(meta.clone()));
        for meta in metas {
            let span = if wrapped { meta.span() } else { span };
            match &meta {
                Meta::List(list) => {
                    self.mark_named(&list.tokens);
                    self.opaque_at(
                        span,
                        &format!("attribute {}", path_names(&list.path).join("::")),
                        &list.tokens,
                        OpaqueSource::Attribute,
                    );
                }
                Meta::NameValue(value) if let Expr::Macro(expr) = &value.value => self.opaque_at(
                    expr.span(),
                    &path_names(&expr.mac.path).join("::"),
                    &expr.mac.tokens,
                    OpaqueSource::Attribute,
                ),
                _ => {}
            }
        }
    }

    fn slots<'a, T>(&mut self, entries: impl Iterator<Item = (T, &'a [Attribute])>) -> Slots<T> {
        let mut slots = Slots {
            values: Vec::new(),
            first_conditional: None,
            min_arity: 0,
        };
        for (value, attrs) in entries {
            if let Some(attrs) = self.checked_attrs(attrs) {
                if attrs.conditional {
                    slots.first_conditional.get_or_insert(slots.values.len());
                } else {
                    slots.min_arity = slots.min_arity.saturating_add(1);
                }
                slots.values.push(value);
            }
        }
        slots
    }

    fn active_params<'a>(&mut self, sig: &'a Signature) -> Slots<&'a Pat> {
        self.slots(sig.inputs.iter().filter_map(|input| match input {
            FnArg::Typed(input) => Some((input.pat.as_ref(), input.attrs.as_slice())),
            FnArg::Receiver(_) => None,
        }))
    }

    /// An unparsed member's leading `cfg` decides whether its tokens are
    /// evidence. Inside a macro's parsed input the tokens stay evidence,
    /// since the macro decides what the attribute means and can emit the
    /// member without it.
    fn verbatim_active(&mut self, tokens: &TokenStream) -> bool {
        if !self.macro_names.is_empty() {
            return true;
        }
        let attrs = (|input: syn::parse::ParseStream<'_>| {
            let attrs = input.call(Attribute::parse_outer)?;
            input.parse::<TokenStream>()?;
            Ok(attrs)
        })
        .parse2(tokens.clone());
        attrs.map_or(true, |attrs| self.active(&attrs))
    }

    fn active_args<'a>(
        &mut self,
        args: &'a syn::punctuated::Punctuated<Expr, syn::Token![,]>,
    ) -> Slots<&'a Expr> {
        self.slots(args.iter().map(|expr| (expr, expr_attrs(expr))))
    }

    fn call_values(&mut self, args: &Slots<&Expr>) -> Vec<Value> {
        args.values
            .iter()
            .enumerate()
            .map(|(index, arg)| {
                if args.stable(index) {
                    self.value(arg, &[])
                } else {
                    Value::Unknown("conditional rule argument slot")
                }
            })
            .collect()
    }

    fn unavailable(&mut self, ident: &Ident) {
        if self.scopes.is_empty() {
            self.push(
                ident.span(),
                Event::Const {
                    name: name(ident),
                    value: None,
                    local: false,
                    string_type: false,
                    conditional: false,
                },
            );
        } else {
            self.bind(
                ident,
                Binding::item(Value::Unknown("unsupported named rule source")),
            );
        }
    }

    /// A name that a macro's parsed input declares is a possible declaration:
    /// the expansion determines whether it emits that declaration.
    fn quoted(&mut self, ident: &Ident) {
        let Some(origin) = self.macro_names.last() else {
            return;
        };
        let origin = origin.clone();
        self.push_quoted(ident.span(), |block| {
            Some(Event::Opaque {
                name: origin.clone(),
                words: BTreeSet::new(),
                constants: BTreeSet::from([name(ident)]),
                sink: false,
                module: false,
                item: false,
                block,
                wide: false,
                definition: false,
            })
        });
    }

    /// The index treats `ident` as a constant that a macro expansion in an
    /// enclosing block may declare.
    fn possible(&mut self, origin: &str, ident: &Ident) {
        let event = Event::Opaque {
            name: origin.to_owned(),
            words: BTreeSet::new(),
            constants: BTreeSet::from([name(ident)]),
            sink: false,
            module: false,
            item: false,
            block: None,
            wide: false,
            definition: false,
        };
        self.push(ident.span(), event);
    }

    /// `foreign_statics` pairs each active extern static's identifier with
    /// `true` if its attributes hold an undecided `cfg`. It includes the
    /// `safe static` and `unsafe static` items that the parser keeps as
    /// verbatim tokens.
    fn foreign_statics(&mut self, item: &syn::ItemForeignMod) -> Vec<(Ident, bool)> {
        let mut statics = Vec::new();
        for foreign in &item.items {
            let (attrs, ident) = match foreign {
                syn::ForeignItem::Static(foreign) => (foreign.attrs.clone(), foreign.ident.clone()),
                syn::ForeignItem::Verbatim(tokens) => match verbatim_static(tokens) {
                    Some(found) => found,
                    None => continue,
                },
                _ => continue,
            };
            if self.active(&attrs) {
                statics.push((ident, conditional(&attrs)));
            }
        }
        statics
    }

    /// `gated_binding` returns the binding of a block constant or static
    /// under an undecided `cfg`. When `cfg` excludes the item, the name can
    /// resolve to another block item or an enclosing binding, or remain
    /// unbound.
    fn gated_binding(&self, key: &str) -> Binding {
        let fallback = match self.lookup(key) {
            Some(&Binding::Callable(id, _)) => Some(Some(id)),
            Some(&Binding::Undetermined(id, _)) => Some(id),
            Some(Binding::Rule(..)) => None,
            None => Some(None),
        };
        fallback.map_or(Binding::item(Value::Unknown(CONDITIONAL)), |id| {
            Binding::Undetermined(id, Hiding::Gated)
        })
    }

    fn block_static(&mut self, ident: &Ident, undecided: bool, gated: &mut BTreeSet<String>) {
        if undecided {
            let binding = self.gated_binding(&name(ident));
            gated.insert(name(ident));
            self.bind(ident, binding);
        } else {
            self.unavailable(ident);
        }
    }

    /// Masks each name a block import brings in over the binding in scope
    /// that holds it. A value item in the import's own block retains its
    /// value binding.
    fn block_imports(&mut self, tree: &syn::UseTree, block_values: &BTreeSet<String>) {
        use syn::UseTree;
        match tree {
            UseTree::Path(path) => self.block_imports(&path.tree, block_values),
            UseTree::Group(group) => {
                for tree in &group.items {
                    self.block_imports(tree, block_values);
                }
            }
            UseTree::Rename(alias) if !module_keyword(&alias.ident) && alias.rename != "_" => {
                let renamed = name(&alias.ident) != name(&alias.rename);
                self.mask_import(&alias.rename, renamed, block_values);
            }
            UseTree::Name(leaf) if !module_keyword(&leaf.ident) => {
                self.mask_import(&leaf.ident, false, block_values);
            }
            _ => {}
        }
    }

    /// A block function or a value item of the import's own block keeps its
    /// name beside an import of that name, since a value import there fails
    /// to compile (E0255). Over a binding of an enclosing scope the import's
    /// namespace decides which of the two a use names, so the name becomes
    /// undetermined and keeps the outer callable's index where one is bound.
    fn mask_import(&mut self, ident: &Ident, renamed: bool, block_values: &BTreeSet<String>) {
        let bound = name(ident);
        if block_values.contains(&bound) {
            return;
        }
        let outer = match self.lookup(&bound) {
            Some(Binding::Callable(id, _)) => Some(*id),
            Some(Binding::Undetermined(id, _)) => *id,
            Some(Binding::Rule(..)) => None,
            None => {
                // A renamed import can bind its alias in the type namespace
                // alone, where a call of the name reaches the module's
                // helper, so an alias of any spelling stays undetermined.
                // With no outer binding, a plain import masks only rule names.
                if !renamed && !rule_name(&bound) {
                    return;
                }
                None
            }
        };
        self.bind(ident, Binding::Undetermined(outer, Hiding::Import));
    }

    fn path_import(&mut self, span: Span, name: String, source: Vec<String>, type_only: bool) {
        // The macro controls expansion, so the resolver skips imports at the
        // invocation level. In nested blocks of the macro input, the scan
        // records the import as conditional.
        let quoted = !self.macro_names.is_empty();
        if quoted && self.block == self.macro_block {
            return;
        }
        let source = self.module_path(source);
        self.push(
            span,
            Event::PathImport {
                name,
                source,
                block: self.block,
                type_only,
                conditional: quoted || self.conditional_import,
            },
        );
    }

    /// An item macro of an inline module, an `impl` or a trait can declare each constant that
    /// a macro of an enclosing block names.
    fn item_macro(&mut self, mac: &syn::Macro) {
        let constants: BTreeSet<String> = self.macro_defined.iter().flatten().cloned().collect();
        if !constants.is_empty() {
            let event = Event::Opaque {
                name: path_names(&mac.path).join("::"),
                words: BTreeSet::new(),
                constants,
                sink: false,
                module: false,
                item: false,
                block: None,
                wide: false,
                definition: false,
            };
            self.push(mac.path.span(), event);
        }
    }

    /// Whether a binding can change the module that a path's first segment
    /// names: a binding of the segment in an enclosing scope that can stand
    /// for a module, or a scope that holds the segment in
    /// `Scope::qualifiers`. A value local or a parameter binds the value
    /// namespace alone, so the search continues past it to outer scopes.
    fn rebound(&self, segment: &str) -> bool {
        self.scopes.iter().rev().any(|scope| {
            scope.qualifiers.contains(segment)
                || [scope.locals.get(segment), scope.items.get(segment)]
                    .into_iter()
                    .flatten()
                    .any(Binding::rebinds_module)
        })
    }

    fn rebound_path(&self, path: &syn::Path) -> bool {
        path.leading_colon.is_none()
            && path.segments.len() > 1
            && self.rebound(&name(&path.segments[0].ident))
    }

    fn rebound_source(&self, path: &[String]) -> Option<Hiding> {
        (path.len() > 1 && self.rebound(&path[0])).then_some(Hiding::Rebound)
    }

    fn import(&mut self, tree: &syn::UseTree, prefix: &mut Vec<String>) {
        use syn::UseTree;
        let rename = match tree {
            UseTree::Path(path) => {
                prefix.push(name(&path.ident));
                self.import(&path.tree, prefix);
                prefix.pop();
                return;
            }
            UseTree::Group(group) => {
                for tree in &group.items {
                    self.import(tree, prefix);
                }
                return;
            }
            UseTree::Rename(alias) => {
                let original = name(&alias.ident);
                // A renamed `include` reads a file through a macro name
                // that the scan reads as opaque.
                if original == "include" && name(&alias.rename) != "include" {
                    self.error(alias.span(), "unsupported include");
                }
                // An unqualified import source names an item, never a
                // local binding.
                let item = self
                    .scopes
                    .iter()
                    .rev()
                    .find_map(|scope| scope.items.get(&original));
                let same = original == name(&alias.rename);
                let local = match item {
                    Some(Binding::Callable(id, Callee::Item)) if prefix.is_empty() => Some(*id),
                    Some(Binding::Undetermined(Some(id), _)) if prefix.is_empty() && !same => {
                        Some(*id)
                    }
                    _ => None,
                };
                let mut path = prefix.clone();
                if original != "self" {
                    path.push(original.clone());
                }
                // An alias of its own spelling in a block records its uses
                // where no binding holds the name, and names the block's
                // own callable itself where that block declares one.
                let own = local.is_some()
                    && matches!(
                        self.scopes.last().and_then(|scope| scope.items.get(&original)),
                        Some(Binding::Callable(id, Callee::Item)) if Some(*id) == local
                    );
                let uses_recorded =
                    same && !self.scopes.is_empty() && (own || self.lookup(&original).is_none());
                if !path.is_empty() {
                    self.path_import(
                        alias.rename.span(),
                        name(&alias.rename),
                        path.clone(),
                        module_keyword(&alias.ident),
                    );
                }
                if !path.is_empty() && !uses_recorded {
                    let module = self.rebound_source(&path);
                    self.push(alias.span(), Event::Reference(path, local, module));
                }
                matches!(original.as_str(), "Failure" | "Violation")
            }
            UseTree::Name(leaf) => {
                if leaf.ident == "self" {
                    if let Some(name) = prefix.last() {
                        self.path_import(leaf.span(), name.clone(), prefix.clone(), true);
                    }
                    return;
                }
                let name = name(&leaf.ident);
                // A value import can select a module-level callable where an enclosing scope
                // binds the leaf's name.
                if !self.scopes.is_empty() && self.lookup(&name).is_some() {
                    let mut path = prefix.clone();
                    path.push(name.clone());
                    let module = self.rebound_source(&path);
                    self.push(leaf.span(), Event::Reference(path, None, module));
                }
                let mut source = prefix.clone();
                source.push(name.clone());
                self.path_import(leaf.span(), name, source, false);
                false
            }
            UseTree::Glob(glob) => {
                self.path_import(glob.span(), "*".into(), prefix.clone(), false);
                false
            }
        };
        if rename || prefix.iter().any(|segment| segment == "Failure") {
            self.error(tree.span(), "renames Failure or imports its variants");
        }
    }

    /// The names of the active value items a block declares.
    fn block_values(&mut self, block: &Block) -> BTreeSet<String> {
        let mut values = BTreeSet::new();
        for stmt in &block.stmts {
            let (attrs, ident) = match stmt {
                Stmt::Item(Item::Fn(item)) => (&item.attrs, &item.sig.ident),
                Stmt::Item(Item::Const(item)) => (&item.attrs, &item.ident),
                Stmt::Item(Item::Static(item)) => (&item.attrs, &item.ident),
                _ => continue,
            };
            if !disabled(attrs) {
                values.insert(name(ident));
            }
        }
        values
    }

    fn walk_block(&mut self, block: &Block, returns: bool) {
        let enclosing_block = self.block.replace((
            block.brace_token.span.open().into(),
            block.brace_token.span.close().into(),
        ));
        self.scopes.push(Scope::default());
        let block_values = self.block_values(block);
        // A block's inline modules and types are private to the block, so
        // a path through one names the block's own item. A block import
        // binds its names nearer than an outer block's, under their own
        // spelling, and a glob can bind any name. The scan treats the
        // module identity of a declaration or import under an undecided
        // `cfg` as undetermined.
        for stmt in &block.stmts {
            let (ident, attrs) = match stmt {
                Stmt::Item(Item::Mod(item)) if item.content.is_some() => (&item.ident, &item.attrs),
                Stmt::Item(Item::Struct(item)) => (&item.ident, &item.attrs),
                Stmt::Item(Item::Enum(item)) => (&item.ident, &item.attrs),
                Stmt::Item(Item::Union(item)) => (&item.ident, &item.attrs),
                Stmt::Item(Item::Trait(item)) => (&item.ident, &item.attrs),
                Stmt::Item(Item::Type(item)) => (&item.ident, &item.attrs),
                Stmt::Item(Item::Use(item)) => {
                    if !disabled(&item.attrs) {
                        let mut names = Vec::new();
                        bound_names(&item.tree, None, &mut names);
                        let undecided = conditional(&item.attrs);
                        if let Some(scope) = self.scopes.last_mut() {
                            for bound in names {
                                let identity = if undecided || bound == "*" {
                                    undetermined_module(&bound)
                                } else {
                                    bound.clone()
                                };
                                scope.modules.insert(bound, identity);
                            }
                        }
                    }
                    continue;
                }
                _ => continue,
            };
            if !disabled(attrs) {
                // A block type alias can name any type, a helper's impl
                // owner among them, so a path through it stays
                // undetermined.
                let alias = matches!(stmt, Stmt::Item(Item::Type(_)));
                let identity = if alias || conditional(attrs) {
                    undetermined_module(&name(ident))
                } else {
                    self.module_identity(ident)
                };
                if let Some(scope) = self.scopes.last_mut() {
                    scope.modules.insert(name(ident), identity);
                }
            }
        }
        let mut gated = BTreeSet::new();
        // Items bind before macros are read, since a block's items are in scope for the whole block.
        for stmt in &block.stmts {
            match stmt {
                Stmt::Item(Item::Const(item)) => {
                    if let Some(attrs) = self.checked_attrs(&item.attrs) {
                        let key = name(&item.ident);
                        let binding = if !self.macro_names.is_empty() {
                            Binding::item(Value::Unknown(MACRO_CONSTANT))
                        } else if attrs.conditional {
                            gated.insert(key.clone());
                            self.gated_binding(&key)
                        } else if self.macro_defines(&item.ident) {
                            Binding::item(macro_constant(&key))
                        } else {
                            Binding::item(literal(&item.expr).map_or(
                                Value::Unknown("unsupported local constant initializer"),
                                Value::Text,
                            ))
                        };
                        self.bind(&item.ident, binding);
                    }
                }
                Stmt::Item(Item::Static(item)) => {
                    if let Some(attrs) = self.checked_attrs(&item.attrs) {
                        self.block_static(&item.ident, attrs.conditional, &mut gated);
                    }
                }
                Stmt::Item(Item::Struct(item)) if !matches!(item.fields, syn::Fields::Named(_)) => {
                    if let Some(attrs) = self.checked_attrs(&item.attrs) {
                        self.block_static(&item.ident, attrs.conditional, &mut gated);
                    }
                }
                Stmt::Item(Item::ForeignMod(item)) if self.active(&item.attrs) => {
                    let undecided = conditional(&item.attrs);
                    for (ident, member) in self.foreign_statics(item) {
                        self.block_static(&ident, undecided || member, &mut gated);
                    }
                    for foreign in &item.items {
                        if let syn::ForeignItem::Fn(function) = foreign
                            && self.active(&function.attrs)
                        {
                            let member = conditional(&function.attrs);
                            let ident = &function.sig.ident;
                            self.block_static(ident, undecided || member, &mut gated);
                        }
                    }
                    // A member macro can expand to a static of each
                    // rule-named word of its input.
                    for foreign in &item.items {
                        if let syn::ForeignItem::Macro(member) = foreign
                            && self.active(&member.attrs)
                        {
                            let mut words = BTreeSet::new();
                            collect_words(&member.mac.tokens, &mut words);
                            for word in words.into_iter().filter(|word| rule_name(word)) {
                                self.unavailable(&Ident::new(&word, member.mac.path.span()));
                            }
                        }
                    }
                }
                Stmt::Macro(node) if self.active(&node.attrs) => {
                    // The expansion can declare or import a function of each
                    // name the input writes after `fn` or inside a `use`.
                    let callables = macro_callables(&node.mac.tokens);
                    for word in &callables {
                        if block_values.contains(word) || rule_name(word) {
                            continue;
                        }
                        let outer = self.outer_callable(word);
                        let ident = Ident::new(word, node.mac.path.span());
                        self.bind(&ident, Binding::Undetermined(outer, Hiding::MacroInput));
                    }
                    // A macro expansion can use any rule-named identifier in
                    // its input as a constant name of the block, and any name
                    // its input writes after `mod`, after a type keyword or
                    // inside a `use` as a module or type name of the block.
                    let mut words = BTreeSet::new();
                    candidate_words(&node.mac.tokens, &mut words);
                    for word in &words {
                        if rule_name(word)
                            && !block_values.contains(word)
                            && self.lookup(word).is_some()
                        {
                            self.unavailable(&Ident::new(word, node.mac.path.span()));
                        }
                    }
                    let mut modules = callables;
                    macro_modules(&node.mac.tokens, &mut modules);
                    if let Some(scope) = self.scopes.last_mut() {
                        scope.handed.extend(words);
                        for module in modules {
                            let identity = undetermined_module(&module);
                            scope.modules.entry(module).or_insert(identity);
                        }
                    }
                    // The scan treats a possible glob import in the macro
                    // expansion as a potential source for any name in the
                    // block.
                    if macro_glob(&node.mac.tokens) {
                        self.path_import(
                            node.mac.path.span(),
                            "*".to_owned(),
                            vec![String::new()],
                            false,
                        );
                        if let Some(scope) = self.scopes.last_mut() {
                            scope
                                .modules
                                .insert("*".to_owned(), undetermined_module("*"));
                        }
                    }
                }
                Stmt::Item(Item::Use(item)) if self.active(&item.attrs) => {
                    self.block_imports(&item.tree, &block_values)
                }
                Stmt::Item(Item::Fn(item)) => {
                    let Some(attrs) = self.checked_attrs(&item.attrs) else {
                        continue;
                    };
                    let id = self.register(
                        &item.attrs,
                        &item.sig,
                        !matches!(item.vis, Visibility::Inherited),
                        false,
                    );
                    self.block_functions
                        .insert(std::ptr::from_ref(&item.sig), id);
                    if attrs.conditional {
                        // The name holds this function in some builds and
                        // the outer binding in the rest.
                        let key = name(&item.sig.ident);
                        let outer = self.outer_callable(&key);
                        if let Some(scope) = self.scopes.last_mut() {
                            scope
                                .items
                                .insert(key, Binding::Undetermined(outer, Hiding::ConditionalItem));
                        }
                    } else {
                        self.bind(&item.sig.ident, Binding::Callable(id, Callee::Item));
                    }
                }
                _ => {}
            }
        }
        let mut declared = BTreeSet::new();
        let mut defined = BTreeSet::new();
        let mut words = BTreeSet::new();
        let mut invokes = false;
        for stmt in &block.stmts {
            let Stmt::Item(item) = stmt else { continue };
            if disabled(item_attrs(item)) {
                continue;
            }
            let mut payloads = Vec::new();
            for attr in item_attrs(item) {
                applied(&attr.meta, &mut |meta| {
                    if let syn::Meta::List(list) = meta {
                        payloads.push(list.tokens.clone());
                    }
                });
            }
            for tokens in payloads {
                declared.extend(self.macro_constants(&tokens));
                if let Some(scope) = self.scopes.last_mut() {
                    candidate_words(&tokens, &mut scope.handed);
                }
            }
        }
        for stmt in &block.stmts {
            match stmt {
                Stmt::Item(Item::Macro(node)) if self.active(&node.attrs) => {
                    defined.extend(self.macro_constants(&node.mac.tokens));
                    words.extend(token_names(&node.mac.tokens));
                }
                Stmt::Macro(node) if self.active(&node.attrs) => {
                    invokes = true;
                    let constants = self.macro_constants(&node.mac.tokens);
                    let names = token_names(&node.mac.tokens);
                    if names.iter().any(|name| name == "macro_rules") {
                        defined.extend(constants);
                        words.extend(names);
                    } else {
                        declared.extend(constants);
                    }
                    if let Some(last) = node.mac.path.segments.last() {
                        let invoked = name(&last.ident);
                        let handed = self.scopes.iter().map(|scope| &scope.handed);
                        let bodies = handed
                            .filter(|words| words.contains(&invoked))
                            .chain(self.definitions.get(&invoked));
                        // A raw spelling is an identifier, and parsing each
                        // other word as `Ident` excludes keywords.
                        let items =
                            bodies
                                .flatten()
                                .filter_map(|word| match word.strip_prefix("r#") {
                                    Some(raw) => Some(raw.to_owned()),
                                    None => {
                                        syn::parse_str::<Ident>(word).is_ok().then(|| word.clone())
                                    }
                                });
                        declared.extend(items);
                    }
                }
                _ => {}
            }
        }
        // A statement macro can introduce item names from a macro defined in the same block or an
        // enclosing scope.
        if invokes {
            declared.extend(self.macro_defined.iter().flatten().cloned());
            declared.extend(words.iter().cloned());
        }
        let mut hidden = Vec::new();
        let mut unbound = BTreeSet::new();
        for name in declared.iter().chain(&defined) {
            match self.lookup(name) {
                Some(&Binding::Callable(id, _) | &Binding::Undetermined(Some(id), _)) => {
                    hidden.push(id)
                }
                Some(Binding::Rule(..)) => {}
                Some(Binding::Undetermined(None, _)) | None => {
                    unbound.insert(name.clone());
                }
            }
        }
        for id in hidden {
            self.mark_reassigned(id);
        }
        if !unbound.is_empty() {
            let event = Event::Opaque {
                name: "block macro".to_owned(),
                words: unbound,
                constants: BTreeSet::new(),
                sink: false,
                module: false,
                item: false,
                block: None,
                wide: false,
                definition: false,
            };
            self.push(block.brace_token.span.open(), event);
        }
        if let Some(scope) = self.scopes.last_mut() {
            // Redeclaring an unconditional constant produces E0428. A `cfg` can remove a gated
            // constant, so the expansion may supply the binding instead.
            for constant in &declared {
                let unknown = Binding::item(macro_constant(constant));
                if gated.contains(constant) {
                    scope.items.insert(constant.clone(), unknown);
                } else if scope.items.contains_key(constant) {
                    // The block's earlier binding keeps the name, and the
                    // expansion can still declare a module of that name.
                    scope.qualifiers.insert(constant.clone());
                } else {
                    scope.items.insert(constant.clone(), unknown);
                }
            }
            for constant in &defined {
                let unknown = Binding::item(macro_constant(constant));
                scope.items.insert(constant.clone(), unknown);
            }
        }
        defined.extend(declared);
        // A macro invocation in a nested scope can declare a constant whose name comes from the
        // tokens of a macro definition of this block.
        defined.extend(words);
        self.macro_defined.push(defined);
        if let Some((last, preceding)) = block.stmts.split_last() {
            for stmt in preceding {
                self.visit_stmt(stmt);
            }
            let gated = Attributes::read(stmt_attrs(last))
                .is_ok_and(|attrs| !attrs.active || attrs.conditional);
            if returns && gated {
                self.record_return(
                    last.span(),
                    Value::Unknown("a cfg can remove a forwarded tail"),
                );
                self.visit_stmt(last);
            } else if returns && let Stmt::Expr(expr, None) = last {
                self.return_expr(expr);
            } else if returns
                && let Stmt::Macro(node) = last
                && node.semi_token.is_none()
            {
                self.return_expr(&Expr::Macro(syn::ExprMacro {
                    attrs: node.attrs.clone(),
                    mac: node.mac.clone(),
                }));
            } else {
                self.visit_stmt(last);
            }
        }
        self.macro_defined.pop();
        self.scopes.pop();
        self.block = enclosing_block;
    }

    fn walk_arm(&mut self, arm: &syn::Arm, returns: bool) {
        if self.active(&arm.attrs) {
            self.scopes.push(Scope::default());
            for attr in &arm.attrs {
                self.visit_attribute(attr);
            }
            self.visit_pat(&arm.pat);
            self.mask_refutable(&arm.pat);
            if let Some((_, guard)) = &arm.guard {
                self.condition(guard);
            }
            if returns {
                self.return_expr(&arm.body);
            } else {
                self.visit_expr(&arm.body);
            }
            self.scopes.pop();
        } else {
            self.disabled_input(|declared| declared.visit_arm(arm));
        }
    }

    fn walk_if(&mut self, node: &syn::ExprIf, returns: bool) {
        for attr in &node.attrs {
            self.visit_attribute(attr);
        }
        self.scopes.push(Scope::default());
        self.condition(&node.cond);
        self.walk_block(&node.then_branch, returns);
        self.scopes.pop();
        if let Some((_, other)) = &node.else_branch {
            if returns {
                self.return_expr(other);
            } else {
                self.visit_expr(other);
            }
        }
    }

    fn return_expr(&mut self, expr: &Expr) {
        if !self.active(expr_attrs(expr)) {
            return self.disabled_input(|declared| declared.visit_expr(expr));
        }
        match expr {
            Expr::Paren(node) => {
                for attr in &node.attrs {
                    self.visit_attribute(attr);
                }
                return self.return_expr(&node.expr);
            }
            Expr::Group(node) => {
                for attr in &node.attrs {
                    self.visit_attribute(attr);
                }
                return self.return_expr(&node.expr);
            }
            _ => {}
        }
        let args = match peel(expr) {
            Expr::Block(node) if node.label.is_none() => {
                for attr in &node.attrs {
                    self.visit_attribute(attr);
                }
                return self.walk_block(&node.block, true);
            }
            Expr::If(node) => return self.walk_if(node, true),
            Expr::Match(node) => {
                for attr in &node.attrs {
                    self.visit_attribute(attr);
                }
                self.visit_expr(&node.expr);
                for arm in &node.arms {
                    self.walk_arm(arm, true);
                }
                return;
            }
            Expr::Call(call) if matches!(peel(&call.func), Expr::Path(path) if self.option_variant(path, "Some")) => {
                self.active_args(&call.args)
            }
            Expr::MethodCall(call)
                if call.method.unraw() == "then_some" && boolean(&call.receiver) =>
            {
                self.push(
                    call.method.span(),
                    Event::Library {
                        name: "then_some".to_owned(),
                        method: true,
                    },
                );
                self.active_args(&call.args)
            }
            Expr::Path(path) if self.option_variant(path, "None") => {
                return self.visit_expr(expr);
            }
            Expr::Return(_) | Expr::Continue(_) | Expr::Break(_) => return self.visit_expr(expr),
            Expr::Macro(node) if self.diverges(&node.mac) => {
                return self.visit_unobserved(expr);
            }
            _ => Slots {
                values: Vec::new(),
                first_conditional: None,
                min_arity: 0,
            },
        };
        let value = if !args.contains_arity(1) {
            Value::Unknown("unsupported forwarded return")
        } else if !args.stable(0) {
            Value::Unknown("conditional returned rule operand")
        } else {
            self.value(args.values[0], &[])
        };
        self.record_return(expr.span(), value);
        if matches!(expr, Expr::Macro(_)) {
            self.visit_unobserved(expr);
        } else {
            self.visit_expr(expr);
        }
    }

    /// Visits a tail macro whose possible return the caller has read.
    fn visit_unobserved(&mut self, expr: &Expr) {
        let observing = std::mem::replace(&mut self.observing_return, false);
        self.visit_expr(expr);
        self.observing_return = observing;
    }

    /// Whether a macro diverges as the library's `panic!` or `unreachable!`.
    /// `diverges` records an `Event::Library` for a one-segment path, since
    /// a macro of that name in another scanned file can shadow it.
    pub(super) fn diverges(&mut self, mac: &syn::Macro) -> bool {
        let diverges = diverging_macro(mac, &self.shadowed);
        if diverges && let Some(ident) = mac.path.get_ident() {
            self.push(
                mac.path.span(),
                Event::Library {
                    name: name(ident),
                    method: false,
                },
            );
        }
        diverges
    }

    /// `option_variant` treats the prelude as the one candidate of a
    /// one-segment variant name; a binding, item or import of the name, or
    /// any glob import, can bind it in the prelude's place. It treats
    /// `Option::NAME` as a library variant when `shadowed` lacks `Option`
    /// and the file has no glob imports, and a longer path only when it
    /// starts at `::std` or `::core`, since a relative `std`, `core` or
    /// `option` can name a module of the file.
    fn option_variant(&self, path: &syn::ExprPath, variant: &str) -> bool {
        if path.qself.is_some() {
            return false;
        }
        let parts = path_names(&path.path);
        let Some((last, prefix)) = parts.split_last() else {
            return false;
        };
        let glob = self.values.contains("*");
        last == variant
            && match prefix
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>()
                .as_slice()
            {
                [] => {
                    path.path.leading_colon.is_none()
                        && self.lookup(variant).is_none()
                        && !self.values.contains(variant)
                        && !glob
                }
                // A file's own `Option` can hold an associated `None`.
                ["Option"] => {
                    path.path.leading_colon.is_none() && !self.shadowed.contains("Option") && !glob
                }
                ["std" | "core", "option", "Option"] => path.path.leading_colon.is_some(),
                _ => false,
            }
    }

    fn record_return(&mut self, span: Span, value: Value) {
        if let Some(id) = self.function {
            let site = self.site(span);
            self.file.functions[id].returns.push((site, value));
        }
    }

    /// `&mut` borrows, `&raw mut` pointer expressions, `ref mut` bindings, and
    /// compound assignments count as possible writes to the place they name: a
    /// path, or a dereference, field, or index of a place.
    fn mark_place_written(&mut self, expr: &Expr) {
        match peel(expr) {
            place @ Expr::Path(_) => self.mark_written(place),
            Expr::Unary(node) if matches!(node.op, syn::UnOp::Deref(_)) => {
                self.mark_place_written(&node.expr)
            }
            Expr::Field(node) => self.mark_place_written(&node.base),
            Expr::Index(node) => self.mark_place_written(&node.expr),
            _ => {}
        }
    }

    fn mark_written(&mut self, expr: &Expr) {
        match peel(expr) {
            Expr::Path(path) => {
                if let Some(ident) = path.path.get_ident() {
                    self.mark_name(&name(ident));
                }
            }
            Expr::Tuple(tuple) => {
                for part in &tuple.elems {
                    if !disabled(expr_attrs(part)) {
                        self.mark_written(part);
                    }
                }
            }
            Expr::Array(array) => {
                for part in &array.elems {
                    if !disabled(expr_attrs(part)) {
                        self.mark_written(part);
                    }
                }
            }
            Expr::Call(call) => {
                for part in &call.args {
                    self.mark_written(part);
                }
            }
            Expr::Struct(node) => {
                for field in &node.fields {
                    if !disabled(&field.attrs) && !disabled(expr_attrs(&field.expr)) {
                        self.mark_written(&field.expr);
                    }
                }
            }
            Expr::Unary(node) if matches!(node.op, syn::UnOp::Deref(_)) => {
                self.mark_written(&node.expr)
            }
            _ => {}
        }
    }

    fn mark_name(&mut self, name: &str) {
        if let Some(Binding::Rule(bound, _)) = self.lookup(name) {
            bound.changed.store(true, Relaxed);
        } else if let Some((id, _)) = self.bound_closure(name) {
            self.mark_reassigned(id);
        }
    }

    fn bound_closure(&self, name: &str) -> Option<(usize, bool)> {
        let id = match *self.lookup(name)? {
            Binding::Callable(id, Callee::Closure { mutable }) => return Some((id, mutable)),
            Binding::Undetermined(Some(id), _) => id,
            _ => return None,
        };
        self.scopes
            .iter()
            .flat_map(|scope| scope.locals.values().chain(scope.items.values()))
            .find_map(|binding| match binding {
                &Binding::Callable(found, Callee::Closure { mutable }) if found == id => {
                    Some((id, mutable))
                }
                _ => None,
            })
    }

    fn mark_reassigned(&mut self, id: usize) {
        self.file.functions[id].changed = true;
    }

    fn macro_defines(&self, ident: &Ident) -> bool {
        let name = name(ident);
        self.macro_defined.iter().any(|names| names.contains(&name))
    }

    fn macro_constants(&self, tokens: &TokenStream) -> Vec<String> {
        let mut names: Vec<String> = token_names(tokens)
            .into_iter()
            .filter(|name| {
                rule_name(name)
                    || matches!(
                        self.lookup(name),
                        Some(
                            Binding::Rule(_, true)
                                | Binding::Undetermined(None, Hiding::Import | Hiding::Gated)
                        )
                    )
            })
            .collect();
        names.extend(header_names(tokens));
        names
    }

    fn mark_place(&mut self, expr: &Expr) {
        match expr {
            Expr::Assign(node) => self.mark_written(&node.left),
            Expr::Binary(node) if compound_write(&node.op) => self.mark_place_written(&node.left),
            Expr::Reference(node) if node.mutability.is_some() => {
                self.mark_place_written(&node.expr)
            }
            Expr::RawAddr(node) if matches!(node.mutability, syn::PointerMutability::Mut(_)) => {
                self.mark_place_written(&node.expr)
            }
            Expr::Let(node) if borrows_mut(&node.pat) => self.mark_place_written(&node.expr),
            Expr::Match(node) if node.arms.iter().any(|arm| borrows_mut(&arm.pat)) => {
                self.mark_place_written(&node.expr)
            }
            Expr::MethodCall(node) => self.mark_receiver(&node.receiver),
            Expr::Macro(node) => self.mark_closures(&node.mac.tokens),
            _ => {}
        }
    }

    fn mark_receiver(&mut self, receiver: &Expr) {
        match peel(receiver) {
            Expr::Path(path) => {
                if let Some(ident) = path.path.get_ident() {
                    self.mark_closure(&name(ident));
                }
            }
            Expr::Unary(node) if matches!(node.op, syn::UnOp::Deref(_)) => {
                self.mark_receiver(&node.expr)
            }
            _ => {}
        }
    }

    /// A method call or an expression macro can replace a closure that a `let mut` binds.
    fn mark_closure(&mut self, name: &str) {
        if let Some((id, true)) = self.bound_closure(name) {
            self.mark_reassigned(id);
        }
    }

    fn mark_closures(&mut self, stream: &TokenStream) {
        for name in token_names(stream) {
            self.mark_closure(&name);
        }
    }

    /// A macro's expansion can assign or rebind each local name its tokens hold.
    fn mark_named(&mut self, stream: &TokenStream) {
        for name in token_names(stream) {
            match self.lookup(&name) {
                Some(Binding::Rule(_, true) | Binding::Undetermined(None, _)) | None => {}
                Some(Binding::Rule(bound, false)) => bound.changed.store(true, Relaxed),
                Some(&Binding::Callable(id, _) | &Binding::Undetermined(Some(id), _)) => {
                    self.mark_reassigned(id)
                }
            }
        }
    }

    fn word(&mut self, word: String) {
        let count = self.file.owners[self.owner].words.entry(word).or_default();
        *count = count.saturating_add(1);
    }

    fn literal_words(&mut self, lit: &Lit) {
        let suffix = lit.suffix();
        if !suffix.is_empty() {
            self.word(suffix.to_owned());
        }
        let text = match lit {
            Lit::Str(text) => text.value(),
            Lit::ByteStr(text) => String::from_utf8_lossy(&text.value()).into_owned(),
            Lit::Char(text) => text.value().to_string(),
            Lit::CStr(text) => text.value().to_string_lossy().into_owned(),
            _ => return,
        };
        for word in text
            .split(|c| !unicode_ident::is_xid_continue(c))
            .filter(|word| !word.is_empty())
        {
            self.word(word.to_owned());
        }
    }

    fn opaque(&mut self, span: Span, origin: &str, stream: &TokenStream) {
        self.opaque_at(span, origin, stream, OpaqueSource::Syntax);
    }

    fn opaque_at(&mut self, span: Span, origin: &str, stream: &TokenStream, source: OpaqueSource) {
        let history = matches!(source, OpaqueSource::Macro { .. });
        let mut words = BTreeSet::new();
        let mut constants = BTreeSet::new();
        let quoting =
            origin.rsplit("::").next() == Some("stringify") && !self.shadowed.contains("stringify");
        let mut groups = vec![(
            stream.clone(),
            history && !self.history_ending && !quoting,
            false,
            false,
            quoting,
        )];
        let mut sink = false;
        let mut module = false;
        let mut forwarded = false;
        let definition = matches!(
            source,
            OpaqueSource::Macro {
                definition: true,
                ..
            }
        );
        while let Some((group, names, inherited_import, inherited_use, quoted)) = groups.pop() {
            let tokens: Vec<_> = group.into_iter().collect();
            sink |= separate_constructor_markers(&tokens);
            let imports = if names {
                let (imports, unsupported) = opaque_imports(&tokens);
                for span in unsupported {
                    self.error(span, "unsupported use form");
                }
                imports
            } else {
                BTreeSet::new()
            };
            let mut in_import = inherited_import;
            // The sink test treats each `use` token as a possible import
            // that runs to its `;`. In a possible import, `opaque_sink`
            // flags `Violation as` as a potential constructor rename.
            let mut after_use = inherited_use;
            for (index, token) in tokens.iter().enumerate() {
                match token {
                    TokenTree::Group(group) => {
                        forwarded |= forwarded_attribute(&tokens[..index], group);
                        let stringified = stringify_group(&tokens[..index]);
                        // A qualified or locally defined `stringify` can
                        // name a macro other than the library's.
                        if stringified
                            && (self.shadowed.contains("stringify")
                                || matches!(&tokens[..index], [.., TokenTree::Punct(first), TokenTree::Punct(second), _, _] if first.as_char() == ':' && second.as_char() == ':'))
                        {
                            self.error(group.span(), "a stringify path the scan cannot place");
                        }
                        groups.push((
                            group.stream(),
                            names
                                && !declared_ending_group(&tokens[..index], group.delimiter())
                                && !stringified,
                            in_import,
                            after_use,
                            quoted || stringified,
                        ));
                    }
                    TokenTree::Ident(ident) => {
                        let word = name(ident);
                        let tail = &tokens[index + 1..];
                        in_import |= imports.contains(&index);
                        after_use |= word == "use";
                        // The scan treats each `rule_name` match after
                        // `use` as a possible import binding.
                        if after_use && !quoted && word != "use" && rule_name(&word) {
                            constants.insert(word.clone());
                        }
                        let owner = self.is_failure_impl && word == "Self";
                        sink |= opaque_sink(
                            &word,
                            &tokens[..index],
                            tail,
                            self.is_failure_impl,
                            in_import || after_use,
                        ) || definition && word == "Self" && self_violation(tail);
                        if word == "include" {
                            self.error(
                                ident.span(),
                                format!("opaque {origin} can hide an include"),
                            );
                        }
                        // An `extern crate` alias named `std` or `core` can
                        // redirect a rooted library macro path.
                        if word == "extern"
                            && matches!(tail.first(), Some(TokenTree::Ident(krate)) if krate == "crate")
                            && let Some(alias) = extern_crate_alias(tail)
                        {
                            self.error(
                                ident.span(),
                                format!("opaque {origin} can rename a crate to {alias}"),
                            );
                        }
                        if owner {
                            words.insert("Failure".to_owned());
                        }
                        self.word(word.clone());
                        words.insert(word);
                    }
                    TokenTree::Literal(token) => {
                        if let Ok(lit) =
                            syn::parse2::<Lit>(TokenStream::from(TokenTree::Literal(token.clone())))
                        {
                            self.literal_words(&lit);
                            // `stringify!` writes a literal's quotation marks
                            // into its text, so its literals are no rule text.
                            if history
                                && !quoted
                                && let Lit::Str(text) = &lit
                                && !text.token().to_string().starts_with('r')
                            {
                                self.push(text.span(), Event::Text(text.value()));
                            }
                        }
                    }
                    TokenTree::Punct(punct) if punct.as_char() == ';' => {
                        in_import = inherited_import;
                        after_use = inherited_use;
                    }
                    TokenTree::Punct(_) => {}
                }
            }
            for (index, token) in tokens.iter().enumerate() {
                let TokenTree::Ident(keyword) = token else {
                    continue;
                };
                if index > 0
                    && matches!(&tokens[index - 1], TokenTree::Punct(tick) if tick.as_char() == '\'')
                {
                    continue;
                }
                sink |= keyword == "type" && violation_alias(&tokens[index + 1..]);
            }
            headers(&tokens, &mut constants);
        }
        // An attribute macro can emit a constant under a rule name in its
        // tokens.
        if matches!(source, OpaqueSource::Attribute) {
            constants.extend(words.iter().filter(|word| rule_name(word)).cloned());
        }
        // A forwarded attribute can carry a `path` to any `mod` the tokens
        // write.
        module |= (forwarded || words.contains("path")) && words.contains("mod");
        if words.contains("macro_rules") {
            self.file.macros.extend(words.iter().cloned());
        }
        if words.contains("mod") && !quoting {
            let inline = self.inline_name();
            // A macro expansion can emit a `mod` outside its enclosing
            // inline module in the macro input.
            if !self.macro_names.is_empty() && self.macro_inline != inline {
                self.error(
                    span,
                    format!("opaque {origin} can hide a module declaration"),
                );
            }
            self.file
                .possible_modules
                .extend(words.iter().map(|word| format!("{inline}{word}/")));
        }
        // The positional readers above name the marker's place. Beside them
        // the scan reads the marker's words: tokens that hold `Failure` with
        // `Violation` or with `type`, or `Violation` with `type`, can build
        // or rename a rule sink in a shape the readers do not model.
        sink |= words.contains("type") && words.contains("Violation")
            || words.contains("Failure") && (words.contains("Violation") || words.contains("type"));
        self.push_quoted(span, |block| {
            Some(Event::Opaque {
                name: origin.to_owned(),
                words: words.clone(),
                constants: constants.clone(),
                sink,
                module,
                item: matches!(source, OpaqueSource::Macro { item: true, .. }),
                block,
                wide: matches!(source, OpaqueSource::Attribute),
                definition,
            })
        });
    }
}

fn extern_crate_alias(tail: &[TokenTree]) -> Option<String> {
    let item: Vec<_> = tail
        .iter()
        .take_while(|token| !matches!(token, TokenTree::Punct(end) if end.as_char() == ';'))
        .collect();
    item.windows(2).find_map(|pair| match pair {
        [TokenTree::Ident(keyword), TokenTree::Ident(alias)] if keyword == "as" => {
            let alias = name(alias);
            matches!(alias.as_str(), "std" | "core").then_some(alias)
        }
        _ => None,
    })
}

/// The starts of the `use` items in opaque tokens, and the place of each
/// `use` item the parser keeps as verbatim tokens.
fn opaque_imports(tokens: &[TokenTree]) -> (BTreeSet<usize>, Vec<Span>) {
    let mut starts = BTreeSet::new();
    let mut unsupported = Vec::new();
    let mut candidate = None;
    for (index, token) in tokens.iter().enumerate() {
        match token {
            TokenTree::Ident(ident) if ident == "use" => candidate = Some(index),
            TokenTree::Punct(punct) if punct.as_char() == ';' => {
                if let Some(start) = candidate.take() {
                    let item: TokenStream = tokens[start..=index].iter().cloned().collect();
                    if syn::parse2::<syn::ItemUse>(item.clone()).is_ok() {
                        starts.insert(start);
                    } else if verbatim_use(&item) {
                        starts.insert(start);
                        unsupported.push(tokens[start].span());
                    }
                }
            }
            _ => {}
        }
    }
    (starts, unsupported)
}

fn path_sep(a: &proc_macro2::Punct, b: &proc_macro2::Punct) -> bool {
    a.as_char() == ':' && b.as_char() == ':' && a.spacing() == proc_macro2::Spacing::Joint
}

/// Whether a bracket group is an attribute a macro forwards, `#[$meta]`.
fn forwarded_attribute(prefix: &[TokenTree], group: &proc_macro2::Group) -> bool {
    group.delimiter() == proc_macro2::Delimiter::Bracket
        && matches!(prefix.last(), Some(TokenTree::Punct(hash)) if hash.as_char() == '#')
        && matches!(group.stream().into_iter().next(), Some(TokenTree::Punct(dollar)) if dollar.as_char() == '$')
}

/// `const NAME` counts as a header even in untyped syntax. For `static NAME` and
/// `static mut NAME`, colon spacing distinguishes the type annotation in `NAME: ::path`
/// from the path separator in `NAME::path`. A preceding apostrophe marks `static` as a
/// lifetime.
fn headers(tokens: &[TokenTree], names: &mut BTreeSet<String>) {
    for (index, token) in tokens.iter().enumerate() {
        let TokenTree::Ident(keyword) = token else {
            continue;
        };
        let header = match &tokens[index + 1..] {
            [TokenTree::Ident(ident), ..] if keyword == "const" => {
                names.insert(name(ident));
                continue;
            }
            _ if index > 0
                && matches!(&tokens[index - 1], TokenTree::Punct(tick) if tick.as_char() == '\'') =>
            {
                continue;
            }
            [TokenTree::Ident(word), rest @ ..] if keyword == "static" && word == "mut" => rest,
            rest if keyword == "static" => rest,
            _ => continue,
        };
        if let [TokenTree::Ident(ident), TokenTree::Punct(colon), rest @ ..] = header
            && colon.as_char() == ':'
            && !(colon.spacing() == Spacing::Joint
                && matches!(rest.first(), Some(TokenTree::Punct(next)) if next.as_char() == ':'))
        {
            names.insert(name(ident));
        }
    }
}

fn header_names(stream: &TokenStream) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for tokens in token_levels(stream) {
        headers(&tokens, &mut names);
    }
    names
}

fn token_names(stream: &TokenStream) -> Vec<String> {
    let mut names = Vec::new();
    for tokens in token_levels(stream) {
        for token in tokens {
            if let TokenTree::Ident(ident) = token {
                names.push(name(&ident));
            }
        }
    }
    names
}

fn token_levels(stream: &TokenStream) -> Vec<Vec<TokenTree>> {
    let mut levels = Vec::new();
    let mut groups = vec![stream.clone()];
    while let Some(group) = groups.pop() {
        let tokens: Vec<_> = group.into_iter().collect();
        for token in &tokens {
            if let TokenTree::Group(group) = token {
                groups.push(group.stream());
            }
        }
        levels.push(tokens);
    }
    levels
}

fn declared_ending_group(header: &[TokenTree], delimiter: proc_macro2::Delimiter) -> bool {
    delimiter == proc_macro2::Delimiter::Parenthesis
        && matches!(header, [.., TokenTree::Ident(owner), TokenTree::Punct(a), TokenTree::Punct(b), TokenTree::Ident(item)]
            if owner.unraw() == "Expect" && path_sep(a, b) && item.unraw() == "Violation")
}

fn stringify_group(header: &[TokenTree]) -> bool {
    matches!(header, [.., TokenTree::Ident(quote), TokenTree::Punct(bang)]
        if quote.unraw() == "stringify" && bang.as_char() == '!')
}

fn violation_alias(tail: &[TokenTree]) -> bool {
    let [TokenTree::Ident(_), TokenTree::Punct(eq), rest @ ..] = tail else {
        return false;
    };
    eq.as_char() == '='
        && rest
            .iter()
            .position(|token| matches!(token, TokenTree::Punct(semi) if semi.as_char() == ';'))
            .is_some_and(|end| {
                end > 0
                    && matches!(&rest[end - 1], TokenTree::Ident(last) if last.unraw() == "Violation")
            })
}

/// Whether `Self` heads a path to `Violation`, as `Self::Violation` or
/// `<Self>::Violation`.
fn self_violation(tail: &[TokenTree]) -> bool {
    let tail = match tail {
        [TokenTree::Punct(close), rest @ ..] if close.as_char() == '>' => rest,
        rest => rest,
    };
    matches!(tail, [TokenTree::Punct(a), TokenTree::Punct(b), TokenTree::Ident(variant), ..]
        if path_sep(a, b) && variant.unraw() == "Violation")
}

fn qualified_self_prefix(prefix: &[TokenTree]) -> bool {
    let Some(open) = prefix
        .iter()
        .rposition(|token| matches!(token, TokenTree::Punct(p) if p.as_char() == '<'))
    else {
        return false;
    };
    let previous = &prefix[..open];
    if matches!(previous.last(), Some(TokenTree::Group(_)))
        || matches!(previous.last(), Some(TokenTree::Ident(ident)) if ident != "return" && ident != "break" && ident != "yield")
        || matches!(previous, [.., TokenTree::Punct(a), TokenTree::Punct(b)] if path_sep(a, b))
    {
        return false;
    }
    let mut qualifiers = &prefix[open + 1..];
    if let [TokenTree::Punct(a), TokenTree::Punct(b), rest @ ..] = qualifiers
        && path_sep(a, b)
    {
        qualifiers = rest;
    }
    let (chunks, tail) = qualifiers.as_chunks::<3>();
    tail.is_empty() && chunks.iter().all(|chunk| {
        matches!(chunk, [TokenTree::Ident(_), TokenTree::Punct(a), TokenTree::Punct(b)] if path_sep(a, b))
    })
}

fn separate_constructor_markers(tokens: &[TokenTree]) -> bool {
    if tokens
        .iter()
        .any(|token| matches!(token, TokenTree::Punct(p) if matches!(p.as_char(), '<' | '>')))
    {
        return false;
    }
    let standalone = |name| {
        tokens
            .split(|token| matches!(token, TokenTree::Punct(p) if p.as_char() == ','))
            .any(|tokens| matches!(tokens, [TokenTree::Ident(ident)] if ident.unraw() == name))
    };
    standalone("Failure") && standalone("Violation")
}

fn alias_rhs(prefix: &[TokenTree]) -> bool {
    let statement = || {
        prefix
            .iter()
            .rev()
            .take_while(|token| !matches!(token, TokenTree::Punct(p) if p.as_char() == ';'))
    };
    statement().any(|token| matches!(token, TokenTree::Ident(kw) if kw == "type"))
        && statement().any(|token| matches!(token, TokenTree::Punct(eq) if eq.as_char() == '='))
}

fn opaque_sink(
    word: &str,
    prefix: &[TokenTree],
    tail: &[TokenTree],
    in_failure_impl: bool,
    in_import: bool,
) -> bool {
    if word == "Violation" {
        // An `as` behind `Violation` renames the constructor in a `use`
        // declaration; elsewhere it casts a value or qualifies a path.
        if in_import && matches!(tail, [TokenTree::Ident(as_kw), ..] if as_kw == "as") {
            return true;
        }
        return matches!(tail, [TokenTree::Group(group), ..] if group.delimiter() == proc_macro2::Delimiter::Brace && group.stream().into_iter().any(|token| matches!(token, TokenTree::Ident(ident) if ident.unraw() == "rule")));
    }
    if !matches!(word, "Failure" | "Expect") && !(in_failure_impl && word == "Self") {
        return false;
    }
    if let [
        TokenTree::Punct(close),
        TokenTree::Punct(a),
        TokenTree::Punct(b),
        TokenTree::Ident(variant),
        ..,
    ] = tail
        && close.as_char() == '>'
        && path_sep(a, b)
        && variant.unraw() == "Violation"
    {
        return word != "Expect" && qualified_self_prefix(prefix);
    }
    match tail {
        [TokenTree::Ident(ident), ..] => {
            word == "Failure" && ident == "as" && !qualified_self_prefix(prefix)
        }
        [TokenTree::Punct(p), ..] if word == "Failure" && p.as_char() == ';' => alias_rhs(prefix),
        [TokenTree::Punct(p), TokenTree::Ident(variant), ..]
            if word == "Failure" && p.as_char() == ',' =>
        {
            variant.unraw() == "Violation"
        }
        [TokenTree::Punct(first), TokenTree::Punct(second), next, ..]
            if path_sep(first, second) =>
        {
            match next {
                TokenTree::Ident(ident) => ident.unraw() == "Violation",
                TokenTree::Punct(punct) => {
                    (word == "Failure" && punct.as_char() == '*')
                        || (word != "Expect" && punct.as_char() == '$')
                }
                TokenTree::Group(group) => {
                    word == "Failure" && group.delimiter() == proc_macro2::Delimiter::Brace
                }
                _ => false,
            }
        }
        _ => false,
    }
}
