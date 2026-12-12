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
    Bound, Call, ConstantRead, Event, File, Function, Owner, ScopeId, Site, Value, config,
    config::Attributes, modules,
};

mod bindings;
use bindings::{peel, single_name};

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

fn diverging_macro(mac: &syn::Macro) -> bool {
    let path = &mac.path.segments;
    path.last().is_some_and(|last| {
        let name = last.ident.unraw();
        (name == "panic" || name == "unreachable")
            && (path.len() == 1
                || path.len() == 2 && (path[0].ident == "core" || path[0].ident == "std"))
    })
}

/// The wrapper names a forwarded return reads its rule through: the
/// prelude's `Some` and `bool::then_some`. A scanned file that declares or
/// imports either name fails the scan at that item.
const WRAPPERS: [&str; 2] = ["Some", "then_some"];

/// Each item of a file that declares or imports a wrapper name, and each
/// declaration of one in a macro's tokens, by the name's place and its
/// index in [`WRAPPERS`].
#[derive(Default)]
struct WrapperDeclarations {
    wrappers: Vec<(Span, usize)>,
    stringify: bool,
}

impl WrapperDeclarations {
    fn active(attrs: &[Attribute]) -> bool {
        !Attributes::read(attrs).is_ok_and(|attrs| !attrs.active)
    }

    fn note(&mut self, ident: &Ident) {
        self.stringify |= ident.unraw() == "stringify";
        if let Some(wrapper) = WRAPPERS.iter().position(|name| ident.unraw() == name) {
            self.wrappers.push((ident.span(), wrapper));
        }
    }

    fn binding_input(&mut self, mac: &syn::Macro) {
        let mut input = mac.tokens.clone().into_iter();
        if let (Some(TokenTree::Ident(ident)), None) = (input.next(), input.next()) {
            self.note(&ident);
        }
    }

    /// Notes each wrapper name that follows a declaring keyword in an
    /// unexpanded macro's tokens.
    fn tokens(&mut self, stream: TokenStream) {
        if let Ok(item) = syn::parse2::<syn::ItemEnum>(stream.clone()) {
            self.visit_item_enum(&item);
        }
        let tokens: Vec<_> = stream.into_iter().collect();
        for import in opaque_imports(&tokens, false).values() {
            self.visit_item_use(import);
        }
        let mut declaring = false;
        for token in tokens {
            match token {
                TokenTree::Group(group) => {
                    self.tokens(group.stream());
                    declaring = false;
                }
                TokenTree::Ident(ident) => {
                    if declaring {
                        if ident == "mut" {
                            continue;
                        }
                        self.note(&ident);
                    }
                    declaring = ["fn", "struct", "const", "static", "as"]
                        .iter()
                        .any(|keyword| ident == keyword);
                }
                _ => declaring = false,
            }
        }
    }
}

impl<'ast> Visit<'ast> for WrapperDeclarations {
    fn visit_item(&mut self, item: &'ast Item) {
        if Self::active(item_attrs(item)) {
            visit::visit_item(self, item);
        }
    }

    fn visit_impl_item(&mut self, item: &'ast syn::ImplItem) {
        use syn::ImplItem;
        if Self::active(attrs!(item, ImplItem, Const, Fn, Type, Macro)) {
            visit::visit_impl_item(self, item);
        }
    }

    fn visit_trait_item(&mut self, item: &'ast syn::TraitItem) {
        use syn::TraitItem;
        if Self::active(attrs!(item, TraitItem, Const, Fn, Type, Macro)) {
            visit::visit_trait_item(self, item);
        }
    }

    fn visit_foreign_item(&mut self, item: &'ast syn::ForeignItem) {
        use syn::ForeignItem;
        if Self::active(attrs!(item, ForeignItem, Fn, Static, Type, Macro)) {
            visit::visit_foreign_item(self, item);
        }
    }

    fn visit_item_macro(&mut self, item: &'ast syn::ItemMacro) {
        if let Some(ident) = &item.ident {
            self.stringify |= ident.unraw() == "stringify";
        } else {
            self.binding_input(&item.mac);
        }
        visit::visit_item_macro(self, item);
    }

    fn visit_impl_item_macro(&mut self, item: &'ast syn::ImplItemMacro) {
        self.binding_input(&item.mac);
        visit::visit_impl_item_macro(self, item);
    }

    fn visit_stmt_macro(&mut self, stmt: &'ast syn::StmtMacro) {
        if Self::active(&stmt.attrs) {
            self.binding_input(&stmt.mac);
            visit::visit_stmt_macro(self, stmt);
        }
    }

    fn visit_expr(&mut self, expr: &'ast Expr) {
        if Self::active(expr_attrs(expr)) {
            visit::visit_expr(self, expr);
        }
    }

    fn visit_local(&mut self, local: &'ast syn::Local) {
        if Self::active(&local.attrs) {
            visit::visit_local(self, local);
        }
    }

    fn visit_signature(&mut self, sig: &'ast Signature) {
        self.note(&sig.ident);
        visit::visit_signature(self, sig);
    }

    fn visit_item_struct(&mut self, item: &'ast syn::ItemStruct) {
        self.note(&item.ident);
        visit::visit_item_struct(self, item);
    }

    fn visit_item_const(&mut self, item: &'ast syn::ItemConst) {
        self.note(&item.ident);
        visit::visit_item_const(self, item);
    }

    fn visit_item_static(&mut self, item: &'ast syn::ItemStatic) {
        self.note(&item.ident);
        visit::visit_item_static(self, item);
    }

    fn visit_foreign_item_static(&mut self, item: &'ast syn::ForeignItemStatic) {
        self.note(&item.ident);
        visit::visit_foreign_item_static(self, item);
    }

    fn visit_variant(&mut self, variant: &'ast syn::Variant) {
        if Self::active(&variant.attrs) {
            self.note(&variant.ident);
            visit::visit_variant(self, variant);
        }
    }

    fn visit_use_name(&mut self, leaf: &'ast syn::UseName) {
        self.note(&leaf.ident);
    }

    fn visit_use_rename(&mut self, leaf: &'ast syn::UseRename) {
        self.note(&leaf.rename);
    }

    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        self.tokens(mac.tokens.clone());
    }
}

/// Whether `expr` is `bool` whatever its operands' types are: a boolean
/// literal, a comparison, a lazy boolean operation or the negation of such
/// a form. A call of the method `any` counts as one while no scanned file
/// declares a `then_some` for the value it returns: a file that declares
/// the name fails the scan.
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
    Callable(usize, bool),
    ConditionalFunction,
}

impl Binding {
    fn rule(value: Value) -> Self {
        Self::bound(value, false, None)
    }

    fn item(value: Value, declaration: Option<ScopeId>) -> Self {
        Self::bound(value, true, declaration)
    }

    fn bound(value: Value, item: bool, declaration: Option<ScopeId>) -> Self {
        Self::Rule(
            Arc::new(Bound {
                value,
                changed: false.into(),
                declaration,
            }),
            item,
        )
    }
}

#[derive(Default)]
struct Scope {
    locals: BTreeMap<String, Binding>,
    items: BTreeMap<String, Binding>,
    /// Locals whose patterns expose a writable place.
    mutable: BTreeSet<String>,
}

enum OpaqueSource {
    Syntax,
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
    conditional: bool,
    function: Option<usize>,
    observing_return: bool,
    declared_wrappers: [bool; 2],
    shadowed_stringify: bool,
    block: Option<ScopeId>,
    scopes: Vec<Scope>,
    block_functions: BTreeMap<*const Signature, usize>,
    attribute_owners: BTreeSet<*const Attribute>,
    inline: Vec<modules::Part>,
    history_ending: bool,
    is_failure_impl: bool,
    is_trait_impl: bool,
    impl_owner: Option<Vec<String>>,
    /// The names of the macros whose parsed inputs enclose the visited
    /// node, outermost first.
    macro_names: Vec<String>,
    /// The block that holds the outermost macro of `macro_names`.
    macro_block: Option<ScopeId>,
}

pub(super) fn parse(path: &str, text: &str) -> File {
    let mut index = Index {
        file: File {
            path: path.to_owned(),
            includes_root_body: false,
            scope_parents: Vec::new(),
            found: Vec::new(),
            owners: vec![Owner::default()],
            functions: Vec::new(),
            modules: Vec::new(),
        },
        owner: 0,
        conditional: false,
        function: None,
        observing_return: false,
        declared_wrappers: [false; 2],
        shadowed_stringify: false,
        block: None,
        scopes: Vec::new(),
        block_functions: BTreeMap::new(),
        attribute_owners: BTreeSet::new(),
        inline: Vec::new(),
        history_ending: false,
        is_failure_impl: false,
        is_trait_impl: false,
        impl_owner: None,
        macro_names: Vec::new(),
        macro_block: None,
    };
    match syn::parse_file(text) {
        Ok(file) if index.active(&file.attrs) => {
            let mut declared = WrapperDeclarations::default();
            declared.visit_file(&file);
            index.shadowed_stringify = declared.stringify;
            for (span, wrapper) in declared.wrappers {
                index.declared_wrappers[wrapper] = true;
                index.error(
                    span,
                    format!("declares the forwarded wrapper name {}", WRAPPERS[wrapper]),
                );
            }
            index.visit_file(&file);
        }
        Ok(_) => {}
        Err(error) => index.error(error.span(), format!("cannot parse Rust source: {error}")),
    }
    index.file
}

fn name(ident: &Ident) -> String {
    ident.unraw().to_string()
}

fn rule_name(word: &str) -> bool {
    word.len() > 1
        && word
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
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
    fn inline_name(&self) -> String {
        self.inline
            .iter()
            .map(|part| format!("{}/", part.scoped_name()))
            .collect()
    }

    fn scope(&self) -> Option<ScopeId> {
        self.block
            .or_else(|| self.inline.iter().rev().find_map(|part| part.scope))
    }

    fn enter_scope(&mut self) -> Option<ScopeId> {
        let id = ScopeId(self.file.scope_parents.len());
        self.file.scope_parents.push(self.scope());
        self.block.replace(id)
    }

    fn site(&self, span: Span) -> Site {
        Site {
            place: span.into(),
            scope: self.scope(),
            ordinal: self.file.found.len(),
            owner: self.owner,
            inline: self.inline_name(),
            impl_owner: self.impl_owner.clone(),
        }
    }

    fn push(&mut self, span: Span, event: Event) {
        self.file.found.push((self.site(span), event));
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

    fn lookup(&self, name: &str) -> Option<&Binding> {
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| scope.locals.get(name).or_else(|| scope.items.get(name)))
    }

    fn block_item(&self, name: &str) -> Option<&Binding> {
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| scope.items.get(name))
    }

    fn register(&mut self, sig: &Signature, visible: bool, associated: bool) -> usize {
        let id = self.file.functions.len();
        let site = self.site(sig.ident.span());
        let inputs = self.active_params(sig);
        let arity = inputs.values.len();
        let min_arity = inputs.min_arity;
        self.file.functions.push(Function {
            name: name(&sig.ident),
            site,
            visible,
            method: sig.receiver().is_some(),
            associated,
            conditional: self.conditional,
            arity,
            min_arity,
            local: !self.scopes.is_empty(),
            block: self.block,
            changed: false,
            returns: Vec::new(),
        });
        id
    }

    fn function(&mut self, sig: &Signature, body: &Block, visible: bool, associated: bool) {
        let local_impl = associated && !self.scopes.is_empty();
        let quoted = !self.macro_names.is_empty() && self.block.is_some();
        let saved_owner = self.impl_owner.clone();
        if !associated {
            self.impl_owner = None;
        }
        let id = self
            .block_functions
            .remove(&std::ptr::from_ref(sig))
            .unwrap_or_else(|| self.register(sig, visible, associated));
        let previous = self.function.replace(id);
        let saved_return = std::mem::replace(&mut self.observing_return, false);
        let items = self
            .scopes
            .iter()
            .flat_map(|scope| &scope.items)
            .map(|(name, binding)| (name.clone(), binding.clone()))
            .collect();
        let scopes = std::mem::replace(
            &mut self.scopes,
            vec![Scope {
                items,
                ..Scope::default()
            }],
        );
        let saved_block = self.block;
        self.type_parameters(&sig.generics);
        self.visit_signature(sig);
        let inputs = self.active_params(sig);
        for (arg, input) in inputs.values.iter().enumerate() {
            self.bind_pattern(input, |_, projection| match projection {
                Some([]) if quoted => Binding::rule(Value::Unknown("opaque block helper binding")),
                Some([]) if local_impl => {
                    Binding::rule(Value::Unknown("local impl helper calls are unresolved"))
                }
                Some([]) if inputs.stable(arg) => Binding::rule(Value::Parameter(id, arg)),
                Some([]) => Binding::rule(Value::Unknown("conditional rule parameter slot")),
                _ => Binding::rule(Value::Unknown("unsupported parameter pattern")),
            });
        }
        let inspect = super::super::FORWARDS.iter().any(|(path, _, _, how)| {
            *path == self.file.path && matches!(how, super::super::Forward::Returns(target) if *target == self.file.functions[id].name)
        });
        self.observing_return = inspect;
        self.walk_block(body, inspect);
        self.block = saved_block;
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
            conditional: self.conditional,
            arity,
            min_arity,
            local: true,
            block: None,
            changed: false,
            returns: Vec::new(),
        });
        self.closure(closure, Some(id), false);
        id
    }

    fn closure(
        &mut self,
        closure: &syn::ExprClosure,
        id: Option<usize>,
        unsupported_aliases: bool,
    ) {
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
                (Some(id), Some([])) if inputs.stable(index) => {
                    Binding::rule(Value::Parameter(id, index))
                }
                (Some(_), Some([])) => {
                    Binding::rule(Value::Unknown("conditional rule parameter slot"))
                }
                (None, _) if unsupported_aliases => {
                    Binding::rule(Value::Unknown("unsupported closure aliases"))
                }
                (None, _) => Binding::rule(Value::Unbound(name(ident), previous)),
                _ => Binding::rule(Value::Unknown("unsupported closure parameter")),
            });
        }
        self.visit_expr(&closure.body);
        self.scopes.pop();
        self.function = previous;
        self.observing_return = saved_return;
    }

    fn visit_owned_item(&mut self, item: &Item) {
        if !self.active(item_attrs(item)) {
            return self.quoted_disabled_item(item);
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
                    self.attribute_owners.insert(std::ptr::from_ref(attr));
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
                self.attribute_owners.remove(&std::ptr::from_ref(attr));
            }
        }
        self.owner = previous;
    }

    fn active_item(&mut self, item: &Item) {
        let previous = self.conditional;
        self.conditional |= Attributes::read(item_attrs(item)).is_ok_and(|attrs| attrs.conditional);
        let type_decl = match item {
            Item::Struct(item) => Some(&item.ident),
            Item::Enum(item) => Some(&item.ident),
            Item::Union(item) => Some(&item.ident),
            Item::Trait(item) => Some(&item.ident),
            Item::TraitAlias(item) => Some(&item.ident),
            _ => None,
        };
        if let Some(ident) = type_decl {
            if self.block.is_some() || !self.macro_names.is_empty() {
                self.path_import(ident.span(), name(ident), None, true);
            } else {
                self.push(ident.span(), Event::TypeDeclaration(name(ident)));
            }
        }
        if let Item::Verbatim(tokens) = item {
            self.opaque(item.span(), "unparsed item", tokens);
        } else {
            visit::visit_item(self, item);
        }
        self.conditional = previous;
    }

    fn quoted_constant(&mut self, ident: &Ident) -> bool {
        // The macro decides what its input expands to, so a header there
        // counts as a possible declaration of the constant.
        if let Some(origin) = self.macro_names.last() {
            self.push(
                ident.span(),
                Event::Opaque {
                    name: origin.clone(),
                    words: BTreeSet::new(),
                    constants: BTreeSet::from([name(ident)]),
                    qualifiers: BTreeSet::new(),
                    sink: false,
                    module: false,
                    item: false,
                    definition: false,
                    block: self.macro_block,
                },
            );
            true
        } else {
            false
        }
    }

    fn quoted_disabled_item(&mut self, item: &Item) {
        match item {
            Item::Const(item) => {
                self.quoted_constant(&item.ident);
            }
            Item::Static(item) => {
                self.quoted_constant(&item.ident);
            }
            _ => {}
        }
    }

    fn constant(&mut self, ident: &Ident, expr: &Expr, ty: &syn::Type, local: bool) {
        if self.quoted_constant(ident) {
            return;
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
                conditional: self.conditional,
            },
        );
    }
}

impl<'ast> Visit<'ast> for Index {
    fn visit_file(&mut self, file: &'ast syn::File) {
        self.conditional = Attributes::read(&file.attrs).is_ok_and(|attrs| attrs.conditional);
        for attr in &file.attrs {
            self.visit_attribute(attr);
        }
        for item in &file.items {
            if let Item::Macro(item) = item
                && item.ident.is_none()
                && item.mac.path.leading_colon.is_some()
                && path_names(&item.mac.path) == ["core", "include"]
                && syn::parse2::<syn::LitStr>(item.mac.tokens.clone())
                    .is_ok_and(|path| path.value() == "mod.rs")
                && Attributes::read(&item.attrs)
                    .is_ok_and(|attrs| attrs.active && !attrs.conditional)
            {
                self.file.includes_root_body = true;
            }
            self.visit_owned_item(item);
        }
    }

    fn visit_item(&mut self, item: &'ast Item) {
        if self.active(item_attrs(item)) {
            self.active_item(item);
        } else {
            self.quoted_disabled_item(item);
        }
    }

    fn visit_expr(&mut self, expr: &'ast Expr) {
        if self.active(expr_attrs(expr)) {
            self.mark_expr_write(expr);
            if let Expr::Verbatim(tokens) = expr {
                self.opaque(expr.span(), "unparsed expression", tokens);
            } else {
                visit::visit_expr(self, expr);
            }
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
            if path.is_some() {
                self.error(
                    item.ident.span(),
                    format!("opaque {origin} can hide a module declaration"),
                );
            }
            if item.content.is_none() {
                return;
            }
        }
        let part = modules::Part {
            name: name(&item.ident),
            path,
            scope: self.block,
        };
        if self.block.is_some() {
            self.path_import(item.ident.span(), part.name.clone(), None, true);
        }
        self.file.modules.push(modules::Declaration {
            inline: self.inline.clone(),
            external: part.clone(),
            is_inline: item.content.is_some(),
            quoted: !self.macro_names.is_empty(),
            place: item.ident.span().into(),
        });
        if let Some((_, items)) = &item.content {
            self.inline.push(part);
            let enclosing_block = self.block.take();
            let enclosing_impl = self.impl_owner.take();
            let scopes = std::mem::take(&mut self.scopes);
            for item in items {
                self.visit_owned_item(item);
            }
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
        }
    }

    fn visit_trait_item(&mut self, node: &'ast syn::TraitItem) {
        use syn::TraitItem;
        if self.active(attrs!(node, TraitItem, Const, Fn, Type, Macro)) {
            visit::visit_trait_item(self, node);
        }
    }

    fn visit_foreign_item(&mut self, node: &'ast syn::ForeignItem) {
        use syn::ForeignItem;
        if self.active(attrs!(node, ForeignItem, Fn, Static, Type, Macro)) {
            visit::visit_foreign_item(self, node);
        }
    }

    fn visit_foreign_item_static(&mut self, item: &'ast syn::ForeignItemStatic) {
        if self.scopes.is_empty() || !self.macro_names.is_empty() {
            self.unavailable(&item.ident);
        }
        visit::visit_foreign_item_static(self, item);
    }

    fn visit_item_fn(&mut self, item: &'ast syn::ItemFn) {
        if self.block.is_some() {
            self.quoted_constant(&item.sig.ident);
        }
        for attr in &item.attrs {
            self.visit_attribute(attr);
        }
        self.function(
            &item.sig,
            &item.block,
            !matches!(item.vis, Visibility::Inherited),
            false,
        );
    }

    fn visit_impl_item_fn(&mut self, item: &'ast syn::ImplItemFn) {
        if self.active(&item.attrs) {
            for attr in &item.attrs {
                self.visit_attribute(attr);
            }
            self.function(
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
        }
    }

    fn visit_trait_item_fn(&mut self, item: &'ast syn::TraitItemFn) {
        if let Some(body) = &item.default {
            for attr in &item.attrs {
                self.visit_attribute(attr);
            }
            self.function(&item.sig, body, true, false);
        } else {
            visit::visit_trait_item_fn(self, item);
        }
    }

    fn visit_item_impl(&mut self, item: &'ast syn::ItemImpl) {
        let previous_trait = std::mem::replace(&mut self.is_trait_impl, item.trait_.is_some());
        let previous_owner = std::mem::replace(&mut self.impl_owner, inherent_owner(item));
        let previous = self.is_failure_impl;
        let saved_block = self.block;
        self.type_parameters(&item.generics);
        self.is_failure_impl = type_ends(&item.self_ty, "Failure");
        visit::visit_item_impl(self, item);
        self.block = saved_block;
        self.is_failure_impl = previous;
        self.is_trait_impl = previous_trait;
        self.impl_owner = previous_owner;
    }

    fn visit_item_static(&mut self, item: &'ast syn::ItemStatic) {
        if self.scopes.is_empty() || !self.macro_names.is_empty() {
            self.unavailable(&item.ident);
        }
        visit::visit_item_static(self, item);
    }

    fn visit_item_const(&mut self, item: &'ast syn::ItemConst) {
        self.constant(&item.ident, &item.expr, &item.ty, !self.scopes.is_empty());
        visit::visit_item_const(self, item);
    }

    fn visit_impl_item_const(&mut self, item: &'ast syn::ImplItemConst) {
        if self.active(&item.attrs) {
            self.constant(&item.ident, &item.expr, &item.ty, true);
            visit::visit_impl_item_const(self, item);
        }
    }

    fn visit_trait_item_const(&mut self, item: &'ast syn::TraitItemConst) {
        self.quoted_constant(&item.ident);
        visit::visit_trait_item_const(self, item);
    }

    fn visit_item_type(&mut self, item: &'ast syn::ItemType) {
        self.type_alias(&item.ty);
        let mut ty = item.ty.as_ref();
        let source = loop {
            ty = match ty {
                syn::Type::Paren(paren) => &paren.elem,
                syn::Type::Group(group) => &group.elem,
                syn::Type::Path(ty)
                    if ty.qself.is_none()
                        && ty.path.segments.iter().all(|seg| seg.arguments.is_empty()) =>
                {
                    break Some(fact_path(&ty.path));
                }
                _ => break None,
            };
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

    fn visit_item_use(&mut self, item: &'ast syn::ItemUse) {
        if self.scopes.is_empty() || !self.macro_names.is_empty() {
            self.renamed_bindings(&item.tree, false);
        }
        let mut prefix = item
            .leading_colon
            .is_some()
            .then(String::new)
            .into_iter()
            .collect();
        self.import(&item.tree, &mut prefix, false);
        visit::visit_item_use(self, item);
    }

    fn visit_expr_path(&mut self, expr: &'ast syn::ExprPath) {
        let parts = fact_path(&expr.path);
        if self.failure_path(&expr.path, expr.qself.as_ref()) {
            self.error(expr.span(), "Failure::Violation not called");
        }
        if !self.history_ending
            && let Some(word) = parts.last()
        {
            self.push(expr.span(), Event::HistoryName(word.clone()));
        }
        if parts.len() != 1 || self.lookup(&parts[0]).is_none() {
            self.push(expr.span(), Event::Reference(parts, None));
        } else {
            match self.lookup(&parts[0]) {
                Some(Binding::Callable(id, _)) => {
                    self.push(expr.span(), Event::Reference(parts, Some(*id)));
                }
                Some(Binding::ConditionalFunction) => {
                    self.error(
                        expr.span(),
                        format!("conditional block function {}", parts[0]),
                    );
                }
                _ => {}
            }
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
                let path = fact_path(&callee.path);
                let binding = if path.len() == 1 {
                    self.lookup(&path[0])
                } else {
                    None
                };
                let local = if let Some(Binding::Callable(id, _)) = binding {
                    Some(*id)
                } else {
                    None
                };
                let generic = callee.qself.is_some()
                    || callee
                        .path
                        .segments
                        .iter()
                        .any(|seg| !seg.arguments.is_empty());
                let shadowed = binding.is_some() && local.is_none();
                if matches!(binding, Some(Binding::ConditionalFunction)) {
                    self.error(
                        callee.span(),
                        format!("conditional block function {}", path[0]),
                    );
                }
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
            }),
        );
        visit::visit_expr_method_call(self, call);
    }

    fn visit_expr_struct(&mut self, expr: &'ast syn::ExprStruct) {
        if self.failure_path(&expr.path, expr.qself.as_ref()) {
            self.error(expr.path.span(), "Failure::Violation not called");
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
            return;
        };
        for attr in &local.attrs {
            self.visit_attribute(attr);
        }
        self.visit_pat(&local.pat);
        if let Some(init) = &local.init {
            if !attrs.conditional
                && let Expr::Closure(closure) = peel(&init.expr)
                && let Some(pat) = single_name(&local.pat)
                && self.active(&closure.attrs)
            {
                let id = self.named_closure(&pat.ident, closure);
                self.declare(
                    &pat.ident,
                    pat.mutability.is_some(),
                    Binding::Callable(id, false),
                );
                return;
            }
            if let Expr::Closure(closure) = peel(&init.expr)
                && bindings::has_at_pattern(&local.pat)
                && self.active(&closure.attrs)
            {
                self.closure(closure, None, true);
            } else {
                self.visit_expr(&init.expr);
            }
            if let Some((_, diverge)) = &init.diverge {
                self.visit_expr(diverge);
            }
            self.bind_expr(&local.pat, &init.expr, attrs.conditional);
            return;
        }
        if attrs.conditional {
            self.bind_pattern(&local.pat, |_, _| {
                Binding::rule(Value::Unknown("conditional rule binding"))
            });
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
        self.closure(closure, None, false);
    }

    fn visit_ident(&mut self, ident: &'ast Ident) {
        self.word(name(ident));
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
        let first = self.file.found.len();
        self.inspect_meta(&attr.meta, attr.span());
        if self.attribute_owners.remove(&std::ptr::from_ref(attr)) {
            for (site, event) in &mut self.file.found[first..] {
                if matches!(event, Event::Opaque { .. }) {
                    site.owner = 0;
                }
            }
        }
    }

    fn visit_pat(&mut self, pat: &'ast Pat) {
        if self.active(pat_attrs(pat)) {
            visit::visit_pat(self, pat);
        }
    }

    fn visit_field_pat(&mut self, field: &'ast syn::FieldPat) {
        if self.active(&field.attrs) {
            visit::visit_field_pat(self, field);
        }
    }

    fn visit_field(&mut self, field: &'ast syn::Field) {
        if self.active(&field.attrs) {
            visit::visit_field(self, field);
        }
    }

    fn visit_variant(&mut self, variant: &'ast syn::Variant) {
        if self.active(&variant.attrs) {
            visit::visit_variant(self, variant);
        }
    }

    fn visit_generic_param(&mut self, param: &'ast syn::GenericParam) {
        let attrs = match param {
            syn::GenericParam::Lifetime(param) => &param.attrs,
            syn::GenericParam::Type(param) => &param.attrs,
            syn::GenericParam::Const(param) => &param.attrs,
        };
        if self.active(attrs) {
            visit::visit_generic_param(self, param);
        }
    }

    fn visit_bare_fn_arg(&mut self, arg: &'ast syn::BareFnArg) {
        if self.active(&arg.attrs) {
            visit::visit_bare_fn_arg(self, arg);
        }
    }

    fn visit_bare_variadic(&mut self, arg: &'ast syn::BareVariadic) {
        if self.active(&arg.attrs) {
            visit::visit_bare_variadic(self, arg);
        }
    }

    fn visit_variadic(&mut self, arg: &'ast syn::Variadic) {
        if self.active(&arg.attrs) {
            visit::visit_variadic(self, arg);
        }
    }

    fn visit_token_stream(&mut self, tokens: &'ast TokenStream) {
        let description = self.macro_names.last().map_or_else(
            || "unparsed syntax".to_owned(),
            |name| format!("{name} (unparsed syntax)"),
        );
        self.opaque(tokens.span(), &description, tokens);
    }

    fn visit_item_macro(&mut self, item: &'ast syn::ItemMacro) {
        for attr in &item.attrs {
            self.visit_attribute(attr);
        }
        if let Some(ident) = &item.ident {
            self.visit_ident(ident);
        } else {
            self.record_macro_invocation(&item.mac);
        }
        self.macro_tokens(&item.mac, item.ident.is_none(), item.ident.as_ref());
    }

    fn visit_stmt_macro(&mut self, stmt: &'ast syn::StmtMacro) {
        if self.active(&stmt.attrs) {
            for attr in &stmt.attrs {
                self.visit_attribute(attr);
            }
            self.record_macro_invocation(&stmt.mac);
            let mut tokens = stmt.mac.tokens.clone().into_iter();
            let declaration = matches!((tokens.next(), tokens.next()), (Some(TokenTree::Ident(ident)), None) if rule_name(&name(&ident)));
            self.macro_tokens(&stmt.mac, declaration, None);
        }
    }

    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        self.macro_tokens(mac, false, None);
    }
}

impl Index {
    fn record_macro_invocation(&mut self, mac: &syn::Macro) {
        if self.macro_names.is_empty()
            && let Some(ident) = mac.path.get_ident()
        {
            self.push(
                ident.span(),
                Event::MacroInvocation {
                    name: name(ident),
                    block: self.block,
                },
            );
        }
    }

    fn macro_tokens(&mut self, mac: &syn::Macro, item: bool, definition: Option<&Ident>) {
        let path = definition.map_or_else(|| path_names(&mac.path).join("::"), name);
        if mac.tokens.is_empty() {
            return;
        }
        let stringify = definition.is_none()
            && !self.shadowed_stringify
            && matches!(
                path.as_str(),
                "stringify" | "core::stringify" | "std::stringify"
            );
        if !stringify {
            self.mark_named(&mac.tokens);
        }
        if self.macro_names.len() < 32
            && !stringify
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
            }
            self.macro_names.push(path);
            for item in &items {
                self.visit_item(item);
            }
            self.macro_names.pop();
        } else {
            if definition.is_none()
                && !stringify
                && !self.scopes.is_empty()
                && let Ok(expr) = syn::parse2::<Expr>(mac.tokens.clone())
                && self.active(expr_attrs(&expr))
            {
                self.mark_expr_write(peel(&expr));
            }
            self.opaque_at(
                mac.path.span(),
                &path,
                &mac.tokens,
                OpaqueSource::Macro {
                    item: item && (!stringify || self.block.is_none()),
                    definition: definition.is_some(),
                },
            );
        }
    }

    fn failure_path(&self, path: &syn::Path, qself: Option<&syn::QSelf>) -> bool {
        ends(path, "Failure", "Violation")
            || self.is_failure_impl && ends(path, "Self", "Violation")
            || path.segments.len() == 1
                && path.segments[0].ident.unraw() == "Violation"
                && qself.is_some_and(|q| q.position == 0 && type_ends(&q.ty, "Failure"))
    }

    fn type_alias(&mut self, ty: &syn::Type) {
        if type_ends(ty, "Failure") || type_ends(ty, "Violation") {
            self.error(ty.span(), "renames Failure or imports its variants");
        }
    }

    fn inspect_meta(&mut self, meta: &syn::Meta, span: Span) {
        use syn::Meta;
        if config::key(meta.path(), "cfg_attr") {
            if let Ok((condition, attrs)) = config::cfg_attr(meta)
                && condition != Some(false)
            {
                for meta in attrs {
                    self.inspect_meta(&meta, meta.span());
                }
            }
            return;
        }
        if ["cfg", "path", "test"]
            .iter()
            .any(|name| config::key(meta.path(), name))
        {
            return;
        }
        match meta {
            Meta::List(list) => self.opaque(
                span,
                &format!("attribute {}", path_names(&list.path).join("::")),
                &list.tokens,
            ),
            Meta::NameValue(value) if let Expr::Macro(expr) = &value.value => self.opaque(
                expr.span(),
                &path_names(&expr.mac.path).join("::"),
                &expr.mac.tokens,
            ),
            _ => {}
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
        if self.quoted_constant(ident) {
            return;
        }
        if self.scopes.is_empty() {
            self.push(
                ident.span(),
                Event::Const {
                    name: name(ident),
                    value: None,
                    local: false,
                    string_type: false,
                    conditional: self.conditional,
                },
            );
        } else {
            self.bind(
                ident,
                Binding::item(Value::Unknown("unsupported named rule source"), self.block),
            );
        }
    }

    fn renamed_bindings(&mut self, tree: &syn::UseTree, bare: bool) {
        use syn::UseTree;
        match tree {
            UseTree::Path(path) => self.renamed_bindings(&path.tree, false),
            UseTree::Group(group) => {
                for tree in &group.items {
                    self.renamed_bindings(tree, bare);
                }
            }
            UseTree::Rename(alias)
                if name(&alias.ident) != name(&alias.rename) && rule_name(&name(&alias.rename)) =>
            {
                self.unavailable(&alias.rename)
            }
            UseTree::Rename(alias)
                if bare
                    && matches!(
                        self.block_item(&name(&alias.ident)),
                        Some(Binding::Callable(_, true) | Binding::ConditionalFunction)
                    ) =>
            {
                self.bind(
                    &alias.rename,
                    Binding::item(
                        Value::Unknown("unsupported block function alias"),
                        self.block,
                    ),
                );
            }
            UseTree::Rename(alias) => self.mask_imported_local(&alias.rename),
            UseTree::Name(leaf) if leaf.ident != "self" => self.mask_imported_local(&leaf.ident),
            _ => {}
        }
    }

    fn mask_imported_local(&mut self, ident: &Ident) {
        if matches!(
            self.lookup(&name(ident)),
            Some(Binding::Rule(_, false) | Binding::Callable(_, false))
        ) {
            self.bind(
                ident,
                Binding::item(
                    Value::Unknown("cannot resolve imported rule binding"),
                    self.block,
                ),
            );
        }
    }

    fn type_parameters(&mut self, generics: &syn::Generics) {
        let mut params = generics.type_params().peekable();
        if params.peek().is_some() {
            let _ = self.enter_scope();
        }
        for param in params {
            if !self.active(&param.attrs) {
                continue;
            }
            self.push(
                param.span(),
                Event::PathImport {
                    name: name(&param.ident),
                    source: None,
                    block: self.block,
                    type_only: true,
                    conditional: self.conditional,
                    quoted: None,
                },
            );
        }
    }

    fn path_import(
        &mut self,
        span: Span,
        name: String,
        source: Option<Vec<String>>,
        type_only: bool,
    ) {
        self.push(
            span,
            Event::PathImport {
                name,
                source: source.filter(|_| self.macro_names.is_empty()),
                block: self.block,
                type_only,
                conditional: self.conditional,
                quoted: self.macro_names.last().cloned(),
            },
        );
    }

    fn import(&mut self, tree: &syn::UseTree, prefix: &mut Vec<String>, opaque: bool) {
        use syn::UseTree;
        let rename = match tree {
            UseTree::Path(path) => {
                prefix.push(name(&path.ident));
                self.import(&path.tree, prefix, opaque);
                prefix.pop();
                return;
            }
            UseTree::Group(group) => {
                for tree in &group.items {
                    self.import(tree, prefix, opaque);
                }
                return;
            }
            UseTree::Rename(alias) => {
                let original = name(&alias.ident);
                let mut path = prefix.clone();
                if original != "self" {
                    path.push(original.clone());
                }
                if !path.is_empty() {
                    self.path_import(
                        alias.rename.span(),
                        name(&alias.rename),
                        Some(path.clone()),
                        original == "self",
                    );
                    let local = if path.len() == 1 {
                        self.block_item(&path[0])
                    } else {
                        None
                    };
                    if self.macro_names.is_empty() {
                        match local {
                            Some(Binding::ConditionalFunction) => {
                                self.error(
                                    alias.span(),
                                    format!("conditional block function {original}"),
                                );
                            }
                            Some(Binding::Callable(id, true)) => {
                                self.push(alias.span(), Event::Reference(path, Some(*id)));
                            }
                            _ => self.push(alias.span(), Event::Reference(path, None)),
                        }
                    }
                }
                let rename = matches!(original.as_str(), "Failure" | "Violation");
                if !opaque && !self.history_ending {
                    self.push(alias.span(), Event::HistoryName(original));
                }
                rename
            }
            UseTree::Name(leaf) => {
                if leaf.ident == "self" {
                    if let Some(name) = prefix.last() {
                        self.path_import(leaf.span(), name.clone(), Some(prefix.clone()), true);
                    }
                    return;
                }
                let name = name(&leaf.ident);
                let mut source = prefix.clone();
                source.push(name.clone());
                self.path_import(leaf.span(), name, Some(source), false);
                false
            }
            UseTree::Glob(glob) => {
                self.path_import(glob.span(), "*".into(), Some(prefix.clone()), false);
                false
            }
        };
        if !opaque && (rename || prefix.iter().any(|segment| segment == "Failure")) {
            self.error(tree.span(), "renames Failure or imports its variants");
        }
    }

    fn walk_block(&mut self, block: &Block, returns: bool) {
        let enclosing_block = self.enter_scope();
        self.scopes.push(Scope::default());
        for stmt in &block.stmts {
            match stmt {
                Stmt::Item(Item::Const(item)) => {
                    if let Some(attrs) = self.checked_attrs(&item.attrs) {
                        let definite = !attrs.conditional && self.macro_names.is_empty();
                        let value = if !self.macro_names.is_empty() {
                            Value::Unknown("a macro's input declares the rule constant")
                        } else if attrs.conditional {
                            Value::Unknown("conditional rule binding")
                        } else {
                            literal(&item.expr).map_or(
                                Value::Unknown("unsupported local constant initializer"),
                                Value::Text,
                            )
                        };
                        let declaration = self.block.filter(|_| definite);
                        self.bind(&item.ident, Binding::item(value, declaration));
                    }
                }
                Stmt::Item(Item::Static(item)) if self.active(&item.attrs) => {
                    self.unavailable(&item.ident)
                }
                Stmt::Item(Item::ForeignMod(item)) if self.active(&item.attrs) => {
                    for node in &item.items {
                        if let syn::ForeignItem::Static(item) = node
                            && self.active(&item.attrs)
                        {
                            self.unavailable(&item.ident);
                        }
                    }
                }
                Stmt::Item(Item::Fn(item)) => {
                    let Some(attrs) = self.checked_attrs(&item.attrs) else {
                        continue;
                    };
                    let id =
                        self.register(&item.sig, !matches!(item.vis, Visibility::Inherited), false);
                    self.block_functions
                        .insert(std::ptr::from_ref(&item.sig), id);
                    let binding = if attrs.conditional {
                        Binding::ConditionalFunction
                    } else {
                        Binding::Callable(id, true)
                    };
                    self.bind(&item.sig.ident, binding);
                }
                _ => {}
            }
        }
        for stmt in &block.stmts {
            if let Stmt::Item(Item::Use(item)) = stmt
                && self.active(&item.attrs)
            {
                self.renamed_bindings(&item.tree, item.leading_colon.is_none());
            }
        }
        if let Some((last, preceding)) = block.stmts.split_last() {
            for stmt in preceding {
                self.visit_stmt(stmt);
            }
            if returns && let Stmt::Expr(expr, None) = last {
                self.return_expr(expr);
            } else {
                self.visit_stmt(last);
            }
        }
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
            self.mask(&arm.pat);
            if let Some((_, guard)) = &arm.guard {
                self.condition(guard);
            }
            if returns {
                self.return_expr(&arm.body);
            } else {
                self.visit_expr(&arm.body);
            }
            self.scopes.pop();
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
            return;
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
                self.mark_expr_write(peel(expr));
                self.visit_expr(&node.expr);
                for arm in &node.arms {
                    self.walk_arm(arm, true);
                }
                return;
            }
            Expr::Call(call) if self.prelude_some(&call.func) => self.active_args(&call.args),
            Expr::MethodCall(call)
                if call.method.unraw() == WRAPPERS[1]
                    && !self.declared_wrappers[1]
                    && boolean(&call.receiver) =>
            {
                self.active_args(&call.args)
            }
            Expr::Path(path)
                if path
                    .path
                    .segments
                    .last()
                    .is_some_and(|seg| seg.ident.unraw() == "None") =>
            {
                return self.visit_expr(expr);
            }
            Expr::Return(_) | Expr::Continue(_) | Expr::Break(_) => return self.visit_expr(expr),
            Expr::Macro(node) if diverging_macro(&node.mac) => {
                return self.visit_expr(expr);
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
        self.visit_expr(expr);
    }

    /// Whether `func` is the bare name `Some` in a file that declares or
    /// imports no `Some`, with no binding of that name in scope.
    fn prelude_some(&self, func: &Expr) -> bool {
        matches!(peel(func), Expr::Path(path) if path.qself.is_none()
            && path.path.get_ident().is_some_and(|ident| ident.unraw() == WRAPPERS[0]))
            && !self.declared_wrappers[0]
            && self.lookup(WRAPPERS[0]).is_none()
    }

    fn record_return(&mut self, span: Span, value: Value) {
        if let Some(id) = self.function {
            let site = self.site(span);
            self.file.functions[id].returns.push((site, value));
        }
    }

    fn mark_expr_write(&mut self, expr: &Expr) {
        match expr {
            Expr::Assign(assign) => self.mark_place(&assign.left, true),
            Expr::Binary(binary) if compound_write(&binary.op) => self.mark_written(&binary.left),
            Expr::RawAddr(reference)
                if matches!(reference.mutability, syn::PointerMutability::Mut(_)) =>
            {
                self.mark_written(&reference.expr)
            }
            Expr::Reference(reference) if reference.mutability.is_some() => {
                self.mark_written(&reference.expr)
            }
            Expr::Match(node) => {
                for arm in &node.arms {
                    if !Attributes::read(&arm.attrs).is_ok_and(|attrs| !attrs.active) {
                        self.borrow(&arm.pat, &node.expr);
                    }
                }
            }
            Expr::MethodCall(call) => {
                if let Expr::Path(path) = peel(&call.receiver)
                    && let Some(ident) = path.path.get_ident()
                    && self.mutable(&name(ident))
                {
                    self.mark_written(&call.receiver);
                }
            }
            _ => {}
        }
    }

    fn mark_written(&mut self, expr: &Expr) {
        self.mark_place(expr, false);
    }

    fn mark_place(&mut self, expr: &Expr, assignee: bool) {
        match peel(expr) {
            Expr::Path(path) => match path
                .path
                .get_ident()
                .and_then(|ident| self.lookup(&name(ident)))
            {
                Some(Binding::Rule(bound, _)) => bound.changed.store(true, Relaxed),
                Some(Binding::Callable(id, false)) => {
                    let id = *id;
                    self.file.functions[id].changed = true;
                }
                Some(Binding::Callable(_, true) | Binding::ConditionalFunction) | None => {}
            },
            Expr::Tuple(tuple) => {
                for part in &tuple.elems {
                    self.mark_place(part, assignee);
                }
            }
            Expr::Array(array) => {
                for part in &array.elems {
                    self.mark_place(part, assignee);
                }
            }
            Expr::Struct(node) => {
                for field in &node.fields {
                    self.mark_place(&field.expr, assignee);
                }
            }
            Expr::Call(call) if assignee && matches!(peel(&call.func), Expr::Path(_)) => {
                for arg in &call.args {
                    self.mark_place(arg, true);
                }
            }
            Expr::Unary(node) if matches!(node.op, syn::UnOp::Deref(_)) => {
                self.mark_written(&node.expr)
            }
            _ => {}
        }
    }

    /// Marks each `mut` binding that `tokens` name as written: an unparsed
    /// macro can assign to, or mutably borrow, a binding it is given.
    fn mark_named(&mut self, tokens: &TokenStream) {
        for token in tokens.clone() {
            match token {
                TokenTree::Group(group) => self.mark_named(&group.stream()),
                TokenTree::Ident(ident) if self.mutable(&name(&ident)) => {
                    self.mark_written(&Expr::Path(syn::ExprPath {
                        attrs: Vec::new(),
                        qself: None,
                        path: ident.into(),
                    }));
                }
                _ => {}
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
        let mut qualifiers = BTreeSet::new();
        let definition = matches!(
            source,
            OpaqueSource::Macro {
                definition: true,
                ..
            }
        );
        let mut groups = vec![(stream.clone(), history && !self.history_ending, false)];
        let mut sink = false;
        let mut module = false;
        while let Some((group, names, inherited_import)) = groups.pop() {
            let tokens: Vec<_> = group.into_iter().collect();
            sink |= separate_constructor_markers(&tokens);
            let imports = opaque_imports(&tokens, false);
            let quoting = !self.shadowed_stringify
                && matches!(origin, "stringify" | "core::stringify" | "std::stringify");
            if history && !quoting {
                let written = opaque_imports(&tokens, true);
                if definition {
                    for item in written.values() {
                        introduced_imports(&item.tree, &mut constants);
                    }
                } else {
                    self.macro_names.push(origin.to_owned());
                    for item in written.values() {
                        let mut prefix = item
                            .leading_colon
                            .is_some()
                            .then(String::new)
                            .into_iter()
                            .collect();
                        self.import(&item.tree, &mut prefix, true);
                    }
                    self.macro_names.pop();
                }
            }
            let mut in_import = inherited_import;
            for (index, token) in tokens.iter().enumerate() {
                match token {
                    TokenTree::Group(group) => {
                        module |= possible_module_attribute(
                            &tokens[..index],
                            group,
                            &tokens[index + 1..],
                        );
                        groups.push((
                            group.stream(),
                            names && !declared_ending_group(&tokens[..index], group.delimiter()),
                            in_import,
                        ));
                    }
                    TokenTree::Ident(ident) => {
                        let word = name(ident);
                        let tail = &tokens[index + 1..];
                        in_import |= imports.contains_key(&index);
                        if in_import
                            && rule_name(&word)
                            && matches!(tokens[..index].last(), Some(TokenTree::Ident(keyword)) if keyword == "as")
                        {
                            constants.insert(word.clone());
                        }
                        if matches!(
                            word.as_str(),
                            "mod" | "struct" | "enum" | "union" | "trait" | "type"
                        ) && let [TokenTree::Ident(bound), ..] = tail
                        {
                            qualifiers.insert(name(bound));
                        }
                        if ident == "fn"
                            && let [TokenTree::Ident(bound), TokenTree::Group(params), ..] = tail
                            && params.delimiter() == proc_macro2::Delimiter::Parenthesis
                        {
                            constants.insert(name(bound));
                        }
                        if ident == "const" || ident == "static" {
                            let declaration = if ident == "static"
                                && let [TokenTree::Ident(mutable), rest @ ..] = tail
                                && mutable == "mut"
                            {
                                rest
                            } else {
                                tail
                            };
                            if let [TokenTree::Ident(bound), TokenTree::Punct(colon), ..] =
                                declaration
                                && colon.as_char() == ':'
                            {
                                constants.insert(name(bound));
                            }
                        }
                        if names
                            && (!in_import
                                || matches!(tail, [TokenTree::Ident(as_kw), ..] if as_kw == "as"))
                        {
                            self.push(ident.span(), Event::HistoryName(word.clone()));
                        }
                        sink |= opaque_sink(&word, &tokens[..index], tail, self.is_failure_impl);
                        self.word(word.clone());
                        words.insert(word);
                    }
                    TokenTree::Literal(token) => {
                        if let Ok(lit) =
                            syn::parse2::<Lit>(TokenStream::from(TokenTree::Literal(token.clone())))
                        {
                            self.literal_words(&lit);
                            if history
                                && let Lit::Str(text) = &lit
                                && !text.token().to_string().starts_with('r')
                            {
                                self.push(text.span(), Event::Text(text.value()));
                            }
                        }
                    }
                    TokenTree::Punct(punct) if punct.as_char() == ';' => {
                        in_import = inherited_import
                    }
                    TokenTree::Punct(_) => {}
                }
            }
        }
        module |= words.contains("mod") && words.contains("path");
        self.push(
            span,
            Event::Opaque {
                name: origin.to_owned(),
                words,
                constants,
                qualifiers,
                sink,
                module,
                item: matches!(source, OpaqueSource::Macro { item: true, .. }),
                definition,
                block: if history { self.block } else { None },
            },
        );
    }
}

fn opaque_imports(tokens: &[TokenTree], partial: bool) -> BTreeMap<usize, syn::ItemUse> {
    let parse = |group: &[TokenTree], add_semicolon: bool| {
        let mut stream: TokenStream = group
            .iter()
            .enumerate()
            .filter(|(index, token)| {
                !(partial
                    && matches!(token, TokenTree::Punct(punct) if punct.as_char() == '$')
                    && matches!(
                        group.get(index.saturating_add(1)),
                        Some(TokenTree::Ident(_))
                    ))
            })
            .map(|(_, token)| token.clone())
            .collect();
        if add_semicolon {
            stream.extend([TokenTree::Punct(proc_macro2::Punct::new(
                ';',
                Spacing::Alone,
            ))]);
        }
        syn::parse2::<syn::ItemUse>(stream).ok()
    };
    let mut starts = BTreeMap::new();
    let mut candidate = None;
    for (index, token) in tokens.iter().enumerate() {
        match token {
            TokenTree::Ident(ident) if ident == "use" => candidate = Some(index),
            TokenTree::Punct(punct) if punct.as_char() == ';' => {
                if let Some(start) = candidate.take()
                    && let Some(item) = parse(&tokens[start..=index], false)
                {
                    starts.insert(start, item);
                }
            }
            _ => {}
        }
    }
    if partial
        && let Some(start) = candidate
        && let Some(item) = parse(&tokens[start..], true)
    {
        starts.insert(start, item);
    }
    starts
}

fn introduced_imports(tree: &syn::UseTree, names: &mut BTreeSet<String>) {
    match tree {
        syn::UseTree::Path(path) => introduced_imports(&path.tree, names),
        syn::UseTree::Group(group) => {
            for tree in &group.items {
                introduced_imports(tree, names);
            }
        }
        syn::UseTree::Name(leaf) => {
            names.insert(name(&leaf.ident));
        }
        syn::UseTree::Rename(alias) => {
            names.insert(name(&alias.rename));
        }
        syn::UseTree::Glob(_) => {}
    }
}

fn path_sep(a: &proc_macro2::Punct, b: &proc_macro2::Punct) -> bool {
    a.as_char() == ':' && b.as_char() == ':' && a.spacing() == Spacing::Joint
}

fn possible_module_attribute(
    prefix: &[TokenTree],
    group: &proc_macro2::Group,
    tail: &[TokenTree],
) -> bool {
    if group.delimiter() != proc_macro2::Delimiter::Bracket
        || !matches!(prefix.last(), Some(TokenTree::Punct(hash)) if hash.as_char() == '#')
        || !matches!(group.stream().into_iter().next(), Some(TokenTree::Punct(dollar)) if dollar.as_char() == '$')
    {
        return false;
    }
    match tail {
        [TokenTree::Ident(kw), ..] if kw == "mod" => true,
        [TokenTree::Ident(vis), TokenTree::Ident(kw), ..]
        | [
            TokenTree::Ident(vis),
            TokenTree::Group(_),
            TokenTree::Ident(kw),
            ..,
        ] => vis == "pub" && kw == "mod",
        _ => false,
    }
}

fn declared_ending_group(header: &[TokenTree], delimiter: proc_macro2::Delimiter) -> bool {
    delimiter == proc_macro2::Delimiter::Parenthesis
        && matches!(header, [.., TokenTree::Ident(owner), TokenTree::Punct(a), TokenTree::Punct(b), TokenTree::Ident(item)]
            if owner.unraw() == "Expect" && path_sep(a, b) && item.unraw() == "Violation")
}

fn qualified_self_prefix(prefix: &[TokenTree]) -> bool {
    let Some(open) = prefix
        .iter()
        .rposition(|token| matches!(token, TokenTree::Punct(p) if p.as_char() == '<'))
    else {
        return false;
    };
    let previous = &prefix[..open];
    let starts_operand = match previous {
        [
            ..,
            TokenTree::Ident(keyword),
            TokenTree::Punct(quote),
            TokenTree::Ident(_),
        ] if keyword == "break" && quote.as_char() == '\'' && quote.spacing() == Spacing::Joint => {
            true
        }
        [.., TokenTree::Ident(keyword)] => matches!(
            keyword.to_string().as_str(),
            "return" | "break" | "yield" | "match" | "if" | "while" | "in"
        ),
        [.., TokenTree::Group(_)] => false,
        [.., TokenTree::Punct(a), TokenTree::Punct(b)] if path_sep(a, b) => false,
        _ => true,
    };
    if !starts_operand {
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
) -> bool {
    if word == "Violation" {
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
