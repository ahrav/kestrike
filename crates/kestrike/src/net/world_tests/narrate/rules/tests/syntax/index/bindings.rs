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
        Pat::Ident(pat) => Some(pat),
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

type Slot = (usize, usize);

struct Names<'a, F> {
    bind: &'a mut F,
    projection: Option<Vec<Slot>>,
}

impl<'ast, F: FnMut(&syn::PatIdent, Option<&[Slot]>)> Visit<'ast> for Names<'_, F> {
    fn visit_pat(&mut self, pat: &'ast Pat) {
        match pat {
            Pat::Ident(pat) => {
                (self.bind)(pat, self.projection.as_deref());
                if let Some((_, nested)) = &pat.subpat {
                    self.visit_pat(nested);
                }
            }
            Pat::Tuple(pat) if !pat.elems.iter().any(|part| matches!(part, Pat::Rest(_))) => {
                let width = pat.elems.len();
                for (index, pat) in pat.elems.iter().enumerate() {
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
            pat => {
                let saved = self.projection.take();
                visit::visit_pat(self, pat);
                self.projection = saved;
            }
        }
    }
}

impl Index {
    pub(super) fn bind(&mut self, ident: &Ident, binding: Binding) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name(ident), binding);
        }
    }

    pub(super) fn bind_pattern(
        &mut self,
        pat: &Pat,
        mut value: impl FnMut(&Ident, Option<&[Slot]>) -> Value,
    ) {
        Names {
            bind: &mut |pat: &syn::PatIdent, projection: Option<&[Slot]>| {
                let value = value(&pat.ident, projection);
                self.bind(&pat.ident, Binding::rule(value, pat.mutability.is_some()))
            },
            projection: Some(Vec::new()),
        }
        .visit_pat(pat);
    }

    pub(super) fn mask(&mut self, pat: &Pat) {
        let function = self.function;
        self.bind_pattern(pat, |ident, _| Value::Unbound(name(ident), function));
    }

    pub(super) fn bind_expr(&mut self, pat: &Pat, expr: &Expr) {
        let mut found = Vec::new();
        let mut borrowed = false;
        let mut collect = |pat: &syn::PatIdent, path: Option<&[Slot]>| {
            borrowed |= pat.by_ref.is_some() && pat.mutability.is_some();
            let value = path.map_or(Value::Unknown("unsupported binding pattern"), |path| {
                self.value(expr, path)
            });
            found.push((pat.ident.clone(), pat.mutability.is_some(), value));
        };
        Names {
            bind: &mut collect,
            projection: Some(Vec::new()),
        }
        .visit_pat(pat);
        if borrowed {
            self.mark_place_written(expr);
        }
        for (ident, mutable, value) in found {
            self.bind(&ident, Binding::rule(value, mutable));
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
                self.mask(&node.pat);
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
                let then = block_value(&expr.then_branch);
                self.scopes.push(BTreeMap::new());
                self.mask_condition(&expr.cond);
                let first = then.map_or(Value::Unknown("unsupported rule block"), |then| {
                    self.value(then, indices)
                });
                self.scopes.pop();
                Value::Branches(vec![first, self.value(other, indices)].into())
            }
            Expr::Match(expr) => {
                let mut rules = Vec::new();
                for arm in &expr.arms {
                    if self.active(&arm.attrs) {
                        self.scopes.push(BTreeMap::new());
                        self.mask(&arm.pat);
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
            Expr::Block(expr) => block_value(&expr.block)
                .map_or(Value::Unknown("unsupported rule block"), |expr| {
                    self.value(expr, indices)
                }),
            Expr::Return(_) | Expr::Continue(_) | Expr::Break(_) => Value::Diverges,
            Expr::Macro(expr)
                if expr.mac.path.is_ident("panic") || expr.mac.path.is_ident("unreachable") =>
            {
                Value::Diverges
            }
            Expr::Tuple(tuple) if !indices.is_empty() => {
                let (index, width) = indices[0];
                if tuple.elems.len() != width {
                    return Value::Unknown("rule tuple has the wrong arity");
                }
                self.value(&tuple.elems[index], &indices[1..])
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
                let parts = path_names(&expr.path);
                let name = parts.last().expect("a parsed path has a segment");
                if expr.path.leading_colon.is_none()
                    && parts.len() == 1
                    && let Some(binding) = self.lookup(name)
                {
                    return match binding {
                        Binding::Rule(bound, _) => Value::Binding(Arc::clone(bound)),
                        Binding::Undetermined(_, Doubt::Gated) => Value::Unknown(CONDITIONAL),
                        Binding::Undetermined(None, Doubt::Import) => {
                            Value::Unknown("unsupported named rule source")
                        }
                        Binding::Callable(..) | Binding::Undetermined(Some(_), Doubt::Import) => {
                            Value::Unknown("a callable is not a rule")
                        }
                    };
                }
                if expr.path.leading_colon.is_none() && parts.len() > 1 && self.rebound(&parts[0]) {
                    return Value::Unknown(QUALIFIER);
                }
                if rule_name(name) {
                    Value::Constant(parts)
                } else {
                    Value::Unbound(name.clone(), self.function)
                }
            }
            expr => {
                literal(expr).map_or(Value::Unknown("unsupported rule expression"), Value::Text)
            }
        }
    }

    fn mask_condition(&mut self, expr: &Expr) {
        match expr {
            Expr::Let(expr) => self.mask(&expr.pat),
            Expr::Binary(expr) if matches!(expr.op, syn::BinOp::And(_)) => {
                self.mask_condition(&expr.left);
                self.mask_condition(&expr.right);
            }
            _ => {}
        }
    }
}

fn block_value(block: &Block) -> Option<&Expr> {
    match block.stmts.as_slice() {
        [Stmt::Expr(value, None)] => Some(value),
        [Stmt::Expr(value @ (Expr::Return(_) | Expr::Continue(_) | Expr::Break(_)), Some(_))] => {
            Some(value)
        }
        _ => None,
    }
}
