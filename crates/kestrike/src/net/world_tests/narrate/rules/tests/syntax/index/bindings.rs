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

pub(super) fn single_name(pat: &Pat) -> Option<&Ident> {
    fn wildcard(pat: &Pat) -> bool {
        match pat {
            Pat::Paren(pat) => wildcard(&pat.pat),
            Pat::Wild(_) => true,
            _ => false,
        }
    }
    match pat {
        Pat::Ident(pat) if pat.subpat.as_ref().is_none_or(|(_, pat)| wildcard(pat)) => {
            Some(&pat.ident)
        }
        Pat::Paren(pat) => single_name(&pat.pat),
        Pat::Type(pat) => single_name(&pat.pat),
        _ => None,
    }
}

pub(super) fn has_at_pattern(pat: &Pat) -> bool {
    match pat {
        Pat::Ident(pat) => pat.subpat.is_some(),
        Pat::Paren(pat) => has_at_pattern(&pat.pat),
        Pat::Type(pat) => has_at_pattern(&pat.pat),
        _ => false,
    }
}

type Slot = (usize, Option<usize>);

fn by_value_mut(pat: &syn::PatIdent) -> bool {
    pat.mutability.is_some() && pat.by_ref.is_none()
}

struct Names<'a, F> {
    bind: &'a mut F,
    projection: Option<Vec<Slot>>,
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
            let names = match &binding {
                Binding::Callable(_, true)
                | Binding::Rule(_, true)
                | Binding::ConditionalFunction => &mut scope.items,
                _ => &mut scope.locals,
            };
            scope.mutable.remove(&name(ident));
            names.insert(name(ident), binding);
        }
    }

    /// Binds `ident` and records whether its pattern declares it `mut` by value.
    fn declare(&mut self, ident: &Ident, mutable: bool, binding: Binding) {
        self.bind(ident, binding);
        if mutable && let Some(scope) = self.scopes.last_mut() {
            scope.mutable.insert(name(ident));
        }
    }

    /// Whether the binding `name` resolves to is declared `mut` by value, the
    /// one declaration a method call can borrow mutably as its receiver.
    pub(super) fn mutable(&self, name: &str) -> bool {
        self.scopes
            .iter()
            .rev()
            .find(|scope| scope.locals.contains_key(name) || scope.items.contains_key(name))
            .is_some_and(|scope| scope.mutable.contains(name))
    }

    /// Marks the bindings `expr` names as written when an active binding of
    /// `pat` is `ref mut`: a write through that binding changes them.
    pub(super) fn borrow(&mut self, pat: &Pat, expr: &Expr) {
        let mut borrowed = false;
        Names {
            bind: &mut |pat: &syn::PatIdent, _: Option<&[Slot]>| {
                borrowed |= pat.by_ref.is_some() && pat.mutability.is_some();
            },
            projection: None,
        }
        .visit_pat(pat);
        if borrowed {
            self.mark_written(expr);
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
                let binding = Binding::rule(value, pat.mutability.is_some());
                self.declare(&pat.ident, by_value_mut(pat), binding)
            },
            projection: Some(Vec::new()),
        }
        .visit_pat(pat);
    }

    pub(super) fn mask(&mut self, pat: &Pat) {
        let function = self.function;
        self.bind_pattern(pat, |ident, _| Value::Unbound(name(ident), function));
    }

    pub(super) fn bind_expr(&mut self, pat: &Pat, expr: &Expr, conditional: bool) {
        let mut found = Vec::new();
        let mut collect = |pat: &syn::PatIdent, path: Option<&[Slot]>| {
            let value = if conditional {
                Value::Unknown("conditional rule binding")
            } else {
                path.map_or(Value::Unknown("unsupported binding pattern"), |path| {
                    self.value(expr, path)
                })
            };
            found.push((
                pat.ident.clone(),
                pat.mutability.is_some(),
                by_value_mut(pat),
                value,
            ));
        };
        Names {
            bind: &mut collect,
            projection: Some(Vec::new()),
        }
        .visit_pat(pat);
        self.borrow(pat, expr);
        for (ident, mutable, by_value, value) in found {
            self.declare(&ident, by_value, Binding::rule(value, mutable));
        }
    }

    pub(super) fn condition(&mut self, expr: &Expr) {
        match expr {
            Expr::Binary(expr) if matches!(expr.op, syn::BinOp::And(_)) => {
                self.condition(&expr.left);
                self.condition(&expr.right);
            }
            Expr::Let(expr) => {
                self.visit_expr(&expr.expr);
                self.borrow(&expr.pat, &expr.expr);
                self.visit_pat(&expr.pat);
                self.mask(&expr.pat);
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
                        self.borrow(&arm.pat, &expr.expr);
                        self.scopes.push(Scope::default());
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
            Expr::Block(expr) if expr.label.is_some() => {
                Value::Unknown("unsupported labeled rule block")
            }
            Expr::Block(expr) => self.block_operand(&expr.block, indices),
            Expr::Return(_) | Expr::Continue(_) | Expr::Break(_) => Value::Diverges,
            Expr::Macro(expr) if diverging_macro(&expr.mac) => Value::Diverges,
            Expr::Tuple(tuple) if !indices.is_empty() => {
                let (index, width) = indices[0];
                let elems = self.active_args(&tuple.elems);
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
                let parts = fact_path(&expr.path);
                let name = parts.last().expect("a parsed path has a segment");
                if expr.path.leading_colon.is_none()
                    && parts.len() == 1
                    && let Some(binding) = self.lookup(name)
                {
                    return match binding {
                        Binding::Rule(bound, true) => Value::Constant(Box::new(ConstantRead {
                            site: self.site(expr.span()),
                            binding: Some(Arc::clone(bound)),
                            path: parts,
                        })),
                        Binding::Rule(bound, false) => Value::Binding(Arc::clone(bound)),
                        Binding::Callable(..) => Value::Unknown("a callable is not a rule"),
                        Binding::ConditionalFunction => {
                            Value::Unknown("conditional block function")
                        }
                    };
                }
                if rule_name(name) {
                    Value::Constant(Box::new(ConstantRead {
                        site: self.site(expr.span()),
                        binding: None,
                        path: parts,
                    }))
                } else {
                    Value::Unbound(name.clone(), self.function)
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
                // The statement walk records its writes on its own bindings of
                // this block, so the replay accepts only names no write can reach.
                let mut writable = false;
                Names {
                    bind: &mut |pat: &syn::PatIdent, _: Option<&[Slot]>| {
                        writable |= pat.mutability.is_some();
                    },
                    projection: None,
                }
                .visit_pat(&local.pat);
                if writable || init.diverge.is_some() || !pure_operand(&init.expr) {
                    return false;
                }
                self.bind_expr(&local.pat, &init.expr, attrs.conditional);
                true
            }
            Stmt::Expr(expr, _) if !self.active(expr_attrs(expr)) => true,
            Stmt::Expr(Expr::Call(call), _) => {
                matches!(peel(&call.func), Expr::Path(path) if self.failure_path(&path.path, path.qself.as_ref()))
                    && call.args.iter().all(pure_operand)
            }
            _ => false,
        }
    }

    fn mask_condition(&mut self, expr: &Expr) {
        match expr {
            Expr::Let(expr) => {
                self.borrow(&expr.pat, &expr.expr);
                self.mask(&expr.pat);
            }
            Expr::Binary(expr) if matches!(expr.op, syn::BinOp::And(_)) => {
                self.mask_condition(&expr.left);
                self.mask_condition(&expr.right);
            }
            _ => {}
        }
    }
}

fn pure_operand(expr: &Expr) -> bool {
    match peel(expr) {
        Expr::Lit(_) | Expr::Path(_) => true,
        Expr::Tuple(tuple) => tuple.elems.iter().all(pure_operand),
        _ => false,
    }
}
