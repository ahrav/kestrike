//! `Index::value` resolves rule expressions against the bindings that patterns put in scope.
//!
//! A pattern binding shadows any enclosing binding with the same name during scope lookup.
//!
//! Initializers read the enclosing bindings before their patterns enter scope.

use super::*;

pub(super) fn peel(mut expr: &Expr) -> &Expr {
    loop {
        expr = match expr {
            Expr::Paren(paren) => &paren.expr,
            Expr::Group(group) => &group.expr,
            _ => return expr,
        };
    }
}

pub(super) fn single_name(pat: &Pat) -> Option<&syn::PatIdent> {
    match pat {
        // A subpattern can bind names of its own, a macro's among them.
        Pat::Ident(pat)
            if pat
                .subpat
                .as_ref()
                .is_none_or(|(_, sub)| matches!(**sub, Pat::Wild(_))) =>
        {
            Some(pat)
        }
        Pat::Paren(pat) => single_name(&pat.pat),
        Pat::Type(pat) => single_name(&pat.pat),
        _ => None,
    }
}

pub(super) fn borrows_mut(pat: &Pat) -> bool {
    struct Found(bool);
    impl<'ast> Visit<'ast> for Found {
        fn visit_pat_ident(&mut self, pat: &'ast syn::PatIdent) {
            self.0 |= pat.by_ref.is_some() && pat.mutability.is_some();
            visit::visit_pat_ident(self, pat);
        }
    }
    let mut found = Found(false);
    found.visit_pat(pat);
    found.0
}

type Slot = (usize, Option<usize>);

fn binder(
    ident: &Ident,
    function: Option<usize>,
    words: Option<Arc<BTreeSet<String>>>,
    constants: &BTreeSet<String>,
) -> Value {
    if constants.contains(&name(ident)) {
        Value::Unknown("a pattern can match a constant of the name")
    } else {
        Value::Unbound(name(ident), function, words)
    }
}

struct Names<'a, F> {
    bind: &'a mut F,
    projection: Option<Vec<Slot>>,
    /// Each identifier of a macro pattern's tokens. The expansion decides
    /// which of them the pattern binds.
    possible: Vec<Ident>,
}

impl<'ast, F: FnMut(&syn::PatIdent, Option<&[Slot]>)> Visit<'ast> for Names<'_, F> {
    fn visit_pat(&mut self, pat: &'ast Pat) {
        if Attributes::read(pat_attrs(pat)).is_ok_and(|attrs| !attrs.active) {
            return;
        }
        match pat {
            Pat::Ident(pat) => {
                (self.bind)(pat, self.projection.as_deref());
                if let Some((_, nested)) = &pat.subpat {
                    self.visit_pat(nested);
                }
            }
            Pat::Tuple(pat) => {
                let parts: Vec<_> = pat
                    .elems
                    .iter()
                    .filter(|pat| {
                        !Attributes::read(pat_attrs(pat)).is_ok_and(|attrs| !attrs.active)
                    })
                    .collect();
                let unknown_from = parts.iter().position(|pat| {
                    matches!(pat, Pat::Rest(_))
                        || Attributes::read(pat_attrs(pat)).is_ok_and(|attrs| attrs.conditional)
                });
                let width = unknown_from.is_none().then_some(parts.len());
                for (index, pat) in parts.into_iter().enumerate() {
                    if unknown_from.is_some_and(|first| index >= first) {
                        let saved = self.projection.take();
                        self.visit_pat(pat);
                        self.projection = saved;
                        continue;
                    }
                    if let Some(parts) = &mut self.projection {
                        parts.push((index, width));
                    }
                    self.visit_pat(pat);
                    if let Some(parts) = &mut self.projection {
                        parts.pop();
                    }
                }
            }
            Pat::Paren(pat) => self.visit_pat(&pat.pat),
            Pat::Type(pat) => self.visit_pat(&pat.pat),
            Pat::Macro(pat) => {
                let mut groups = vec![pat.mac.tokens.clone()];
                while let Some(group) = groups.pop() {
                    for token in group {
                        match token {
                            TokenTree::Group(group) => groups.push(group.stream()),
                            TokenTree::Ident(ident) => self.possible.push(ident),
                            _ => {}
                        }
                    }
                }
            }
            pat => {
                let saved = self.projection.take();
                visit::visit_pat(self, pat);
                self.projection = saved;
            }
        }
    }

    fn visit_field_pat(&mut self, field: &'ast syn::FieldPat) {
        if !disabled(&field.attrs) {
            visit::visit_field_pat(self, field);
        }
    }
}

impl Index {
    pub(super) fn bind(&mut self, ident: &Ident, binding: Binding) {
        let key = name(ident);
        let item = matches!(
            binding,
            Binding::Callable(_, Callee::Item)
                | Binding::Rule(_, true)
                | Binding::Undetermined(_, Hiding::Import | Hiding::MacroInput | Hiding::Gated)
        );
        // An incoming `Binding::Undetermined(..)` or `Binding::Rule(_, true)`
        // can leave a call to the outer conditional function possible, so the
        // conditional function's binding stands, and `Scope::qualifiers`
        // holds the name where the incoming binding can stand for a module.
        let (binding, qualifier) = match (self.lookup(&key), binding) {
            (
                Some(&Binding::Undetermined(outer, Hiding::ConditionalItem)),
                incoming @ (Binding::Undetermined(..) | Binding::Rule(_, true)),
            ) => (
                Binding::Undetermined(outer, Hiding::ConditionalItem),
                incoming.rebinds_module(),
            ),
            (_, binding) => (binding, false),
        };
        if let Some(scope) = self.scopes.last_mut() {
            if qualifier {
                scope.qualifiers.insert(key.clone());
            }
            scope.words.remove(&key);
            let names = if item {
                &mut scope.items
            } else {
                &mut scope.locals
            };
            names.insert(key, binding);
        }
    }

    pub(super) fn bind_pattern(
        &mut self,
        pat: &Pat,
        mut value: impl FnMut(&Ident, Option<&[Slot]>) -> Value,
    ) {
        let possible = {
            let mut names = Names {
                bind: &mut |pat: &syn::PatIdent, projection: Option<&[Slot]>| {
                    let value = value(&pat.ident, projection);
                    self.bind(&pat.ident, Binding::rule(value, pat.mutability.is_some()))
                },
                projection: Some(Vec::new()),
                possible: Vec::new(),
            };
            names.visit_pat(pat);
            names.possible
        };
        self.bind_possible(possible);
    }

    /// A macro pattern's name may refer to the pattern's binding or to an
    /// outer callable. Reading the name as a rule yields `Value::Unknown`,
    /// and `Binding::Undetermined` preserves the outer callable's index
    /// when one is bound.
    fn bind_possible(&mut self, names: Vec<Ident>) {
        for ident in names {
            let outer = match self.lookup(&name(&ident)) {
                Some(Binding::Callable(id, _)) => Some(*id),
                Some(Binding::Undetermined(id, _)) => *id,
                _ => None,
            };
            self.bind(&ident, Binding::Undetermined(outer, Hiding::MacroPattern));
        }
    }

    /// Binds each name of an `if let` or `while let` pattern as an
    /// unresolved rule that carries the words its scrutinee can read, which
    /// a forwarding entry's producer check reads.
    fn bind_binder(&mut self, pat: &Pat, scrutinee: &Expr) {
        let mut words = expr_words(scrutinee);
        let named: Vec<String> = words.iter().cloned().collect();
        for word in named {
            if let Some(more) = self.let_words(&word) {
                words.extend(more.iter().cloned());
            }
        }
        let words = Arc::new(words);
        let function = self.function;
        let constants = self.matched(pat);
        self.bind_pattern(pat, |ident, _| {
            binder(ident, function, Some(Arc::clone(&words)), &constants)
        });
    }

    pub(super) fn mask(&mut self, pat: &Pat) {
        self.masked(pat, &BTreeSet::new());
    }

    pub(super) fn mask_refutable(&mut self, pat: &Pat) {
        let constants = self.matched(pat);
        self.masked(pat, &constants);
    }

    fn masked(&mut self, pat: &Pat, constants: &BTreeSet<String>) {
        let function = self.function;
        self.bind_pattern(pat, |ident, _| binder(ident, function, None, constants));
    }

    /// A plain pattern identifier in `self.values` or a scope's `items` can
    /// denote a constant.
    fn matched(&self, pat: &Pat) -> BTreeSet<String> {
        struct Plain(Vec<String>);
        impl<'ast> Visit<'ast> for Plain {
            fn visit_pat_ident(&mut self, pat: &'ast syn::PatIdent) {
                if pat.by_ref.is_none() && pat.mutability.is_none() && pat.subpat.is_none() {
                    self.0.push(name(&pat.ident));
                }
                visit::visit_pat_ident(self, pat);
            }
        }
        let mut plain = Plain(Vec::new());
        plain.visit_pat(pat);
        let item = |key: &String| {
            self.scopes
                .iter()
                .any(|scope| scope.items.contains_key(key))
        };
        let known = plain.0.into_iter();
        known
            .filter(|key| self.values.contains(key) || item(key))
            .collect()
    }

    /// `refutable` marks a `let`-`else` pattern, where a plain name is a
    /// constant pattern when a constant of that name is in scope.
    pub(super) fn bind_expr(&mut self, pat: &Pat, expr: &Expr, conditional: bool, refutable: bool) {
        let mut found = Vec::new();
        let mut borrowed = false;
        let mut collect = |pat: &syn::PatIdent, path: Option<&[Slot]>| {
            borrowed |= pat.by_ref.is_some() && pat.mutability.is_some();
            let plain = pat.by_ref.is_none() && pat.mutability.is_none() && pat.subpat.is_none();
            let value = if conditional {
                Value::Unknown(CONDITIONAL)
            } else if refutable && plain {
                Value::Unknown("a let-else pattern can match a constant of the name")
            } else {
                path.map_or(Value::Unknown("unsupported binding pattern"), |path| {
                    self.value(expr, path)
                })
            };
            found.push((pat.ident.clone(), pat.mutability.is_some(), value));
        };
        let mut names = Names {
            bind: &mut collect,
            projection: Some(Vec::new()),
            possible: Vec::new(),
        };
        names.visit_pat(pat);
        let possible = names.possible;
        if borrowed {
            self.mark_place_written(expr);
        }
        for (ident, mutable, value) in found {
            if conditional {
                // The name holds this binding in some builds and the outer
                // one in the rest.
                let outer = self.outer_callable(&name(&ident));
                self.bind(&ident, Binding::Undetermined(outer, Hiding::Conditional));
            } else {
                self.bind(&ident, Binding::rule(value, mutable));
            }
        }
        self.bind_possible(possible);
    }

    /// Binds each name of an uninitialized `let` under an undecided `cfg`
    /// as undetermined: the name holds this binding in some builds and the
    /// outer binding in the rest.
    pub(super) fn bind_conditional(&mut self, pat: &Pat) {
        let mut found = Vec::new();
        let mut collect = |pat: &syn::PatIdent, _: Option<&[Slot]>| found.push(pat.ident.clone());
        let mut names = Names {
            bind: &mut collect,
            projection: Some(Vec::new()),
            possible: Vec::new(),
        };
        names.visit_pat(pat);
        let possible = names.possible;
        for ident in found {
            let outer = self.outer_callable(&name(&ident));
            self.bind(&ident, Binding::Undetermined(outer, Hiding::Conditional));
        }
        self.bind_possible(possible);
    }

    pub(super) fn outer_callable(&self, key: &str) -> Option<usize> {
        match self.lookup(key) {
            Some(Binding::Callable(id, _)) => Some(*id),
            Some(Binding::Undetermined(id, _)) => *id,
            _ => None,
        }
    }

    pub(super) fn condition(&mut self, expr: &Expr) {
        match expr {
            Expr::Binary(expr) if matches!(expr.op, syn::BinOp::And(_)) => {
                self.condition(&expr.left);
                self.condition(&expr.right);
            }
            Expr::Let(node) => {
                self.mark_place(expr);
                self.visit_expr(&node.expr);
                self.visit_pat(&node.pat);
                self.bind_binder(&node.pat, &node.expr);
            }
            _ => self.visit_expr(expr),
        }
    }

    pub(super) fn value(&mut self, expr: &Expr, indices: &[Slot]) -> Value {
        if !self.active(expr_attrs(expr)) {
            return Value::Unknown("rule expression is cfg-disabled");
        }
        match peel(expr) {
            Expr::If(expr) => {
                let Some((_, other)) = &expr.else_branch else {
                    return Value::Unknown("if rule expression has no else");
                };
                self.scopes.push(Scope::default());
                self.mask_condition(&expr.cond);
                let first = self.block_operand(&expr.then_branch, indices);
                self.scopes.pop();
                Value::Branches(vec![first, self.value(other, indices)].into())
            }
            Expr::Match(expr) => {
                let mut rules = Vec::new();
                for arm in &expr.arms {
                    if self.active(&arm.attrs) {
                        self.scopes.push(Scope::default());
                        self.bind_binder(&arm.pat, &expr.expr);
                        if let Some((_, guard)) = &arm.guard {
                            self.mask_condition(guard);
                        }
                        rules.push(self.value(&arm.body, indices));
                        self.scopes.pop();
                    }
                }
                if rules.is_empty() {
                    Value::Unknown("match binds no rule")
                } else {
                    Value::Branches(rules.into())
                }
            }
            Expr::Block(expr) if expr.label.is_some() => {
                Value::Unknown("unsupported labeled rule block")
            }
            Expr::Block(expr) => self.block_operand(&expr.block, indices),
            Expr::Return(_) | Expr::Continue(_) | Expr::Break(_) => Value::Diverges,
            Expr::Macro(expr) if self.diverges(&expr.mac) => Value::Diverges,
            Expr::Tuple(tuple) if !indices.is_empty() => {
                let (index, width) = indices[0];
                let elems = self.active_args(&tuple.elems);
                // A tuple rest pattern permits variable arity. An element under an
                // undetermined `cfg`, at the slot or ahead of it, decides which
                // element the slot binds.
                if width.is_none()
                    && elems
                        .values
                        .iter()
                        .take(index.saturating_add(1))
                        .any(|elem| conditional(expr_attrs(elem)))
                {
                    return Value::Unknown("conditional rule slot");
                }
                if !elems.stable(index) {
                    return Value::Unknown("conditional tuple rule slot");
                }
                if width.is_some_and(|width| !elems.contains_arity(width)) {
                    return Value::Unknown("rule tuple has the wrong arity");
                }
                elems
                    .values
                    .get(index)
                    .map_or(Value::Unknown("tuple arm binds no rule"), |elem| {
                        self.value(elem, &indices[1..])
                    })
            }
            _ if !indices.is_empty() => Value::Unknown("tuple pattern binds no rule"),
            Expr::Path(expr)
                if expr.qself.is_none()
                    && expr
                        .path
                        .segments
                        .iter()
                        .all(|seg| seg.arguments.is_empty()) =>
            {
                let parts = self.block_path(fact_path(&expr.path));
                let name = parts.last().expect("a parsed path has a segment");
                if expr.path.leading_colon.is_none()
                    && parts.len() == 1
                    && let Some(binding) = self.lookup(name)
                {
                    if self.glob_over_binding(name) {
                        return Value::Unknown("a block glob import can rebind the rule");
                    }
                    return match binding {
                        Binding::Rule(bound, _) => Value::Binding(Arc::clone(bound)),
                        Binding::Callable(..) => Value::Unknown("a callable is not a rule"),
                        Binding::Undetermined(_, Hiding::Import | Hiding::MacroInput) => {
                            Value::Unknown("unsupported named rule source")
                        }
                        Binding::Undetermined(_, Hiding::MacroPattern) => {
                            Value::Unknown("a macro pattern can bind the rule")
                        }
                        Binding::Undetermined(
                            _,
                            Hiding::Conditional | Hiding::ConditionalItem | Hiding::Gated,
                        ) => Value::Unknown(CONDITIONAL),
                        Binding::Undetermined(_, Hiding::Rebound) => Value::Unknown(QUALIFIER),
                    };
                }
                if self.rebound_path(&expr.path) {
                    return Value::Unknown(QUALIFIER);
                }
                if rule_name(name) {
                    Value::Constant(parts, expr.path.span().into())
                } else if parts.len() == 1
                    && self.scopes.iter().any(|scope| scope.handed.contains(name))
                {
                    Value::Unknown(MACRO_CONSTANT)
                } else {
                    Value::Unbound(name.clone(), self.function, None)
                }
            }
            expr => {
                literal(expr).map_or(Value::Unknown("unsupported rule expression"), Value::Text)
            }
        }
    }

    fn block_operand(&mut self, block: &Block, indices: &[Slot]) -> Value {
        let Some((last, preceding)) = block.stmts.split_last() else {
            return Value::Unknown("unsupported rule block");
        };
        let tail = match last {
            Stmt::Expr(value, None) => value,
            Stmt::Expr(value @ (Expr::Return(_) | Expr::Continue(_) | Expr::Break(_)), Some(_)) => {
                value
            }
            _ => return Value::Unknown("unsupported rule block"),
        };
        self.scopes.push(Scope::default());
        let value = if preceding.iter().all(|stmt| self.operand_prefix(stmt)) {
            self.value(tail, indices)
        } else {
            Value::Unknown("unsupported rule block")
        };
        self.scopes.pop();
        value
    }

    fn operand_prefix(&mut self, stmt: &Stmt) -> bool {
        match stmt {
            Stmt::Local(local) => {
                let Some(attrs) = self.checked_attrs(&local.attrs) else {
                    return true;
                };
                let Some(init) = &local.init else {
                    self.mask(&local.pat);
                    return true;
                };
                if init.diverge.is_some() || !self.pure_operand(&init.expr) {
                    return false;
                }
                self.bind_expr(&local.pat, &init.expr, attrs.conditional, false);
                true
            }
            Stmt::Expr(expr, _) if !self.active(expr_attrs(expr)) => true,
            Stmt::Item(item) if !self.active(item_attrs(item)) => true,
            Stmt::Macro(node) if !self.active(&node.attrs) => true,
            Stmt::Expr(Expr::Call(call), _) => {
                matches!(peel(&call.func), Expr::Path(path) if self.failure_path(&path.path, path.qself.as_ref()))
                    && self.pure_operands(&call.args)
            }
            _ => false,
        }
    }

    fn pure_operand(&mut self, expr: &Expr) -> bool {
        match peel(expr) {
            Expr::Lit(_) | Expr::Path(_) => true,
            Expr::Tuple(tuple) => self.pure_operands(&tuple.elems),
            _ => false,
        }
    }

    fn pure_operands(&mut self, args: &syn::punctuated::Punctuated<Expr, syn::Token![,]>) -> bool {
        for arg in self.active_args(args).values {
            if !self.pure_operand(arg) {
                return false;
            }
        }
        true
    }

    fn mask_condition(&mut self, expr: &Expr) {
        match expr {
            Expr::Let(expr) => self.mask_refutable(&expr.pat),
            Expr::Binary(expr) if matches!(expr.op, syn::BinOp::And(_)) => {
                self.mask_condition(&expr.left);
                self.mask_condition(&expr.right);
            }
            _ => {}
        }
    }
}
