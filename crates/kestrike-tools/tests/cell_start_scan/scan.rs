//! The scanner reports the source line of each process start outside a live spawn guard.

use std::collections::BTreeMap;

use proc_macro2::{Delimiter, Ident, TokenStream, TokenTree};
use syn::ext::IdentExt;
use syn::visit::{self, Visit};
use syn::{Expr, Local, Pat, Stmt};

const CALLS: &str = "fork vfork forkpty posix_spawn posix_spawnp unshare close_range popen syscall \
    SYS_clone SYS_clone3 SYS_fork SYS_vfork SYS_unshare SYS_close_range kept_threads wordexp";

/// The scanner treats forks as unguarded process starts because the child runs in the parent's
/// program image.
const FORKS: &str = "fork vfork forkpty libc::clone libc::daemon syscall SYS_clone SYS_clone3 \
    SYS_fork SYS_vfork SYS_unshare SYS_close_range";

const METHODS: &str = "spawn output status";
const LIBC: &str = "clone system daemon";
const HELPER: &str = "spawn_quiet";

fn listed(list: &str, named: &str) -> bool {
    list.split_whitespace().any(|listed| listed == named)
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Start {
    pub line: usize,
    pub function: String,
    pub token: String,
    pub guard: Option<String>,
}

pub fn starts(text: &str) -> Result<Vec<Start>, String> {
    let refused = |error: syn::Error| {
        let at = error.span().start();
        format!("{}:{}: {error}", at.line, at.column + 1)
    };
    let tokens: TokenStream = syn::parse_str(text).map_err(refused)?;
    let mut scan = Scan::default();
    scan.level(tokens.clone());
    scan.visit_file(&syn::parse2(tokens).map_err(refused)?);
    for (level, place, ident) in std::mem::take(&mut scan.places).into_values() {
        if let Some(token) = shape(&scan.levels[level], place, true) {
            scan.record(&ident, token, false);
        }
    }
    Ok(scan.found.into_values().flatten().collect())
}

type At = (usize, usize);
type Guards = Vec<(String, bool)>;

fn at(ident: &Ident) -> At {
    let start = ident.span().start();
    (start.line, start.column)
}

fn name(ident: &Ident) -> String {
    ident.unraw().to_string()
}

fn names(path: &syn::Path) -> Vec<String> {
    path.segments
        .iter()
        .map(|segment| name(&segment.ident))
        .collect()
}

fn idents(tokens: TokenStream, found: &mut Vec<Ident>) {
    for tree in tokens {
        match tree {
            TokenTree::Ident(ident) => found.push(ident),
            TokenTree::Group(group) => idents(group.stream(), found),
            TokenTree::Punct(_) | TokenTree::Literal(_) => {}
        }
    }
}

fn word(tree: &TokenTree) -> String {
    match tree {
        TokenTree::Ident(ident) => name(ident),
        TokenTree::Punct(punct) => punct.as_char().to_string(),
        TokenTree::Group(group) if group.delimiter() == Delimiter::Brace => "{".to_owned(),
        TokenTree::Group(group) if group.stream().is_empty() => "()".to_owned(),
        TokenTree::Group(_) => "(".to_owned(),
        TokenTree::Literal(_) => String::new(),
    }
}

fn shape(words: &[String], at: usize, strict: bool) -> Option<String> {
    let word = |offset: isize| {
        let at = at.checked_add_signed(offset);
        at.and_then(|at| words.get(at)).map_or("", String::as_str)
    };
    let (named, colons) = (word(0), |from| word(from) == ":" && word(from + 1) == ":");
    let method = listed(METHODS, named);
    let mut statement = words[..at].iter().rev().take_while(|word| *word != ";");
    let library = named == "libc" && colons(1);
    let token = if listed(CALLS, named) || named == HELPER {
        named.to_owned()
    } else if method && word(-1) == "." && word(1) == "()" {
        format!(".{named}()")
    } else if method && colons(-2) && word(-3) != "thread" && (!colons(1) || word(3) == "<") {
        named.to_owned()
    } else if library && (listed(LIBC, word(3)) || strict && matches!(word(3), "{" | "*")) {
        format!("libc::{}", word(3))
    } else if strict && matches!(named, "Command" | "libc") && word(1) == "as" {
        format!("{named} as")
    } else if strict && word(-1) == "fn" && listed(LIBC, named) {
        named.to_owned()
    } else if strict && named == "Command" && statement.any(|word| word == "type") {
        "type Command".to_owned()
    } else {
        return None;
    };
    Some(token)
}

fn unlisted(number: Option<&Expr>) -> bool {
    let last = match number {
        Some(Expr::Path(path)) => names(&path.path).pop(),
        _ => None,
    };
    last.is_some_and(|last| last.starts_with("SYS_") && !listed(CALLS, &last))
}

fn helper(expr: &Expr, path: &[&str], exact: bool) -> bool {
    let Expr::Call(call) = expr else {
        return false;
    };
    let Expr::Path(called) = &*call.func else {
        return false;
    };
    let names = names(&called.path);
    let bare = call.args.is_empty() && call.attrs.is_empty() && called.attrs.is_empty();
    let rooted = called.qself.is_none() && called.path.leading_colon.is_none();
    let tail = &names[names.len().saturating_sub(path.len())..];
    bare && *tail == *path && (rooted && names.len() == path.len() || !exact)
}

/// A guard matches the exact statement form `let NAME = PATH();`, where `NAME` is one ASCII
/// identifier.
fn guard(local: &Local) -> Option<String> {
    let init = local.init.as_ref().filter(|init| init.diverge.is_none())?;
    let Pat::Ident(bound) = &local.pat else {
        return None;
    };
    let named = name(&bound.ident);
    let plain = local.attrs.is_empty() && bound.attrs.is_empty() && bound.subpat.is_none();
    let unmarked = bound.by_ref.is_none() && bound.mutability.is_none() && named.is_ascii();
    (plain && unmarked && helper(&init.expr, &[HELPER], false)).then_some(named)
}

#[derive(Default)]
struct Names(Vec<Ident>);

impl<'ast> Visit<'ast> for Names {
    fn visit_ident(&mut self, ident: &'ast Ident) {
        self.0.push(ident.clone());
    }

    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        visit::visit_macro(self, mac);
        idents(mac.tokens.clone(), &mut self.0);
    }

    fn visit_meta_list(&mut self, list: &'ast syn::MetaList) {
        visit::visit_meta_list(self, list);
        idents(list.tokens.clone(), &mut self.0);
    }
}

#[derive(Default)]
struct Scan {
    found: BTreeMap<At, Option<Start>>,
    levels: Vec<Vec<String>>,
    places: BTreeMap<At, (usize, usize, Ident)>,
    bodies: Vec<(String, Guards, bool)>,
    value: bool,
    strict: bool,
    imported: bool,
}

impl Scan {
    fn level(&mut self, tokens: TokenStream) {
        let trees: Vec<TokenTree> = tokens.into_iter().collect();
        let level = self.levels.len();
        self.levels.push(trees.iter().map(word).collect());
        for (place, tree) in trees.into_iter().enumerate() {
            match tree {
                TokenTree::Ident(ident) => {
                    drop(self.places.insert(at(&ident), (level, place, ident)))
                }
                TokenTree::Group(group) => self.level(group.stream()),
                TokenTree::Punct(_) | TokenTree::Literal(_) => {}
            }
        }
    }

    fn record(&mut self, ident: &Ident, token: String, creditable: bool) {
        let body = self.bodies.last();
        let open = body.filter(|(_, _, hushed)| !hushed);
        let live = open.and_then(|(_, guards, _)| guards.iter().rev().find(|(_, alive)| *alive));
        let guard = live.filter(|_| creditable && !listed(FORKS, &token));
        let guard = guard.map(|guard| guard.0.clone());
        let function = body.map_or_else(String::new, |body| body.0.clone());
        let start = Start {
            line: at(ident).0,
            function,
            token,
            guard,
        };
        self.found.entry(at(ident)).or_insert(Some(start));
    }

    fn body(&mut self, function: Option<&Ident>, visit: impl FnOnce(&mut Self)) {
        let outer = self.bodies.last().map(|body| body.0.clone());
        let function = function.map(name).or(outer).unwrap_or_default();
        self.bodies.push((function, Vec::new(), false));
        visit(self);
        self.bodies.pop();
    }
}

impl<'ast> Visit<'ast> for Scan {
    fn visit_item_fn(&mut self, item: &'ast syn::ItemFn) {
        let forward = match item.block.stmts.as_slice() {
            [Stmt::Expr(expr, None)] => helper(expr, &["bind", "fixture", HELPER], true),
            _ => false,
        };
        if forward && self.bodies.is_empty() && name(&item.sig.ident) == HELPER {
            self.found.insert(at(&item.sig.ident), None);
        }
        let function = Some(&item.sig.ident);
        self.body(function, |scan| visit::visit_item_fn(scan, item));
    }

    fn visit_impl_item_fn(&mut self, item: &'ast syn::ImplItemFn) {
        let function = Some(&item.sig.ident);
        self.body(function, |scan| visit::visit_impl_item_fn(scan, item));
    }

    fn visit_trait_item_fn(&mut self, item: &'ast syn::TraitItemFn) {
        let function = Some(&item.sig.ident);
        self.body(function, |scan| visit::visit_trait_item_fn(scan, item));
    }

    fn visit_expr(&mut self, expr: &'ast Expr) {
        if let Expr::Closure(_) | Expr::Async(_) = expr {
            return self.body(None, |scan| visit::visit_expr(scan, expr));
        }
        visit::visit_expr(self, expr);
    }

    fn visit_block(&mut self, block: &'ast syn::Block) {
        let base = self.bodies.last().map(|body| body.1.len());
        for stmt in &block.stmts {
            let mut names = Names::default();
            names.visit_stmt(stmt);
            let outer = self.bodies.last_mut().map(|(_, guards, hushed)| {
                let outer = *hushed;
                for (guard, alive) in guards {
                    let named = *alive && names.0.iter().any(|ident| name(ident) == *guard);
                    (*alive, *hushed) = (*alive && !named, *hushed || named);
                }
                outer
            });
            self.visit_stmt(stmt);
            if let (Some(outer), Some(body)) = (outer, self.bodies.last_mut()) {
                body.2 = outer;
            }
            if let Stmt::Local(local) = stmt
                && let (Some(bound), Some(body)) = (guard(local), self.bodies.last_mut())
            {
                body.1.push((bound, true));
            }
        }
        if let (Some(base), Some(body)) = (base, self.bodies.last_mut()) {
            body.1.truncate(base);
        }
    }

    fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
        let Expr::Path(path) = &*call.func else {
            return visit::visit_expr_call(self, call);
        };
        let ends = path.path.segments.len() - 1;
        for (place, segment) in path.path.segments.iter().enumerate() {
            let named = name(&segment.ident);
            let last = place == ends;
            if last && (named == HELPER || named == "syscall" && unlisted(call.args.first())) {
                self.found.insert(at(&segment.ident), None);
            }
        }
        visit::visit_expr_path(self, path);
        call.args.iter().for_each(|arg| self.visit_expr(arg));
    }

    fn visit_expr_path(&mut self, path: &'ast syn::ExprPath) {
        let outer = std::mem::replace(&mut self.value, true);
        visit::visit_expr_path(self, path);
        self.value = outer;
    }

    fn visit_expr_method_call(&mut self, call: &'ast syn::ExprMethodCall) {
        let method = name(&call.method);
        if call.args.is_empty() && listed(METHODS, &method) {
            self.record(&call.method, format!(".{method}()"), true);
        }
        visit::visit_expr_method_call(self, call);
    }

    fn visit_ident(&mut self, ident: &'ast Ident) {
        let Some((level, place, _)) = self.places.remove(&at(ident)) else {
            return;
        };
        let words = &self.levels[level];
        let next = words.get(place + 1).map_or("", String::as_str);
        let token = shape(words, place, self.strict);
        if self.imported && matches!(next, "" | "," | ";") && name(ident) == HELPER {
            self.found.insert(at(ident), None);
        } else if let Some(token) = token {
            let creditable = !(self.strict || self.value) && token != HELPER;
            self.record(ident, token, creditable);
        }
    }

    fn visit_item(&mut self, item: &'ast syn::Item) {
        use syn::Item::{ExternCrate, ForeignMod, Type, Use};
        let strict = matches!(item, Use(_) | ExternCrate(_) | Type(_) | ForeignMod(_));
        let outer = (self.strict, self.imported);
        (self.strict, self.imported) = (outer.0 || strict, matches!(item, Use(_)));
        visit::visit_item(self, item);
        (self.strict, self.imported) = outer;
    }

    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        let last = mac.path.segments.last();
        if let Some(last) = last.filter(|last| name(&last.ident) == "include") {
            self.record(&last.ident, "include!".to_owned(), false);
        }
        visit::visit_macro(self, mac);
        let (mut found, strict) = (Vec::new(), std::mem::replace(&mut self.strict, true));
        idents(mac.tokens.clone(), &mut found);
        found.iter().for_each(|ident| self.visit_ident(ident));
        self.strict = strict;
    }
}
