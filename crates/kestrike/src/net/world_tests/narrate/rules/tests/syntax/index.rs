//! Each rule expression resolves against the bindings in scope at that use.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::Ordering::Relaxed;

use proc_macro2::{Spacing, Span, TokenStream, TokenTree};
use syn::ext::IdentExt;
use syn::parse::Parser;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::{
    Attribute, Block, Expr, FnArg, Ident, Item, Lit, Member, Pat, Signature, Stmt, Visibility,
};

use super::{
    Arc, Bound, Call, Event, File, Function, Owner, Site, Value, config, config::Attributes,
    modules,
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

enum Binding {
    Rule(Arc<Bound>, bool),
    Callable(usize, bool),
    /// The index identifies the candidate local callable.
    Undetermined(usize),
}

impl Binding {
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
}

struct Index {
    file: File,
    owner: usize,
    function: Option<usize>,
    scopes: Vec<BTreeMap<String, Binding>>,
    block_functions: BTreeMap<usize, usize>,
    /// The inline modules that enclose the visited node, outermost first.
    /// Each entry pairs the module's declaration part with the identity
    /// that `inline_name` joins.
    inline: Vec<(modules::Part, String)>,
    history_ending: bool,
    is_failure_impl: bool,
    /// Whether the visited items stand in the item list of a trait or of a
    /// trait impl. The scan treats a method in either list as potentially
    /// reachable from outside the scanned sources.
    is_trait_impl: bool,
    /// The names of the macros whose parsed inputs enclose the visited
    /// node, outermost first.
    macro_names: Vec<String>,
}

pub(super) fn parse(path: &str, text: &str) -> File {
    let mut index = Index {
        file: File {
            path: path.to_owned(),
            found: Vec::new(),
            owners: vec![Owner::default()],
            functions: Vec::new(),
            modules: Vec::new(),
        },
        owner: 0,
        function: None,
        scopes: Vec::new(),
        block_functions: BTreeMap::new(),
        inline: Vec::new(),
        history_ending: false,
        is_failure_impl: false,
        is_trait_impl: false,
        macro_names: Vec::new(),
    };
    match syn::parse_file(text) {
        Ok(file) if index.active(&file.attrs) => index.visit_file(&file),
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

/// A `use` alias for `self`, `crate` or `super` binds only in the type
/// namespace.
fn module_keyword(ident: &Ident) -> bool {
    ident == "self" || ident == "crate" || ident == "super"
}

fn rule_renames<'a>(tree: &'a syn::UseTree, out: &mut Vec<&'a Ident>) {
    use syn::UseTree;
    match tree {
        UseTree::Path(path) => rule_renames(&path.tree, out),
        UseTree::Group(group) => {
            for tree in &group.items {
                rule_renames(tree, out);
            }
        }
        UseTree::Rename(alias)
            if !module_keyword(&alias.ident)
                && name(&alias.ident) != name(&alias.rename)
                && rule_name(&name(&alias.rename)) =>
        {
            out.push(&alias.rename);
        }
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
            .map(|(_, identity)| format!("{identity}/"))
            .collect()
    }

    fn site(&self, span: Span) -> Site {
        Site {
            place: span.into(),
            owner: self.owner,
            inline: self.inline_name(),
        }
    }

    fn push(&mut self, span: Span, event: Event) {
        self.file.found.push((self.site(span), event));
    }

    fn error(&mut self, span: Span, message: impl Into<String>) {
        self.push(span, Event::Error(message.into()));
    }

    fn active(&mut self, attrs: &[Attribute]) -> bool {
        match Attributes::read(attrs) {
            Ok(attrs) => attrs.active,
            Err(err) => {
                self.error(err.span(), err.to_string());
                false
            }
        }
    }

    fn lookup(&self, name: &str) -> Option<&Binding> {
        self.scopes.iter().rev().find_map(|scope| scope.get(name))
    }

    fn register(&mut self, sig: &Signature, visible: bool) -> usize {
        let id = self.file.functions.len();
        let site = self.site(sig.ident.span());
        self.file.functions.push(Function {
            name: name(&sig.ident),
            site,
            visible,
            method: sig.receiver().is_some(),
            arity: sig
                .inputs
                .iter()
                .filter(|input| matches!(input, FnArg::Typed(_)))
                .count(),
            local: !self.scopes.is_empty(),
            changed: false,
            returns: Vec::new(),
        });
        id
    }

    fn function(&mut self, sig: &Signature, body: &Block, visible: bool, associated: bool) {
        let local_impl = associated && !self.scopes.is_empty();
        let quoted = !self.macro_names.is_empty() && !self.scopes.is_empty();
        let trait_impl = std::mem::replace(&mut self.is_trait_impl, false);
        let id = self
            .block_functions
            .remove(&sig.ident.span().byte_range().start)
            .unwrap_or_else(|| self.register(sig, visible));
        let previous = self.function.replace(id);
        let items = self
            .scopes
            .iter()
            .flatten()
            .filter_map(|(name, binding)| match binding {
                Binding::Callable(id, true) => Some((name.clone(), Binding::Callable(*id, true))),
                Binding::Undetermined(id) => Some((name.clone(), Binding::Undetermined(*id))),
                Binding::Rule(bound, true) => {
                    Some((name.clone(), Binding::Rule(Arc::clone(bound), true)))
                }
                _ => None,
            })
            .collect();
        let scopes = std::mem::replace(&mut self.scopes, vec![items]);
        self.visit_signature(sig);
        let mut inputs = sig.inputs.iter();
        if sig.receiver().is_some() {
            inputs.next();
        }
        for (arg, input) in inputs.enumerate() {
            if let FnArg::Typed(input) = input {
                self.bind_pattern(&input.pat, |_, projection| match projection {
                    Some([]) if quoted => Value::Unknown("opaque block helper binding"),
                    Some([]) if local_impl => {
                        Value::Unknown("local impl helper calls are unresolved")
                    }
                    Some([]) => Value::Parameter(id, arg),
                    _ => Value::Unknown("unsupported parameter pattern"),
                });
            }
        }
        self.visit_block(body);
        self.scopes = scopes;
        self.function = previous;
        self.is_trait_impl = trait_impl;
    }

    fn named_closure(&mut self, ident: &Ident, closure: &syn::ExprClosure) -> usize {
        let id = self.file.functions.len();
        self.file.functions.push(Function {
            name: name(ident),
            site: self.site(ident.span()),
            visible: false,
            method: false,
            arity: closure.inputs.len(),
            local: true,
            changed: false,
            returns: Vec::new(),
        });
        self.closure(closure, Some(id));
        id
    }

    fn closure(&mut self, closure: &syn::ExprClosure, id: Option<usize>) {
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
        self.scopes.push(BTreeMap::new());
        for (index, pat) in closure.inputs.iter().enumerate() {
            self.bind_pattern(pat, |ident, projection| match (id, projection) {
                (Some(id), Some([])) => Value::Parameter(id, index),
                (None, _) => Value::Unbound(name(ident), previous),
                _ => Value::Unknown("unsupported closure parameter"),
            });
        }
        self.visit_expr(&closure.body);
        self.scopes.pop();
        self.function = previous;
    }

    fn visit_owned_item(&mut self, item: &Item) {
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
            self.owner = self.file.owners.len();
            self.file.owners.push(Owner {
                candidate: Some(name(candidate)),
                ..Owner::default()
            });
        }
        self.visit_item(item);
        self.owner = previous;
    }

    fn constant(&mut self, ident: &Ident, expr: &Expr, ty: &syn::Type, local: bool) {
        // The macro decides what its input expands to, so a header there
        // counts as a possible declaration of the constant.
        if !self.macro_names.is_empty() {
            return self.quoted(ident);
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
            },
        );
    }
}

impl<'ast> Visit<'ast> for Index {
    fn visit_file(&mut self, file: &'ast syn::File) {
        for attr in &file.attrs {
            self.visit_attribute(attr);
        }
        for item in &file.items {
            self.visit_owned_item(item);
        }
    }

    fn visit_item(&mut self, item: &'ast Item) {
        if self.active(item_attrs(item)) {
            if let Item::Verbatim(tokens) = item {
                self.opaque(item.span(), "unparsed item", tokens);
            } else {
                visit::visit_item(self, item);
            }
        }
    }

    fn visit_expr(&mut self, expr: &'ast Expr) {
        if self.active(expr_attrs(expr)) {
            match expr {
                Expr::Assign(assign) => self.mark_written(&assign.left),
                Expr::Binary(binary) if compound_write(&binary.op) => {
                    self.mark_place_written(&binary.left)
                }
                Expr::Reference(reference) if reference.mutability.is_some() => {
                    self.mark_place_written(&reference.expr)
                }
                _ => {}
            }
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
        };
        if let Some((_, items)) = &item.content {
            // The identifier's starting byte offset distinguishes the
            // same-named modules of a file's blocks.
            let identity = if self.scopes.is_empty() {
                part.name.clone()
            } else {
                format!("{}@{}", part.name, item.ident.span().byte_range().start)
            };
            self.inline.push((part, identity));
            let scopes = std::mem::take(&mut self.scopes);
            let trait_impl = std::mem::replace(&mut self.is_trait_impl, false);
            for item in items {
                self.visit_owned_item(item);
            }
            self.is_trait_impl = trait_impl;
            self.scopes = scopes;
            self.inline.pop();
        } else {
            let label = format!("{}{}/", self.inline_name(), part.name);
            self.file.modules.push(modules::Declaration {
                inline: self.inline.iter().map(|(part, _)| part.clone()).collect(),
                external: part,
                label,
                place: item.ident.span().into(),
            });
        }
    }

    fn visit_item_fn(&mut self, item: &'ast syn::ItemFn) {
        for attr in &item.attrs {
            self.visit_attribute(attr);
        }
        self.function(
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
                &item.sig,
                &item.block,
                self.is_trait_impl || !matches!(item.vis, Visibility::Inherited),
                true,
            );
        }
    }

    fn visit_trait_item_fn(&mut self, item: &'ast syn::TraitItemFn) {
        if self.active(&item.attrs)
            && let Some(body) = &item.default
        {
            for attr in &item.attrs {
                self.visit_attribute(attr);
            }
            self.function(&item.sig, body, true, false);
        }
    }

    fn visit_item_impl(&mut self, item: &'ast syn::ItemImpl) {
        let previous_trait = std::mem::replace(&mut self.is_trait_impl, item.trait_.is_some());
        let previous = self.is_failure_impl;
        self.is_failure_impl = matches!(&*item.self_ty, syn::Type::Path(ty) if ty.path.segments.last().is_some_and(|seg| seg.ident.unraw() == "Failure"));
        visit::visit_item_impl(self, item);
        self.is_failure_impl = previous;
        self.is_trait_impl = previous_trait;
    }

    fn visit_item_trait(&mut self, item: &'ast syn::ItemTrait) {
        let previous = std::mem::replace(&mut self.is_trait_impl, true);
        visit::visit_item_trait(self, item);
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
            for ident in self.foreign_statics(item) {
                if quoted {
                    self.quoted(ident);
                } else {
                    self.unavailable(ident);
                }
            }
        }
        visit::visit_item_foreign_mod(self, item);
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

    fn visit_item_type(&mut self, item: &'ast syn::ItemType) {
        if matches!(&*item.ty, syn::Type::Path(ty) if ty.path.segments.last().is_some_and(|seg| seg.ident.unraw() == "Failure"))
        {
            self.error(item.span(), "renames Failure or imports its variants");
        }
        visit::visit_item_type(self, item);
    }

    fn visit_item_use(&mut self, item: &'ast syn::ItemUse) {
        let quoted = !self.macro_names.is_empty();
        if quoted || self.scopes.is_empty() {
            let mut renames = Vec::new();
            rule_renames(&item.tree, &mut renames);
            for ident in renames {
                if quoted {
                    self.quoted(ident);
                } else {
                    self.unavailable(ident);
                }
            }
        }
        self.import(&item.tree, &mut Vec::new());
        visit::visit_item_use(self, item);
    }

    fn visit_expr_path(&mut self, expr: &'ast syn::ExprPath) {
        let parts = path_names(&expr.path);
        if self.failure_path(&expr.path) {
            self.error(expr.span(), "Failure::Violation not called");
        }
        if !self.history_ending
            && let Some(word) = parts.last()
        {
            self.push(expr.span(), Event::HistoryName(word.clone()));
        }
        if parts.len() != 1 || self.lookup(&parts[0]).is_none() {
            self.push(expr.span(), Event::Reference(parts, None));
        } else if let Some(Binding::Callable(id, _) | Binding::Undetermined(id)) =
            self.lookup(&parts[0])
        {
            self.push(expr.span(), Event::Reference(parts, Some(*id)));
        }
        visit::visit_expr_path(self, expr);
    }

    fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
        for attr in &call.attrs {
            self.visit_attribute(attr);
        }
        let saved = self.history_ending;
        if let Expr::Path(callee) = peel(&call.func) {
            if self.failure_path(&callee.path) {
                if call.args.len() == 2 {
                    let value = self.value(&call.args[1], &[]);
                    self.push(callee.span(), Event::Sink(value));
                } else {
                    self.error(callee.span(), "a violation without two arguments");
                }
            } else if ends(&callee.path, "Expect", "Violation") {
                self.history_ending = true;
            } else {
                let path = path_names(&callee.path);
                let binding = if path.len() == 1 {
                    self.lookup(&path[0])
                } else {
                    None
                };
                let (local, undetermined) = match binding {
                    Some(Binding::Callable(id, _)) => (Some(*id), false),
                    Some(Binding::Undetermined(id)) => (Some(*id), true),
                    _ => (None, false),
                };
                let generic = callee.qself.is_some()
                    || callee
                        .path
                        .segments
                        .iter()
                        .any(|seg| !seg.arguments.is_empty());
                let shadowed = binding.is_some() && local.is_none();
                if path.last().is_some_and(|last| last == "Some") {
                    self.return_value(callee.span(), &call.args);
                }
                let args = call.args.iter().map(|arg| self.value(arg, &[])).collect();
                self.push(
                    callee.span(),
                    Event::Call(Call {
                        path,
                        args,
                        generic,
                        method: false,
                        local,
                        shadowed,
                        undetermined,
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
        if method == "then_some" {
            self.return_value(call.method.span(), &call.args);
        }
        let args = call.args.iter().map(|arg| self.value(arg, &[])).collect();
        self.push(
            call.method.span(),
            Event::Call(Call {
                path: vec![method],
                args,
                generic: call.turbofish.is_some(),
                method: true,
                local: None,
                shadowed: false,
                undetermined: false,
            }),
        );
        visit::visit_expr_method_call(self, call);
    }

    fn visit_expr_struct(&mut self, expr: &'ast syn::ExprStruct) {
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
        self.scopes.push(BTreeMap::new());
        let trait_items = std::mem::replace(&mut self.is_trait_impl, false);
        for stmt in &block.stmts {
            if let Stmt::Item(Item::Const(item)) = stmt
                && self.active(&item.attrs)
            {
                let value = if self.macro_names.is_empty() {
                    literal(&item.expr).map_or(
                        Value::Unknown("unsupported local constant initializer"),
                        Value::Text,
                    )
                } else {
                    Value::Unknown("a macro's input declares the rule constant")
                };
                self.bind(&item.ident, Binding::item(value));
            } else if let Stmt::Item(Item::Static(item)) = stmt
                && self.active(&item.attrs)
            {
                self.unavailable(&item.ident);
            } else if let Stmt::Item(Item::ForeignMod(item)) = stmt
                && self.active(&item.attrs)
            {
                for ident in self.foreign_statics(item) {
                    self.unavailable(ident);
                }
            } else if let Stmt::Item(Item::Use(item)) = stmt
                && self.active(&item.attrs)
            {
                self.block_imports(&item.tree);
            } else if let Stmt::Item(Item::Fn(item)) = stmt
                && self.active(&item.attrs)
            {
                let id = self.register(&item.sig, !matches!(item.vis, Visibility::Inherited));
                let offset = item.sig.ident.span().byte_range().start;
                self.block_functions.insert(offset, id);
                self.bind(&item.sig.ident, Binding::Callable(id, true));
            }
        }
        for stmt in &block.stmts {
            self.visit_stmt(stmt);
        }
        self.is_trait_impl = trait_items;
        self.scopes.pop();
    }

    fn visit_local(&mut self, local: &'ast syn::Local) {
        if !self.active(&local.attrs) {
            return;
        }
        for attr in &local.attrs {
            self.visit_attribute(attr);
        }
        self.visit_pat(&local.pat);
        if let Some(init) = &local.init {
            if let Expr::Closure(closure) = peel(&init.expr)
                && let Some(ident) = single_name(&local.pat)
                && self.active(&closure.attrs)
            {
                let id = self.named_closure(ident, closure);
                self.bind(ident, Binding::Callable(id, false));
                return;
            }
            self.visit_expr(&init.expr);
            if let Some((_, diverge)) = &init.diverge {
                self.visit_expr(diverge);
            }
            self.bind_expr(&local.pat, &init.expr);
        } else {
            self.mask(&local.pat);
        }
    }

    fn visit_arm(&mut self, arm: &'ast syn::Arm) {
        if self.active(&arm.attrs) {
            self.scopes.push(BTreeMap::new());
            self.mask(&arm.pat);
            visit::visit_arm(self, arm);
            self.scopes.pop();
        }
    }

    fn visit_expr_if(&mut self, node: &'ast syn::ExprIf) {
        for attr in &node.attrs {
            self.visit_attribute(attr);
        }
        self.scopes.push(BTreeMap::new());
        self.condition(&node.cond);
        self.visit_block(&node.then_branch);
        self.scopes.pop();
        if let Some((_, other)) = &node.else_branch {
            self.visit_expr(other);
        }
    }

    fn visit_expr_while(&mut self, node: &'ast syn::ExprWhile) {
        self.scopes.push(BTreeMap::new());
        self.condition(&node.cond);
        self.visit_block(&node.body);
        self.scopes.pop();
    }

    fn visit_expr_for_loop(&mut self, node: &'ast syn::ExprForLoop) {
        self.visit_expr(&node.expr);
        self.scopes.push(BTreeMap::new());
        self.mask(&node.pat);
        self.visit_pat(&node.pat);
        self.visit_block(&node.body);
        self.scopes.pop();
    }

    fn visit_expr_closure(&mut self, closure: &'ast syn::ExprClosure) {
        self.closure(closure, None);
    }

    fn visit_stmt_macro(&mut self, node: &'ast syn::StmtMacro) {
        if self.active(&node.attrs) {
            visit::visit_stmt_macro(self, node);
        }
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
        use syn::Meta;
        if ["cfg", "cfg_attr", "path", "test"]
            .iter()
            .any(|name| config::key(attr.path(), name))
        {
            return;
        }
        match &attr.meta {
            Meta::List(list) => self.opaque(
                attr.span(),
                &format!("attribute {}", path_names(&list.path).join("::")),
                &list.tokens,
            ),
            Meta::NameValue(value) if let Expr::Macro(expr) = &value.value => {
                self.opaque(
                    expr.span(),
                    &path_names(&expr.mac.path).join("::"),
                    &expr.mac.tokens,
                );
            }
            _ => {}
        }
    }

    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        let path = path_names(&mac.path).join("::");
        if mac.tokens.is_empty() {
            return;
        }
        if self.macro_names.len() < 32
            && !mac.path.is_ident("stringify")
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
            self.macro_names.push(path);
            for item in &items {
                self.visit_item(item);
            }
            self.macro_names.pop();
        } else {
            self.opaque(mac.path.span(), &path, &mac.tokens);
        }
    }
}

impl Index {
    fn failure_path(&self, path: &syn::Path) -> bool {
        ends(path, "Failure", "Violation")
            || self.is_failure_impl && ends(path, "Self", "Violation")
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
        let event = Event::Opaque {
            name: self.macro_names.last().cloned().unwrap_or_default(),
            words: BTreeSet::new(),
            constants: BTreeSet::from([name(ident)]),
            sink: false,
        };
        self.push(ident.span(), event);
    }

    fn foreign_statics<'a>(&mut self, item: &'a syn::ItemForeignMod) -> Vec<&'a Ident> {
        let mut statics = Vec::new();
        for foreign in &item.items {
            if let syn::ForeignItem::Static(foreign) = foreign
                && self.active(&foreign.attrs)
            {
                statics.push(&foreign.ident);
            }
        }
        statics
    }

    fn block_imports(&mut self, tree: &syn::UseTree) {
        use syn::UseTree;
        match tree {
            UseTree::Path(path) => self.block_imports(&path.tree),
            UseTree::Group(group) => {
                for tree in &group.items {
                    self.block_imports(tree);
                }
            }
            UseTree::Rename(alias)
                if !module_keyword(&alias.ident)
                    && alias.rename != "_"
                    && (name(&alias.ident) != name(&alias.rename)
                        || self.hides_binding(&alias.rename)) =>
            {
                self.block_import(&alias.rename)
            }
            UseTree::Name(leaf)
                if !module_keyword(&leaf.ident) && self.hides_binding(&leaf.ident) =>
            {
                self.block_import(&leaf.ident)
            }
            _ => {}
        }
    }

    /// A block function keeps its name beside an import of that name in the
    /// same block, since a value import there fails to compile (E0255). A
    /// callable of an enclosing scope stays the name's candidate, since an
    /// import confined to other namespaces preserves the callable's value
    /// binding.
    fn block_import(&mut self, ident: &Ident) {
        let key = name(ident);
        if matches!(
            self.scopes.last().and_then(|scope| scope.get(&key)),
            Some(Binding::Callable(..))
        ) {
            return;
        }
        match self.lookup(&key) {
            Some(Binding::Callable(id, _) | Binding::Undetermined(id)) => {
                let id = *id;
                self.bind(ident, Binding::Undetermined(id));
            }
            _ => self.unavailable(ident),
        }
    }

    fn hides_binding(&self, ident: &Ident) -> bool {
        rule_name(&name(ident)) || self.lookup(&name(ident)).is_some()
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
                let local = match self.lookup(&original) {
                    Some(Binding::Callable(id, true)) if prefix.is_empty() => Some(*id),
                    _ => None,
                };
                let mut path = prefix.clone();
                path.push(original.clone());
                let uses_recorded = original == name(&alias.rename)
                    && !self.scopes.is_empty()
                    && self.lookup(&original).is_none();
                if !uses_recorded {
                    self.push(alias.span(), Event::Reference(path, local));
                }
                if !self.history_ending {
                    self.push(alias.span(), Event::HistoryName(original));
                }
                alias.ident.unraw() == "Failure"
            }
            UseTree::Name(leaf) => {
                if leaf.ident == "self" {
                    return;
                }
                false
            }
            UseTree::Glob(_) => false,
        };
        if rename || prefix.iter().any(|segment| segment == "Failure") {
            self.error(tree.span(), "renames Failure or imports its variants");
        }
    }

    fn return_value(
        &mut self,
        span: Span,
        args: &syn::punctuated::Punctuated<Expr, syn::Token![,]>,
    ) {
        if let Some(id) = self.function
            && args.len() == 1
        {
            let site = self.site(span);
            let value = self.value(&args[0], &[]);
            self.file.functions[id].returns.push((site, value));
        }
    }

    /// A mutable borrow, `&mut` or a `ref mut` binding, and a compound
    /// assignment are possible writes to the place each names: a path, or a
    /// dereference, field or index of a place.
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
                Some(Binding::Callable(_, true) | Binding::Undetermined(_)) | None => {}
            },
            Expr::Tuple(tuple) => {
                for part in &tuple.elems {
                    self.mark_written(part);
                }
            }
            Expr::Array(array) => {
                for part in &array.elems {
                    self.mark_written(part);
                }
            }
            Expr::Struct(node) => {
                for field in &node.fields {
                    self.mark_written(&field.expr);
                }
            }
            Expr::Unary(node) if matches!(node.op, syn::UnOp::Deref(_)) => {
                self.mark_written(&node.expr)
            }
            _ => {}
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
        let mut words = BTreeSet::new();
        let mut constants = BTreeSet::new();
        let mut groups = vec![stream.clone()];
        let mut sink = false;
        while let Some(group) = groups.pop() {
            let tokens: Vec<_> = group.into_iter().collect();
            for (index, token) in tokens.iter().enumerate() {
                match token {
                    TokenTree::Group(group) => groups.push(group.stream()),
                    TokenTree::Ident(word) => {
                        let word = name(word);
                        let tail = &tokens[index + 1..];
                        sink |= opaque_sink(&word, tail);
                        self.word(word.clone());
                        words.insert(word);
                    }
                    TokenTree::Literal(token) => {
                        if let Ok(lit) =
                            syn::parse2::<Lit>(TokenStream::from(TokenTree::Literal(token.clone())))
                        {
                            self.literal_words(&lit);
                        }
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
                let header = match &tokens[index + 1..] {
                    [TokenTree::Ident(word), rest @ ..] if keyword == "static" && word == "mut" => {
                        rest
                    }
                    rest if keyword == "const" || keyword == "static" => rest,
                    _ => continue,
                };
                // A path separator joins its two colons. A header's colon
                // stands alone ahead of a type that opens with `::`, as in
                // `NAME: ::path`.
                if let [TokenTree::Ident(ident), TokenTree::Punct(colon), rest @ ..] = header
                    && colon.as_char() == ':'
                    && !(colon.spacing() == Spacing::Joint
                        && matches!(rest.first(), Some(TokenTree::Punct(next)) if next.as_char() == ':'))
                {
                    constants.insert(name(ident));
                }
            }
        }
        self.push(
            span,
            Event::Opaque {
                name: origin.to_owned(),
                words,
                constants,
                sink,
            },
        );
    }
}

fn opaque_sink(word: &str, tail: &[TokenTree]) -> bool {
    if word == "Violation" {
        return matches!(tail, [TokenTree::Group(group), ..] if group.delimiter() == proc_macro2::Delimiter::Brace && group.stream().into_iter().any(|token| matches!(token, TokenTree::Ident(ident) if ident.unraw() == "rule")));
    }
    if !matches!(word, "Failure" | "Expect") {
        return false;
    }
    match tail {
        [TokenTree::Ident(ident), ..] => word == "Failure" && ident == "as",
        [TokenTree::Punct(first), TokenTree::Punct(second), next, ..]
            if first.as_char() == ':' && second.as_char() == ':' =>
        {
            match next {
                TokenTree::Ident(ident) => ident.unraw() == "Violation",
                TokenTree::Punct(punct) => word == "Failure" && punct.as_char() == '*',
                TokenTree::Group(group) => {
                    word == "Failure" && group.delimiter() == proc_macro2::Delimiter::Brace
                }
                _ => false,
            }
        }
        _ => false,
    }
}
