//! The scanner returns each recognized process start with its line and any credit from a live
//! guard or the spawner's path.

use std::collections::BTreeMap;

use proc_macro2::{Delimiter, Group, Ident, LineColumn, TokenStream, TokenTree};
use syn::ext::IdentExt;
use syn::parse::Parser;
use syn::visit::{self, Visit};
use syn::{Expr, Local, Pat, Stmt};
use unicode_normalization::UnicodeNormalization;

const CALLS: &str = "fork vfork forkpty posix_spawn posix_spawnp unshare close_range popen syscall \
    SYS_clone SYS_clone3 SYS_fork SYS_vfork SYS_unshare SYS_close_range kept_threads wordexp";

/// The scan reports forks under any guard, since the child runs in the parent's program image.
const FORKS: &str = "fork vfork forkpty libc::clone libc::daemon syscall SYS_clone SYS_clone3 \
    SYS_fork SYS_vfork SYS_unshare SYS_close_range libc";

const METHODS: &str = "spawn output status";
const LIBC: &str = "clone system daemon";
const HELPER: &str = "spawn_quiet";

/// The spawner's module takes the spawn guard, so the scan credits to that module a call of a
/// [`SPAWNS`] method through `crate::exact_child::ExactChild` and a call of [`ENTRY`] through
/// `crate::exact_child`. The spawner waits on a guard its caller holds, so the scan reports a call
/// under a held guard that names the spawner's type and method or ends in `exact_child::run`.
const SPAWNER: [&str; 3] = ["crate", "exact_child", "ExactChild"];
const SPAWNS: &str = "spawn spawn_under";
const ENTRY: &str = "run";
const BINDINGS: &str = "mod as type struct enum union";
/// `MARK` equals the argument tokens of the close-on-exec call in `cloexec_above_stderr` of the
/// cell's `tools.rs`. The scanner skips a `libc::syscall` call whose argument tokens equal `MARK`.
const MARK: &str = "libc : : SYS_close_range , 3_i64 , 0xffff_ffff_i64 , \
    libc : : CLOSE_RANGE_CLOEXEC as : : core : : primitive : : i64 , 0_i64 , 0_i64 , 0_i64";

fn listed(list: &str, named: &str) -> bool {
    list.split_whitespace().any(|listed| listed == named)
}

/// `Guard` names the live guard that credits a start; `Spawner` credits a call of [`SPAWNER`].
#[derive(Debug)]
pub enum Credit {
    Guard(String),
    Spawner,
}

impl std::fmt::Display for Credit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Guard(guard) => f.write_str(guard),
            Self::Spawner => write!(f, "{}::{}", SPAWNER[0], SPAWNER[1]),
        }
    }
}

/// `credit` is `None` for a start the scan reports. `function` names the enclosing named body; it
/// is empty for a start outside a named body or read after the tree walk.
#[derive(Debug)]
pub struct Start {
    pub line: usize,
    pub function: String,
    pub token: String,
    pub credit: Option<Credit>,
}

/// The starts come in source order; a refusal reads `LINE:COLUMN: MESSAGE`.
pub fn starts(text: &str) -> Result<Vec<Start>, String> {
    let refused = |error: syn::Error| {
        let at = error.span().start();
        format!("{}:{}: {error}", at.line, at.column + 1)
    };
    let tokens: TokenStream = text.parse().map_err(syn::Error::from).map_err(refused)?;
    let mut scan = Scan::default();
    scan.level(tokens.clone(), false, false);
    let file = syn::parse2(tokens).map_err(refused)?;
    let mut dropping = Dropping::default();
    dropping.visit_file(&file);
    scan.dropping = dropping.0;
    scan.visit_file(&file);
    scan.strict = true;
    let left: Vec<Ident> = scan.places.values().map(|place| place.2.clone()).collect();
    left.iter().for_each(|ident| scan.visit_ident(ident));
    Ok(scan.found.into_values().collect())
}

/// Each guard holds its name, whether it credits a start and whether its function still holds it.
/// Naming a guard ends its credit. A hold ends at the guard's scope or at its drop: a statement
/// `PATH(NAME);` of the guard's own block with `PATH` ending in `drop`, or that block's tail
/// `PATH(NAME)` if [`dropped`] accepts `PATH` in tail position. A `let` of the guard's own block
/// whose pattern binds its name again clears the name, so the hold lasts to the scope's end; a
/// `let` that may bind it, under a `cfg` or `cfg_attr` attribute or in a macro pattern, keeps the
/// name and adds a nameless hold to the scope's end. Where the tail of the guard's own block (its
/// last expression, or a macro, with no semicolon) names the guard while it is held, the scan reads
/// the innermost body (a function's, a closure's or an async block's) as held through its end.
type Guards = Vec<(String, bool, bool)>;
fn at(ident: &Ident) -> LineColumn {
    ident.span().start()
}

/// `name` returns the unrawed identifier in NFC, the form in which Rust compares identifiers. NFC
/// maps the Kelvin sign to `K`.
fn name(ident: &Ident) -> String {
    ident.unraw().to_string().nfc().collect()
}

pub fn idents(tokens: TokenStream, found: &mut Vec<Ident>) {
    for tree in tokens {
        match tree {
            TokenTree::Ident(ident) => found.push(ident),
            TokenTree::Group(group) => idents(group.stream(), found),
            TokenTree::Punct(_) | TokenTree::Literal(_) => {}
        }
    }
}

fn attributed(group: &Group) -> bool {
    let punct =
        |tree: &TokenTree, sign| matches!(tree, TokenTree::Punct(punct) if punct.as_char() == sign);
    let (mut first, mut closure) = (true, false);
    group.stream().into_iter().any(|tree| {
        let found = first && punct(&tree, '#');
        if punct(&tree, '|') && (first || closure) {
            closure = !closure;
        }
        let moved = first && matches!(&tree, TokenTree::Ident(word) if word == "move");
        first = !closure && (punct(&tree, ',') || moved);
        found
    })
}

fn word(tree: &TokenTree) -> String {
    match tree {
        TokenTree::Ident(ident) => name(ident),
        TokenTree::Punct(punct) => punct.as_char().to_string(),
        TokenTree::Group(group) if group.delimiter() == Delimiter::Brace => "{".to_owned(),
        TokenTree::Group(group) if group.stream().is_empty() => "()".to_owned(),
        TokenTree::Group(group) if attributed(group) => "(#".to_owned(),
        TokenTree::Group(_) => "(".to_owned(),
        TokenTree::Literal(literal) => literal.to_string(),
    }
}

/// `walked` accepts a `path` attribute's plain or raw string literal when its value ends in `.rs`,
/// contains no escapes or `..` substring, and starts with a character other than `/`.
fn walked(literal: &str) -> bool {
    let text = literal.trim_start_matches('r').trim_matches('#');
    let inside = !text.starts_with("\"/") && !text.contains("..") && !text.contains('\\');
    inside && text.starts_with('"') && text.ends_with(".rs\"")
}

fn shape(words: &[String], at: usize, strict: bool, attribute: bool) -> Option<String> {
    let word = |offset: isize| {
        let at = at.checked_add_signed(offset);
        at.and_then(|at| words.get(at)).map_or("", String::as_str)
    };
    let (named, colons) = (word(0), |from| word(from) == ":" && word(from + 1) == ":");
    let (method, library) = (listed(METHODS, named), named == "libc" && colons(1));
    let mut statement = words[..at].iter().rev().take_while(|word| *word != ";");
    let threaded = named == "spawn" && word(-3) == "thread";
    let renamed = library && word(3) == "self" && word(4) == "as";
    let token = if listed(CALLS, named) || named == HELPER {
        named.to_owned()
    } else if strict && method && word(-1) == "." && matches!(word(1), "()" | "(#") {
        format!(".{named}()")
    } else if colons(-2)
        && !threaded
        && (method || listed(SPAWNS, named) || named == ENTRY && word(-3) == SPAWNER[1])
        && (!colons(1) || word(3) == "<")
    {
        named.to_owned()
    } else if library
        && (listed(LIBC, word(3))
            || strict && (matches!(word(3), "{" | "*") || word(3) == "self" && word(4) != "as"))
    {
        format!("libc::{}", word(3))
    } else if strict
        && (matches!(named, "Command" | "libc" | "include") && word(1) == "as" || renamed)
    {
        format!("{named} as")
    } else if strict && named == SPAWNER[1] && (word(1) == "as" || colons(1) && word(3) == "*") {
        let imported = if word(1) == "as" { " as" } else { "::*" };
        format!("{named}{imported}")
    } else if strict
        && named == "self"
        && colons(-2)
        && word(-3) == SPAWNER[1]
        && (word(1) == "as" || colons(1) && word(3) == "*")
    {
        let imported = if word(1) == "as" { " as" } else { "::*" };
        format!("{}{imported}", SPAWNER[1])
    } else if strict && word(-1) == "fn" && listed(LIBC, named) {
        named.to_owned()
    } else if strict && named == "link_name" {
        "link_name".to_owned()
    } else if named == "libc" && !colons(1) && listed(BINDINGS, word(-1)) {
        "libc".to_owned()
    } else if strict && named == "Command" && statement.any(|word| word == "type") {
        "type Command".to_owned()
    } else if strict && named == "include" && word(1) == "!" {
        "include!".to_owned()
    } else if attribute && named == "path" && word(1) == "=" && !walked(word(2)) {
        "path".to_owned()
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

/// `ends` matches `path` against the final segments of `called` by name. With `exact`, `called`
/// must consist solely of the identifiers in `path`, in order, separated by `::`.
fn ends(called: &syn::ExprPath, path: &[&str], exact: bool) -> bool {
    let steps = &called.path.segments;
    let rooted = called.qself.is_none() && called.path.leading_colon.is_none();
    let plain = steps.len() == path.len() && steps.iter().all(|step| step.arguments.is_none());
    let tail = steps.iter().rev().map(|step| name(&step.ident));
    let named = tail.take(path.len()).eq(path.iter().rev().copied());
    called.attrs.is_empty() && named && (rooted && plain || !exact)
}

fn helper(expr: &Expr, path: &[&str], exact: bool) -> bool {
    let Expr::Call(call) = expr else {
        return false;
    };
    let Expr::Path(called) = &*call.func else {
        return false;
    };
    call.args.is_empty() && call.attrs.is_empty() && ends(called, path, exact)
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

fn held(local: &Local) -> Option<String> {
    let init = local.init.as_ref().filter(|init| init.diverge.is_none())?;
    let bound = match &local.pat {
        Pat::Type(typed) => &*typed.pat,
        bound => bound,
    };
    let Pat::Ident(bound) = bound else {
        return None;
    };
    let plain = bound.by_ref.is_none() && bound.subpat.is_none();
    (plain && helper(&init.expr, &[HELPER], false)).then(|| name(&bound.ident))
}

/// `dropped` reads a statement `PATH(NAME);` with `PATH` ending in `drop` as the drop of `NAME`.
/// A tail call with no semicolon yields the callee's value, so in tail position `dropped` accepts
/// `drop`, `mem::drop`, `std::mem::drop` and `core::mem::drop`, a leading `::` on the `std` and
/// `core` paths and any generic arguments. Where `bound` holds, the file binds the name `drop`, and
/// `dropped` returns `None` for a tail `drop(NAME)`.
fn dropped(stmt: &Stmt, bound: bool) -> Option<String> {
    let Stmt::Expr(Expr::Call(call), semi) = stmt else {
        return None;
    };
    let (Expr::Path(called), Some(Expr::Path(dropped))) = (&*call.func, call.args.first()) else {
        return None;
    };
    let whole = call.args.len() == 1 && call.attrs.is_empty() && dropped.attrs.is_empty();
    let named = dropped
        .path
        .get_ident()
        .filter(|_| whole && dropped.qself.is_none())?;
    if !ends(called, &["drop"], false) {
        return None;
    }
    let steps = &called.path.segments;
    let step = |at: usize| name(&steps[at].ident);
    let rooted = called.path.leading_colon.is_some();
    let prelude = called.qself.is_none()
        && match steps.len() {
            1 => !rooted && !bound,
            2 => !rooted && step(0) == "mem",
            3 => matches!(step(0).as_str(), "std" | "core") && step(1) == "mem",
            _ => false,
        };
    (semi.is_some() || prelude).then(|| name(named))
}

#[derive(Default)]
struct Names(Vec<Ident>);

impl Names {
    fn holds(&self, named: &str) -> bool {
        self.0.iter().any(|ident| name(ident) == named)
    }
}

impl<'ast> Visit<'ast> for Names {
    fn visit_ident(&mut self, ident: &'ast Ident) {
        self.0.push(ident.clone());
    }

    fn visit_token_stream(&mut self, tokens: &'ast TokenStream) {
        idents(tokens.clone(), &mut self.0);
    }
}

/// `Bindings` holds the identifiers a `let` pattern binds and, apart, the identifiers that a field
/// under a `cfg` or `cfg_attr` attribute binds and those of the pattern's macro and verbatim parts.
#[derive(Default)]
struct Bindings(Names, Names);

fn gated(attrs: &[syn::Attribute]) -> bool {
    let gate = |attr: &syn::Attribute| {
        let named = attr.path().get_ident().map(name);
        matches!(named.as_deref(), Some("cfg" | "cfg_attr"))
    };
    attrs.iter().any(gate)
}

macro_rules! attributes {
    ($node:expr, $kind:ident: $($variant:ident)*) => {
        match $node {
            $($kind::$variant(node) => &node.attrs,)*
            _ => &[],
        }
    };
}

/// A false `cfg` removes a statement under a `cfg` or `cfg_attr` attribute, so `removable` holds
/// for such a statement. The parser keeps the outer attributes of an `Expr::Verbatim` or an
/// `Item::Verbatim` among its tokens; `removable` parses those leading `#[...]` tokens and holds
/// where they fail to parse.
fn removable(stmt: &Stmt) -> bool {
    use syn::Item;
    let attrs: &[syn::Attribute] = match stmt {
        Stmt::Local(local) => &local.attrs,
        Stmt::Macro(mac) => &mac.attrs,
        Stmt::Item(Item::Verbatim(tokens)) | Stmt::Expr(Expr::Verbatim(tokens), _) => {
            let leading = |input: syn::parse::ParseStream| {
                let attrs = input.call(syn::Attribute::parse_outer)?;
                input.parse::<TokenStream>().map(|_| attrs)
            };
            let attrs = leading.parse2(tokens.clone());
            return attrs.is_err() || attrs.is_ok_and(|attrs| gated(&attrs));
        }
        Stmt::Item(item) => attributes!(item, Item: Const Enum ExternCrate Fn ForeignMod Impl
            Macro Mod Static Struct Trait TraitAlias Type Union Use),
        Stmt::Expr(expr, _) => attributes!(expr, Expr: Array Assign Async Await Binary Block
            Break Call Cast Closure Const Continue Field ForLoop Group If Index Infer Let Lit Loop
            Macro Match MethodCall Paren Path Range RawAddr Reference Repeat Return Struct Try
            TryBlock Tuple Unary Unsafe While Yield),
    };
    gated(attrs)
}

impl<'ast> Visit<'ast> for Bindings {
    fn visit_pat_ident(&mut self, pat: &'ast syn::PatIdent) {
        self.0.0.push(pat.ident.clone());
        if let Some((_, pat)) = &pat.subpat {
            self.visit_pat(pat);
        }
    }

    fn visit_expr_macro(&mut self, mac: &'ast syn::ExprMacro) {
        self.1.visit_expr_macro(mac);
    }

    fn visit_token_stream(&mut self, tokens: &'ast TokenStream) {
        self.1.visit_token_stream(tokens);
    }

    fn visit_field_pat(&mut self, field: &'ast syn::FieldPat) {
        let mut inner = Bindings::default();
        inner.visit_pat(&field.pat);
        let Bindings(sure, opaque) = inner;
        let bound = if gated(&field.attrs) {
            &mut self.1
        } else {
            &mut self.0
        };
        bound.0.extend(sure.0);
        self.1.0.extend(opaque.0);
    }

    fn visit_attribute(&mut self, _: &'ast syn::Attribute) {}

    fn visit_block(&mut self, _: &'ast syn::Block) {}

    fn visit_expr(&mut self, _: &'ast Expr) {}

    fn visit_member(&mut self, _: &'ast syn::Member) {}

    fn visit_path(&mut self, _: &'ast syn::Path) {}

    fn visit_type(&mut self, _: &'ast syn::Type) {}
}

#[derive(Default)]
struct Dropping(bool);

impl<'ast> Visit<'ast> for Dropping {
    fn visit_item_fn(&mut self, item: &'ast syn::ItemFn) {
        self.0 |= name(&item.sig.ident) == "drop";
        visit::visit_item_fn(self, item);
    }

    fn visit_foreign_item_fn(&mut self, item: &'ast syn::ForeignItemFn) {
        self.0 |= name(&item.sig.ident) == "drop";
        visit::visit_foreign_item_fn(self, item);
    }

    fn visit_item_const(&mut self, item: &'ast syn::ItemConst) {
        self.0 |= name(&item.ident) == "drop";
        visit::visit_item_const(self, item);
    }

    fn visit_item_static(&mut self, item: &'ast syn::ItemStatic) {
        self.0 |= name(&item.ident) == "drop";
        visit::visit_item_static(self, item);
    }

    fn visit_foreign_item_static(&mut self, item: &'ast syn::ForeignItemStatic) {
        self.0 |= name(&item.ident) == "drop";
        visit::visit_foreign_item_static(self, item);
    }

    fn visit_item_struct(&mut self, item: &'ast syn::ItemStruct) {
        let constructed = matches!(item.fields, syn::Fields::Unnamed(_));
        self.0 |= constructed && name(&item.ident) == "drop";
        visit::visit_item_struct(self, item);
    }

    fn visit_use_name(&mut self, leaf: &'ast syn::UseName) {
        self.0 |= name(&leaf.ident) == "drop";
    }

    fn visit_use_rename(&mut self, leaf: &'ast syn::UseRename) {
        self.0 |= name(&leaf.rename) == "drop";
    }

    fn visit_pat_ident(&mut self, pat: &'ast syn::PatIdent) {
        self.0 |= name(&pat.ident) == "drop";
        visit::visit_pat_ident(self, pat);
    }

    fn visit_token_stream(&mut self, tokens: &'ast TokenStream) {
        let mut named = Names::default();
        named.visit_token_stream(tokens);
        self.0 |= named.holds("drop");
    }
}

#[derive(Default)]
struct Scan {
    /// The first start recognized at each identifier's position.
    found: BTreeMap<LineColumn, Start>,
    /// Each token level's words, and whether the level stands inside an attribute's brackets.
    levels: Vec<(Vec<String>, bool)>,
    places: BTreeMap<LineColumn, (usize, usize, Ident)>,
    bodies: Vec<(String, Guards, bool, bool)>,
    aliases: Vec<String>,
    blocks: usize,
    value: bool,
    strict: bool,
    /// A glob import among the file's tokens withholds the `syscall` number exemption.
    globbed: bool,
    /// The opening position of each [`attributed`] group.
    attributed: Vec<LineColumn>,
    /// Inside an `extern` block, the visitor treats the identifier after `fn` as a name token when
    /// `shape` returns `None`.
    foreign: bool,
    /// `own` holds inside an `impl` block whose self type [`Scan::spawner`] accepts, where `Self`
    /// names the spawner's type.
    own: bool,
    dropping: bool,
}

impl Scan {
    fn level(&mut self, tokens: TokenStream, tree: bool, attribute: bool) {
        let trees: Vec<TokenTree> = tokens.into_iter().collect();
        let level = self.levels.len();
        let words: Vec<String> = trees.iter().map(word).collect();
        let path = |at: usize| at > 1 && words[at - 2..at] == [":", ":"];
        let member = |at: usize| path(at) || tree && (at == 0 || words[at - 1] == ",");
        self.globbed |= (0..words.len()).any(|at| words[at] == "*" && member(at));
        let hash = |at: usize| at > 0 && words[at - 1] == "#";
        let marked = |at: usize| hash(at) || at > 0 && words[at - 1] == "!" && hash(at - 1);
        let behind = (0..words.len()).map(|at| (member(at), marked(at), words[at] == "(#"));
        let behind: Vec<(bool, bool, bool)> = behind.collect();
        for at in (0..words.len()).filter(|at| words[*at] == SPAWNER[2]) {
            let typed = words[..at]
                .iter()
                .rposition(|word| word == "=" || word == ";");
            let typed = typed.filter(|eq| *eq > 1 && words[*eq] == "=" && words[*eq - 2] == "type");
            let renamed = (words.get(at + 1).map(String::as_str) == Some("as")).then_some(at + 2);
            let alias = typed.map(|eq| eq - 1).or(renamed);
            self.aliases
                .extend(alias.and_then(|at| words.get(at)).cloned());
        }
        self.levels.push((words, attribute));
        for (place, tree) in trees.into_iter().enumerate() {
            match tree {
                TokenTree::Ident(ident) => {
                    drop(self.places.insert(at(&ident), (level, place, ident)))
                }
                TokenTree::Group(group) => {
                    let (member, marked, attributed) = behind[place];
                    let tree = member && group.delimiter() == Delimiter::Brace;
                    let bracketed = marked && group.delimiter() == Delimiter::Bracket;
                    if attributed {
                        self.attributed.push(group.span_open().start());
                    }
                    self.level(group.stream(), tree, attribute || bracketed);
                }
                TokenTree::Punct(_) | TokenTree::Literal(_) => {}
            }
        }
    }

    /// `attributed` holds for a call that has an argument with an outer attribute.
    fn attributed(&self, paren: &syn::token::Paren) -> bool {
        self.attributed.contains(&paren.span.open().start())
    }

    /// `spawner` holds for a qualified self type whose path ends in the spawner's type or in an
    /// alias of it, so `<crate::exact_child::ExactChild>::spawn` reads as a call of the spawner.
    fn spawner(&self, mut own: &syn::Type) -> bool {
        while let syn::Type::Paren(syn::TypeParen { elem, .. }) = own {
            own = elem;
        }
        let syn::Type::Path(own) = own else {
            return false;
        };
        let last = own.path.segments.last().map(|step| name(&step.ident));
        last.is_some_and(|last| {
            last == SPAWNER[2] || self.own && last == "Self" || self.aliases.contains(&last)
        })
    }

    fn entries(&mut self, module: &Ident, tree: &syn::UseTree) {
        match tree {
            syn::UseTree::Name(syn::UseName { ident })
            | syn::UseTree::Rename(syn::UseRename { ident, .. }) => {
                if name(ident) == ENTRY {
                    self.record(ident, ENTRY.to_owned(), false);
                } else if name(ident) == "self" && matches!(tree, syn::UseTree::Rename(_)) {
                    self.record(ident, format!("{} as", SPAWNER[1]), false);
                }
            }
            syn::UseTree::Glob(_) => self.record(module, format!("{}::*", SPAWNER[1]), false),
            syn::UseTree::Group(group) => {
                let items = group.items.iter();
                items.for_each(|item| self.entries(module, item));
            }
            syn::UseTree::Path(path) if name(&path.ident) == "self" => {
                self.entries(&path.ident, &path.tree);
            }
            syn::UseTree::Path(_) => {}
        }
    }

    fn marked(&self, call: &syn::ExprCall) -> Option<LineColumn> {
        let Some(Expr::Path(number)) = call.args.first() else {
            return None;
        };
        let number = at(&number.path.segments.last()?.ident);
        let words = self.levels[self.places.get(&number)?.0].0.join(" ");
        (words.strip_suffix(" ,").unwrap_or(&words) == MARK).then_some(number)
    }

    fn record(&mut self, ident: &Ident, token: String, creditable: bool) {
        let body = self.bodies.last();
        let open = body.filter(|(_, _, hushed, _)| !hushed);
        let live = open.and_then(|body| body.1.iter().rev().find(|guard| guard.1));
        let guard = live.filter(|_| creditable && !listed(FORKS, &token));
        let guard = guard.map(|guard| Credit::Guard(guard.0.clone()));
        self.credit(ident, token, guard);
    }

    fn credit(&mut self, ident: &Ident, token: String, credit: Option<Credit>) {
        let body = self.bodies.last();
        let function = body.map_or_else(String::new, |body| body.0.clone());
        let start = Start {
            line: at(ident).line,
            function,
            token,
            credit,
        };
        self.found.entry(at(ident)).or_insert(start);
    }

    fn body(&mut self, function: Option<&Ident>, visit: impl FnOnce(&mut Self)) {
        let outer = self.bodies.last().map(|body| body.0.clone());
        let function = function.map(name).or(outer).unwrap_or_default();
        self.bodies.push((function, Vec::new(), false, false));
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
            let called = self.bodies.last().is_some_and(|body| body.3);
            let outer = self.bodies.last_mut().map(|(_, guards, hushed, _)| {
                let outer = *hushed;
                for (guard, alive, _) in guards {
                    let named = *alive && names.holds(guard);
                    (*alive, *hushed) = (*alive && !named, *hushed || named);
                }
                outer
            });
            self.visit_stmt(stmt);
            if let (Some(outer), Some(body)) = (outer, self.bodies.last_mut()) {
                body.2 = outer;
            }
            if let (Some(base), Some(body)) = (base, self.bodies.last_mut()) {
                let mut own = body.1[base..].iter_mut();
                let mut kept = false;
                if let Stmt::Local(local) = stmt {
                    let mut bound = Bindings::default();
                    bound.visit_pat(&local.pat);
                    let Bindings(sure, opaque) = bound;
                    let named = |guard: &&mut (String, bool, bool)| {
                        sure.holds(&guard.0) || opaque.holds(&guard.0)
                    };
                    for guard in own.filter(named) {
                        if !gated(&local.attrs) && sure.holds(&guard.0) {
                            guard.0.clear();
                        } else {
                            kept |= guard.2;
                        }
                    }
                } else if let Stmt::Macro(mac) = stmt {
                    let mut named = Names::default();
                    named.visit_token_stream(&mac.mac.tokens);
                    kept = own.any(|guard| guard.2 && named.holds(&guard.0));
                } else if let Some(dropped) = dropped(stmt, self.dropping || self.globbed) {
                    own.filter(|guard| guard.0 == dropped)
                        .for_each(|guard| guard.2 = false);
                }
                let hold = (String::new(), false, true);
                if kept && !body.1[base..].contains(&hold) {
                    body.1.push(hold);
                }
            }
            if let Stmt::Local(local) = stmt
                && let (Some(base), Some(bound)) = (base, held(local))
                && let Some(body) = self.bodies.last_mut()
            {
                body.3 = called;
                let credits = guard(local).is_some();
                let kept = body.1[base..].iter_mut().find(|guard| guard.0 == bound);
                match kept.filter(|_| !credits) {
                    Some(kept) => kept.2 = true,
                    None => body.1.push((bound, credits, true)),
                }
            }
        }
        if let (Some(base), Some(body)) = (base, self.bodies.last_mut()) {
            let mut named = Names::default();
            for tail in block.stmts.iter().rev() {
                let open = match tail {
                    Stmt::Expr(_, semi) => semi.is_none(),
                    Stmt::Macro(tail) => tail.semi_token.is_none(),
                    Stmt::Local(_) | Stmt::Item(_) => false,
                };
                if open {
                    named.visit_stmt(tail);
                }
                if !removable(tail) {
                    break;
                }
            }
            let yielded = |guard: &(String, bool, bool)| guard.2 && named.holds(&guard.0);
            body.3 |= body.1[base..].iter().any(yielded);
            body.1.truncate(base);
        }
        self.blocks -= 1;
    }

    fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
        let Expr::Path(path) = &*call.func else {
            return visit::visit_expr_call(self, call);
        };
        let plain = !self.attributed(&call.paren_token);
        let mut read = false;
        if let Some(last) = path.path.segments.last() {
            let named = name(&last.ident);
            let [root, module, spawner] = SPAWNER;
            if let Some(body) = self.bodies.last_mut().filter(|_| named == HELPER) {
                body.3 = true;
            }
            let held =
                |body: &(String, Guards, bool, bool)| body.3 || body.1.iter().any(|guard| guard.2);
            let spawns = listed(SPAWNS, &named);
            let whole = if spawns {
                ends(path, &[root, module, spawner, &named], true)
            } else {
                ends(path, &[root, module, ENTRY], true)
            };
            let typed = |typed: &str| ends(path, &[typed, &named], false);
            let typed = typed(spawner) || self.aliases.iter().any(|alias| typed(alias));
            let typed = typed || self.own && ends(path, &["Self", &named], false);
            let own = path.qself.as_ref().is_some_and(|own| self.spawner(&own.ty));
            let entry = ends(path, &[module, ENTRY], false);
            let reports = spawns && (typed || own) || entry;
            read = whole || reports;
            if read {
                call.args.iter().for_each(|arg| self.visit_expr(arg));
            }
            let held = self.bodies.iter().any(held);
            let spawned = plain && !held && whole;
            let waits = (held || !plain) && reports;
            let number = named == "syscall" && !self.globbed && unlisted(call.args.first());
            let exact = plain && !self.globbed && ends(path, &["libc", "syscall"], true);
            let mark = exact.then(|| self.marked(call)).flatten();
            if spawned || waits {
                let credit = spawned.then_some(Credit::Spawner);
                self.credit(&last.ident, named.clone(), credit);
            }
            let exempt = plain && (named == HELPER || number || mark.is_some());
            if spawned || waits || exempt {
                self.places.remove(&at(&last.ident));
            }
            mark.and_then(|mark| self.places.remove(&mark));
        }
        visit::visit_expr_path(self, path);
        if !read {
            call.args.iter().for_each(|arg| self.visit_expr(arg));
        }
    }

    fn visit_expr_path(&mut self, path: &'ast syn::ExprPath) {
        self.value = true;
        for step in &path.path.segments {
            self.visit_ident(&step.ident);
        }
        self.value = false;
        visit::visit_expr_path(self, path);
    }

    /// The scan visits the attributes first, then the value and target in Rust's operand
    /// evaluation order.
    fn visit_expr_assign(&mut self, assign: &'ast syn::ExprAssign) {
        for attr in &assign.attrs {
            self.visit_attribute(attr);
        }
        self.visit_expr(&assign.right);
        self.visit_expr(&assign.left);
    }

    fn visit_expr_method_call(&mut self, call: &'ast syn::ExprMethodCall) {
        let method = name(&call.method);
        let attributed = self.attributed(&call.paren_token);
        if listed(METHODS, &method) && (call.args.is_empty() || attributed) {
            self.record(&call.method, format!(".{method}()"), !attributed);
        }
        visit::visit_expr_method_call(self, call);
    }

    fn visit_ident(&mut self, ident: &'ast Ident) {
        let Some((level, place, _)) = self.places.remove(&at(ident)) else {
            return;
        };
        let (words, attribute) = &self.levels[level];
        let declared = self.foreign && place > 0 && words[place - 1] == "fn";
        let token = shape(words, place, self.strict, *attribute);
        let (token, attribute) = (token.or_else(|| declared.then(|| name(ident))), *attribute);
        if let Some(token) = token {
            let creditable = !(self.strict || self.value || attribute) && token != HELPER;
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

    fn visit_use_path(&mut self, path: &'ast syn::UsePath) {
        if name(&path.ident) == SPAWNER[1] {
            self.entries(&path.ident, &path.tree);
        }
        visit::visit_use_path(self, path);
    }

    fn visit_use_rename(&mut self, leaf: &'ast syn::UseRename) {
        if name(&leaf.ident) == SPAWNER[1] {
            self.record(&leaf.ident, format!("{} as", SPAWNER[1]), false);
        }
        visit::visit_use_rename(self, leaf);
    }

    fn visit_type_param(&mut self, param: &'ast syn::TypeParam) {
        if name(&param.ident) == "libc" {
            self.record(&param.ident, "libc".to_owned(), false);
        }
        visit::visit_type_param(self, param);
    }

    fn visit_item(&mut self, item: &'ast syn::Item) {
        use syn::Item::{ExternCrate, ForeignMod, Impl, Type, Use, Verbatim};
        let used = |tree: &TokenTree| matches!(tree, TokenTree::Ident(word) if *word == "use");
        if let Verbatim(tokens) = item
            && tokens.clone().into_iter().any(|tree| used(&tree))
        {
            let mut found = Vec::new();
            idents(tokens.clone(), &mut found);
            let bound = found.iter().filter(|ident| name(ident) == "libc");
            bound.for_each(|ident| self.record(ident, "libc".to_owned(), false));
            // The item imports the helper where the helper's name is a leaf of its tree: the name
            // occupies the source-name position and ends its group or precedes `,`.
            let tree = tokens.clone().into_iter().skip_while(|tree| !used(tree));
            let mut imported = Vec::new();
            idents(tree.collect(), &mut imported);
            for ident in imported.iter().filter(|ident| name(ident) == HELPER) {
                let leaf = self
                    .places
                    .get(&at(ident))
                    .is_some_and(|(level, place, _)| {
                        let words = &self.levels[*level].0;
                        let next = words.get(*place + 1).map(String::as_str);
                        let renames = *place > 0 && words[*place - 1] == "as";
                        !renames && matches!(next, None | Some(","))
                    });
                if leaf {
                    self.places.remove(&at(ident));
                }
            }
        }
        let (outer, foreign, own) = (self.strict, self.foreign, self.own);
        self.strict |= matches!(item, Use(_) | ExternCrate(_) | Type(_) | ForeignMod(_));
        self.foreign = matches!(item, ForeignMod(_));
        self.own = matches!(item, Impl(item) if self.spawner(&item.self_ty));
        visit::visit_item(self, item);
        (self.strict, self.foreign, self.own) = (outer, foreign, own);
    }

    fn visit_foreign_item(&mut self, item: &'ast syn::ForeignItem) {
        if let syn::ForeignItem::Verbatim(tokens) = item {
            let mut found = Vec::new();
            idents(tokens.clone(), &mut found);
            found.iter().for_each(|ident| self.visit_ident(ident));
        }
        visit::visit_foreign_item(self, item);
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
