//! The scanner returns each process start it recognizes, its line and the guard that credits it.

use std::collections::BTreeMap;

use proc_macro2::{Delimiter, Ident, LineColumn, TokenStream, TokenTree};
use syn::ext::IdentExt;
use syn::visit::{self, Visit};
use syn::{Expr, Local, Pat, Stmt};

const CALLS: &str = "fork vfork forkpty posix_spawn posix_spawnp unshare close_range popen syscall \
    SYS_clone SYS_clone3 SYS_fork SYS_vfork SYS_unshare SYS_close_range kept_threads wordexp";

/// The scan reports forks under any guard, since the child runs in the parent's program image.
const FORKS: &str = "fork vfork forkpty libc::clone libc::daemon syscall SYS_clone SYS_clone3 \
    SYS_fork SYS_vfork SYS_unshare SYS_close_range libc";

const METHODS: &str = "spawn output status";
const LIBC: &str = "clone system daemon";
const HELPER: &str = "spawn_quiet";
const BINDINGS: &str = "mod as type struct enum union";

fn listed(list: &str, named: &str) -> bool {
    list.split_whitespace().any(|listed| listed == named)
}

/// A `guard` of `None` marks a start for the report. `function` names the enclosing named body.
#[derive(Debug)]
pub struct Start {
    pub line: usize,
    pub function: String,
    pub token: String,
    pub guard: Option<String>,
}

/// The starts come in source order; a refusal reads `LINE:COLUMN: MESSAGE`.
pub fn starts(text: &str) -> Result<Vec<Start>, String> {
    let refused = |error: syn::Error| {
        let at = error.span().start();
        format!("{}:{}: {error}", at.line, at.column + 1)
    };
    let tokens: TokenStream = text.parse().map_err(syn::Error::from).map_err(refused)?;
    let mut scan = Scan::default();
    scan.level(tokens.clone(), false);
    scan.visit_file(&syn::parse2(tokens).map_err(refused)?);
    scan.strict = true;
    let left: Vec<Ident> = scan.places.values().map(|place| place.2.clone()).collect();
    left.iter().for_each(|ident| scan.visit_ident(ident));
    Ok(scan.found.into_values().collect())
}

type Guards = Vec<(String, bool)>;
fn at(ident: &Ident) -> LineColumn {
    ident.span().start()
}

fn name(ident: &Ident) -> String {
    ident.unraw().to_string().replace('\u{212A}', "K")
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
        TokenTree::Literal(literal) => literal.to_string(),
    }
}

fn shape(words: &[String], at: usize, strict: bool) -> Option<String> {
    let word = |offset: isize| {
        let at = at.checked_add_signed(offset);
        at.and_then(|at| words.get(at)).map_or("", String::as_str)
    };
    let (named, colons) = (word(0), |from| word(from) == ":" && word(from + 1) == ":");
    let (method, library) = (listed(METHODS, named), named == "libc" && colons(1));
    let mut statement = words[..at].iter().rev().take_while(|word| *word != ";");
    let threaded = named == "spawn" && word(-3) == "thread";
    let token = if listed(CALLS, named) || named == HELPER {
        named.to_owned()
    } else if strict && method && word(-1) == "." && word(1) == "()" {
        format!(".{named}()")
    } else if method && colons(-2) && !threaded && (!colons(1) || word(3) == "<") {
        named.to_owned()
    } else if library && (listed(LIBC, word(3)) || strict && matches!(word(3), "{" | "*")) {
        format!("libc::{}", word(3))
    } else if strict && matches!(named, "Command" | "libc") && word(1) == "as" {
        format!("{named} as")
    } else if strict && word(-1) == "fn" && listed(LIBC, named) {
        named.to_owned()
    } else if strict && named == "link_name" {
        "link_name".to_owned()
    } else if named == "libc" && !colons(1) && listed(BINDINGS, word(-1)) {
        "libc".to_owned()
    } else if strict && named == "Command" && statement.any(|word| word == "type") {
        "type Command".to_owned()
    } else {
        return None;
    };
    Some(token)
}

fn unlisted(number: Option<&Expr>) -> bool {
    let Some(Expr::Path(number)) = number else {
        return false;
    };
    let rooted = number.qself.is_none() && number.path.leading_colon.is_none();
    let named = number.path.segments.iter().map(|step| name(&step.ident));
    let named: Vec<String> = named.collect();
    let system = |last: &str| last.starts_with("SYS_") && !listed(CALLS, last);
    rooted && matches!(named.as_slice(), [first, last] if first == "libc" && system(last))
}

fn helper(expr: &Expr, path: &[&str], exact: bool) -> bool {
    let Expr::Call(call) = expr else {
        return false;
    };
    let Expr::Path(called) = &*call.func else {
        return false;
    };
    let steps = &called.path.segments;
    let bare = call.args.is_empty() && call.attrs.is_empty() && called.attrs.is_empty();
    let rooted = called.qself.is_none() && called.path.leading_colon.is_none();
    let plain = steps.len() == path.len() && steps.iter().all(|step| step.arguments.is_none());
    let tail = steps.iter().rev().map(|step| name(&step.ident));
    bare && tail.take(path.len()).eq(path.iter().rev().copied()) && (rooted && plain || !exact)
}

/// A guard has the form `let NAME = PATH();`, with `PATH` ending in `spawn_quiet` and `NAME` one
/// plain ASCII identifier.
fn guard(local: &Local) -> Option<String> {
    let init = local.init.as_ref().filter(|init| init.diverge.is_none())?;
    let Pat::Ident(bound) = &local.pat else {
        return None;
    };
    let plain = local.attrs.is_empty() && bound.attrs.is_empty() && bound.subpat.is_none();
    let unmarked = bound.by_ref.is_none() && bound.mutability.is_none();
    let ascii = bound.ident.to_string().is_ascii();
    (plain && unmarked && ascii && helper(&init.expr, &[HELPER], false)).then(|| name(&bound.ident))
}

#[derive(Default)]
struct Names(Vec<Ident>);

impl<'ast> Visit<'ast> for Names {
    fn visit_ident(&mut self, ident: &'ast Ident) {
        self.0.push(ident.clone());
    }

    fn visit_token_stream(&mut self, tokens: &'ast TokenStream) {
        idents(tokens.clone(), &mut self.0);
    }
}

#[derive(Default)]
struct Scan {
    /// The first start recognized at each identifier's position.
    found: BTreeMap<LineColumn, Start>,
    levels: Vec<Vec<String>>,
    places: BTreeMap<LineColumn, (usize, usize, Ident)>,
    bodies: Vec<(String, Guards, bool)>,
    blocks: usize,
    value: bool,
    strict: bool,
    /// A glob import among the file's tokens withholds the `syscall` number exemption.
    globbed: bool,
}

impl Scan {
    fn level(&mut self, tokens: TokenStream, tree: bool) {
        let trees: Vec<TokenTree> = tokens.into_iter().collect();
        let level = self.levels.len();
        let words: Vec<String> = trees.iter().map(word).collect();
        let path = |at: usize| at > 1 && words[at - 2..at] == [":", ":"];
        let glob = |at: usize| path(at) || tree && (at == 0 || words[at - 1] == ",");
        self.globbed |= (0..words.len()).any(|at| words[at] == "*" && glob(at));
        let braced: Vec<bool> = (0..words.len()).map(path).collect();
        self.levels.push(words);
        for (place, tree) in trees.into_iter().enumerate() {
            match tree {
                TokenTree::Ident(ident) => {
                    drop(self.places.insert(at(&ident), (level, place, ident)))
                }
                TokenTree::Group(group) => {
                    let tree = braced[place] && group.delimiter() == Delimiter::Brace;
                    self.level(group.stream(), tree);
                }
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
            line: at(ident).line,
            function,
            token,
            guard,
        };
        self.found.entry(at(ident)).or_insert(start);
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
        let plain = item.sig.asyncness.is_none() && self.blocks == 0;
        if forward && plain && name(&item.sig.ident) == HELPER {
            self.places.remove(&at(&item.sig.ident));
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
        let strict = std::mem::replace(&mut self.strict, false);
        match expr {
            Expr::Closure(_) | Expr::Async(_) => self.body(None, |it| visit::visit_expr(it, expr)),
            _ => visit::visit_expr(self, expr),
        }
        self.strict = strict;
    }

    fn visit_block(&mut self, block: &'ast syn::Block) {
        self.blocks += 1;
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
        self.blocks -= 1;
    }

    fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
        let Expr::Path(path) = &*call.func else {
            return visit::visit_expr_call(self, call);
        };
        if let Some(last) = path.path.segments.last() {
            let named = name(&last.ident);
            if named == HELPER || named == "syscall" && !self.globbed && unlisted(call.args.first())
            {
                self.places.remove(&at(&last.ident));
            }
        }
        visit::visit_expr_path(self, path);
        call.args.iter().for_each(|arg| self.visit_expr(arg));
    }

    fn visit_expr_path(&mut self, path: &'ast syn::ExprPath) {
        self.value = true;
        for step in &path.path.segments {
            self.visit_ident(&step.ident);
        }
        self.value = false;
        visit::visit_expr_path(self, path);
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
        if let Some(token) = shape(&self.levels[level], place, self.strict) {
            let creditable = !(self.strict || self.value) && token != HELPER;
            self.record(ident, token, creditable);
        }
    }

    fn visit_use_name(&mut self, leaf: &'ast syn::UseName) {
        if name(&leaf.ident) == HELPER {
            self.places.remove(&at(&leaf.ident));
        } else if name(&leaf.ident) == "libc" {
            self.record(&leaf.ident, "libc".to_owned(), false);
        }
        visit::visit_use_name(self, leaf);
    }

    fn visit_type_param(&mut self, param: &'ast syn::TypeParam) {
        if name(&param.ident) == "libc" {
            self.record(&param.ident, "libc".to_owned(), false);
        }
        visit::visit_type_param(self, param);
    }

    fn visit_item(&mut self, item: &'ast syn::Item) {
        use syn::Item::{ExternCrate, ForeignMod, Type, Use};
        let outer = self.strict;
        self.strict |= matches!(item, Use(_) | ExternCrate(_) | Type(_) | ForeignMod(_));
        visit::visit_item(self, item);
        self.strict = outer;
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
