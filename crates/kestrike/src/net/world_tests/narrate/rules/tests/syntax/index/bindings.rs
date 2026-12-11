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
    match pat {
        Pat::Ident(pat) => Some(&pat.ident),
        Pat::Paren(pat) => single_name(&pat.pat),
        Pat::Type(pat) => single_name(&pat.pat),
        _ => None,
    }
}

type Slot = (usize, usize);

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
            Pat::Tuple(pat) if !pat.elems.iter().any(|part| matches!(part, Pat::Rest(_))) => {
                let parts: Vec<_> = pat
                    .elems
                    .iter()
                    .filter(|pat| {
                        !Attributes::read(pat_attrs(pat)).is_ok_and(|attrs| !attrs.active)
                    })
                    .collect();
                let width = parts.len();
                for (index, pat) in parts.into_iter().enumerate() {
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
        mut binding: impl FnMut(&Ident, Option<&[Slot]>) -> Binding,
    ) {
        Names {
            bind: &mut |pat: &syn::PatIdent, projection: Option<&[Slot]>| {
                self.bind(&pat.ident, binding(&pat.ident, projection))
            },
            projection: Some(Vec::new()),
        }
        .visit_pat(pat);
    }

    pub(super) fn mask(&mut self, pat: &Pat) {
        let function = self.function;
        self.bind_pattern(pat, |ident, _| {
            Binding::rule(Value::Unbound(name(ident), function))
        });
    }

    pub(super) fn bind_expr(&mut self, pat: &Pat, expr: &Expr) {
        let mut found = Vec::new();
        let mut borrowed = false;
        let mut collect = |pat: &syn::PatIdent, path: Option<&[Slot]>| {
            borrowed |= pat.by_ref.is_some() && pat.mutability.is_some();
            let value = path.map_or(Value::Unknown("unsupported binding pattern"), |path| {
                self.value(expr, path)
            });
            found.push((pat.ident.clone(), value));
        };
        Names {
            bind: &mut collect,
            projection: Some(Vec::new()),
        }
        .visit_pat(pat);
        if borrowed {
            self.mark_written(expr);
        }
        for (ident, value) in found {
            self.bind(&ident, Binding::rule(value));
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
            Expr::Block(expr) if expr.label.is_some() => {
                Value::Unknown("unsupported labeled rule block")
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
                let elems = self.active_args(&tuple.elems);
                if elems.len() != width {
                    return Value::Unknown("rule tuple has the wrong arity");
                }
                self.value(elems[index], &indices[1..])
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
                        Binding::Callable(..) => Value::Unknown("a callable is not a rule"),
                    };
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
