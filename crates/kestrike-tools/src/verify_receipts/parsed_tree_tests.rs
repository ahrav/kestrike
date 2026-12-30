//! The test compares the listing and regression readers with a `syn` walk of the checkout's
//! libtest targets. The walk parses whole module files and handles module paths, interpreter
//! lines, and sibling `include!` paths. [`cfg_holds`] weighs each `cfg` predicate.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use syn::punctuated::Punctuated;
use syn::{Attribute, Expr, Item, Lit, Meta, Token};

use super::items::Kind;
use super::lane::{Arch, LaneRoot, cfg_holds};
use super::lane_listings::libtest_roots;
use super::module_walk::ModuleWalk;
use super::witnesses::{LibtestRoot, libtest_root};
use crate::control_text::{cfg_formula, cfg_weigh, strictly_spliced};
use crate::json::Value;
use crate::selector::other_crate_tests::checkout_with_tools_lists;
use crate::selector::{CATALOG, INVENTORY, REGISTRY, load_inventory};

/// `Held` combines the `cfg` predicates enclosing a declaration for one build.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Held {
    Built,
    LeftOut,
    Undecided(String),
}

impl Held {
    fn under(&self, next: &Result<bool, String>) -> Self {
        match (self, next) {
            (Self::LeftOut, _) | (_, Ok(false)) => Self::LeftOut,
            (Self::Undecided(why), _) => Self::Undecided(why.clone()),
            (Self::Built, Ok(true)) => Self::Built,
            (Self::Built, Err(why)) => Self::Undecided(why.clone()),
        }
    }

    fn beside(&self, other: &Self) -> Self {
        match (self, other) {
            (Self::Built, _) | (_, Self::Built) => Self::Built,
            (Self::Undecided(why), _) | (_, Self::Undecided(why)) => Self::Undecided(why.clone()),
            _ => Self::LeftOut,
        }
    }

    fn words(&self) -> String {
        match self {
            Self::Built => "built".to_owned(),
            Self::LeftOut => "left out".to_owned(),
            Self::Undecided(why) => format!("undecided ({why})"),
        }
    }
}

#[derive(Clone, Debug)]
struct Place {
    file: PathBuf,
    line: usize,
    form: String,
}

#[derive(Clone, Debug)]
struct Named {
    held: [Held; 2],
    place: Place,
}

#[derive(Debug)]
struct FileScope {
    file: PathBuf,
    inline: Vec<String>,
    never: bool,
    tests: BTreeMap<String, usize>,
}

#[derive(Default)]
struct Found {
    modules: BTreeMap<String, Named>,
    tests: BTreeMap<String, Named>,
    files: HashMap<String, PathBuf>,
    scopes: Vec<FileScope>,
    refused: Vec<String>,
}

struct Parsed {
    path: PathBuf,
    lines: Vec<String>,
    tree: syn::File,
    moved: (usize, usize),
}

impl Parsed {
    fn line(&self, line: usize) -> usize {
        let (first, added) = self.moved;
        if line < first {
            line
        } else {
            line.saturating_sub(added).max(first)
        }
    }

    fn form(&self, from: usize, to: usize) -> String {
        let lines = self.lines.iter().skip(from.saturating_sub(1));
        let held: Vec<&str> = lines
            .take(to.saturating_sub(from) + 1)
            .map(|line| line.trim())
            .collect();
        let mut form = held.join(" / ");
        if form.len() > 240 {
            let cut = (0..=240).rev().find(|&at| form.is_char_boundary(at));
            form.truncate(cut.unwrap_or(0));
            form.push_str(" ...");
        }
        form
    }
}

#[derive(Default)]
struct Run {
    cfgs: Vec<String>,
    test: bool,
    path: Option<String>,
    never: bool,
    first: Option<usize>,
}

fn plain(tokens: &proc_macro2::TokenStream) -> String {
    tokens.to_string().split_whitespace().collect()
}

fn last_is(meta: &Meta, name: &str) -> bool {
    let last = meta.path().segments.last();
    last.is_some_and(|segment| segment.ident == name)
}

fn outside(attribute: &Attribute) -> Option<&'static str> {
    let Meta::List(list) = &attribute.meta else {
        let marker = last_is(&attribute.meta, "test");
        return marker.then_some("a test marker other than the whole #[test]");
    };
    if list.path.is_ident("cfg_attr") {
        let parts = list.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated);
        let gates = |meta: &Meta| {
            let named = ["cfg", "cfg_attr", "path", "test"];
            named.iter().any(|name| last_is(meta, name))
        };
        return match parts {
            Ok(parts) if !parts.iter().skip(1).any(gates) => None,
            _ => Some("a cfg_attr that applies a cfg, a path or a test marker"),
        };
    }
    last_is(&attribute.meta, "test").then_some("a test marker other than the whole #[test]")
}

fn run(attributes: &[Attribute], refused: &mut Vec<(usize, &'static str)>) -> Run {
    let mut read = Run::default();
    for attribute in attributes {
        let line = attribute.pound_token.spans[0].start().line;
        read.first.get_or_insert(line);
        let outer = matches!(attribute.style, syn::AttrStyle::Outer);
        match &attribute.meta {
            Meta::Path(path) if path.is_ident("test") && outer => read.test = true,
            Meta::List(list) if list.path.is_ident("cfg") => {
                let written = plain(&list.tokens);
                read.never |= written == "any()" || written == "false";
                read.cfgs.push(list.tokens.to_string());
            }
            Meta::NameValue(pair) if pair.path.is_ident("path") => match &pair.value {
                Expr::Lit(value) => match &value.lit {
                    Lit::Str(text) if read.path.is_none() => read.path = Some(text.value()),
                    Lit::Str(_) => {}
                    _ => refused.push((line, "a path attribute whose value is no string")),
                },
                _ => refused.push((line, "a path attribute whose value is no string")),
            },
            _ => refused.extend(outside(attribute).map(|why| (line, why))),
        }
    }
    read
}

fn listed(written: &str) -> String {
    match written.strip_prefix("r#") {
        Some(word) if syn::parse_str::<syn::Ident>(word).is_ok() => word.to_owned(),
        _ => written.to_owned(),
    }
}

fn joined(names: &[String], name: &str) -> String {
    let mut id = names.join("::");
    if !id.is_empty() {
        id.push_str("::");
    }
    id.push_str(name);
    id
}

fn note(names: &mut BTreeMap<String, Named>, id: String, held: [Held; 2], place: Place) {
    match names.get_mut(&id) {
        Some(named) => {
            let both = [0, 1].map(|arch| named.held[arch].beside(&held[arch]));
            if !named.held.contains(&Held::Built) && held.contains(&Held::Built) {
                named.place = place;
            }
            named.held = both;
        }
        None => {
            names.insert(id, Named { held, place });
        }
    }
}

#[derive(Clone)]
struct Position {
    names: Vec<String>,
    file: Rc<Parsed>,
    inline: Vec<String>,
    directory: PathBuf,
    relative: Option<String>,
    held: [Held; 2],
    never: bool,
}

struct Walker<'t> {
    top: &'t Path,
    files: HashMap<PathBuf, Option<Rc<Parsed>>>,
    truths: HashMap<String, [Result<bool, String>; 2]>,
}

impl<'t> Walker<'t> {
    fn new(top: &'t Path) -> Self {
        Self {
            top,
            files: HashMap::new(),
            truths: HashMap::new(),
        }
    }

    fn shown(&self, path: &Path) -> String {
        shown(self.top, path)
    }

    fn below(&mut self, held: &[Held; 2], cfgs: &[String]) -> [Held; 2] {
        let mut held = held.clone();
        for predicate in cfgs {
            let truth = self.truths.entry(predicate.clone()).or_insert_with(|| {
                let weighed = |arch| cfg_holds("kestrike", predicate, arch);
                Arch::LANE.map(|arch| weighed(arch).map_err(|fault| fault.reason().to_string()))
            });
            held = [0, 1].map(|arch| held[arch].under(&truth[arch]));
        }
        held
    }

    fn parsed(&mut self, path: &Path) -> Result<Option<Rc<Parsed>>, String> {
        if let Some(known) = self.files.get(path) {
            return Ok(known.clone());
        }
        let read = self.read(path)?;
        self.files.insert(path.to_owned(), read.clone());
        Ok(read)
    }

    fn read(&self, path: &Path) -> Result<Option<Rc<Parsed>>, String> {
        if !fs::metadata(path).is_ok_and(|status| status.is_file()) {
            return Ok(None);
        }
        let shown = self.shown(path);
        let unread = |error: &dyn std::fmt::Display| {
            format!("{shown}: the parser's walk reads no source text here ({error})")
        };
        let raw = fs::read_to_string(path).map_err(|error| unread(&error))?;
        let raw = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
        let raw = raw.replace("\r\n", "\n");
        let text = strictly_spliced(raw.clone(), path).map_err(|error| unread(&error))?;
        let same = raw.lines().zip(text.lines());
        let first = same.take_while(|(before, after)| before == after).count() + 1;
        let added = text.lines().count().saturating_sub(raw.lines().count());
        let cut = ra_ap_rustc_lexer::strip_shebang(&text).unwrap_or(0);
        let code = format!("{}{}", " ".repeat(cut), &text[cut..]);
        let tree = syn::parse_file(&code).map_err(|error| {
            let line = error.span().start().line;
            format!(
                "{shown}:{line}: the parser reads no Rust file here ({error}): write the file \
                 so that it parses as one module's items"
            )
        })?;
        Ok(Some(Rc::new(Parsed {
            path: path.to_owned(),
            lines: text.lines().map(str::to_owned).collect(),
            tree,
            moved: (if added == 0 { usize::MAX } else { first }, added),
        })))
    }

    fn sentence(&self, file: &Parsed, line: usize, why: &str) -> String {
        format!(
            "{}:{}: the declaration here holds {why}, which the readers and the parser's walk \
             take no reading from: write the cfg, the path and #[test] as direct attributes",
            self.shown(&file.path),
            file.line(line)
        )
    }

    fn target(&mut self, root: &LibtestRoot) -> Found {
        let mut found = Found::default();
        let source = root.source().to_owned();
        let file = match self.parsed(&source) {
            Ok(Some(file)) => file,
            Ok(None) => {
                let shown = self.shown(&source);
                found
                    .refused
                    .push(format!("{shown}: the root is no regular file"));
                return found;
            }
            Err(sentence) => {
                found.refused.push(sentence);
                return found;
            }
        };
        let mut refused = Vec::new();
        let inner = run(&file.tree.attrs, &mut refused);
        for (line, why) in refused {
            found.refused.push(self.sentence(&file, line, why));
        }
        let held = self.below(&[Held::Built, Held::Built], &inner.cfgs);
        let at = Position {
            names: Vec::new(),
            directory: source.parent().unwrap_or(&source).to_owned(),
            file,
            inline: Vec::new(),
            relative: None,
            held,
            never: inner.never,
        };
        found.files.insert(String::new(), source);
        let file = Rc::clone(&at.file);
        self.items(&mut found, &at, &file.tree.items, 0);
        found
    }

    fn items(&mut self, found: &mut Found, at: &Position, items: &[Item], depth: usize) {
        let mut tests = BTreeMap::new();
        for item in items {
            let mut refused = Vec::new();
            match item {
                Item::Fn(function) => {
                    let read = run(&function.attrs, &mut refused);
                    let line = function.sig.ident.span().start().line;
                    if read.test {
                        let written = function.sig.ident.to_string();
                        let id = joined(&at.names, &listed(&written));
                        let held = self.below(&at.held, &read.cfgs);
                        let place = Place {
                            file: at.file.path.clone(),
                            line: at.file.line(line),
                            form: at.file.form(read.first.unwrap_or(line), line),
                        };
                        note(&mut found.tests, id, held, place);
                        if !read.never {
                            tests.insert(written, at.file.line(line));
                        }
                    }
                }
                Item::Mod(module) => self.module(found, at, module, &mut refused, depth),
                Item::Macro(call) if last_is_include(call) => {
                    self.included(found, at, call, depth);
                }
                Item::Macro(call) => {
                    let mut marked = Vec::new();
                    marked_in(call.mac.tokens.clone(), &mut marked);
                    for (name, line) in marked {
                        tests.insert(name, at.file.line(line));
                    }
                }
                _ => {}
            }
            for (line, why) in refused {
                found.refused.push(self.sentence(&at.file, line, why));
            }
        }
        found.scopes.push(FileScope {
            file: at.file.path.clone(),
            inline: at.inline.clone(),
            never: at.never,
            tests,
        });
    }

    fn module(
        &mut self,
        found: &mut Found,
        at: &Position,
        module: &syn::ItemMod,
        refused: &mut Vec<(usize, &'static str)>,
        depth: usize,
    ) {
        let read = run(&module.attrs, refused);
        let line = module.ident.span().start().line;
        let written = module.ident.to_string();
        let word = written.strip_prefix("r#").unwrap_or(&written).to_owned();
        let id = joined(&at.names, &listed(&written));
        let names: Vec<String> = id.split("::").map(str::to_owned).collect();
        let held = self.below(&at.held, &read.cfgs);
        let mut place = Place {
            file: at.file.path.clone(),
            line: at.file.line(line),
            form: at.file.form(read.first.unwrap_or(line), line),
        };
        if depth >= 128 {
            let why = "a module nested 128 deep";
            found.refused.push(self.sentence(&at.file, line, why));
            return;
        }
        let base = at
            .relative
            .iter()
            .fold(at.directory.clone(), |directory, name| directory.join(name));
        if let Some((_, items)) = &module.content {
            let directory = match &read.path {
                Some(path) => at.directory.join(path),
                None => base.join(&word),
            };
            let mut inline = at.inline.clone();
            inline.push(written);
            let next = Position {
                names,
                file: Rc::clone(&at.file),
                inline,
                directory,
                relative: None,
                held: held.clone(),
                never: at.never || read.never,
            };
            found.files.entry(id.clone()).or_insert(place.file.clone());
            note(&mut found.modules, id, held, place);
            self.items(found, &next, items, depth + 1);
            return;
        }
        let places: Vec<(PathBuf, Option<String>)> = match &read.path {
            Some(path) => vec![(at.directory.join(path), None)],
            None => vec![
                (base.join(format!("{word}.rs")), Some(word.clone())),
                (base.join(&word).join("mod.rs"), None),
            ],
        };
        let mut files = Vec::new();
        for (path, relative) in places {
            match self.parsed(&path) {
                Ok(Some(file)) => files.push((file, relative)),
                Ok(None) => {}
                Err(sentence) => found.refused.push(sentence),
            }
        }
        let [(file, relative)] = files.as_slice() else {
            let built = held.contains(&Held::Built);
            if built || !files.is_empty() {
                let why = "a module with no file or with two";
                found.refused.push(self.sentence(&at.file, line, why));
            }
            note(&mut found.modules, id, held, place);
            return;
        };
        let mut inner_refused = Vec::new();
        let inner = run(&file.tree.attrs, &mut inner_refused);
        for (line, why) in inner_refused {
            found.refused.push(self.sentence(file, line, why));
        }
        let held = self.below(&held, &inner.cfgs);
        if let Some(head) = file.lines.first().filter(|head| head.starts_with('#')) {
            let shown = self.shown(&file.path);
            place
                .form
                .push_str(&format!(" / with the file {shown}, which opens `{head}`"));
        }
        let next = Position {
            names,
            file: Rc::clone(file),
            inline: Vec::new(),
            directory: file.path.parent().unwrap_or(&file.path).to_owned(),
            relative: relative.clone(),
            held: held.clone(),
            never: inner.never,
        };
        found.files.entry(id.clone()).or_insert(file.path.clone());
        note(&mut found.modules, id, held, place);
        self.items(found, &next, &file.tree.items, depth + 1);
    }

    fn included(&mut self, found: &mut Found, at: &Position, call: &syn::ItemMacro, depth: usize) {
        let Ok(name) = call.mac.parse_body::<syn::LitStr>() else {
            return;
        };
        let line = call.mac.bang_token.span.start().line;
        let mut refused = Vec::new();
        let read = run(&call.attrs, &mut refused);
        for (line, why) in refused {
            found.refused.push(self.sentence(&at.file, line, why));
        }
        let beside = at.file.path.parent().unwrap_or(&at.file.path);
        let path = beside.join(name.value());
        let file = match self.parsed(&path) {
            Ok(Some(file)) if depth < 128 => file,
            Ok(_) => {
                let why = "an include of a file the walk reads no items from";
                found.refused.push(self.sentence(&at.file, line, why));
                return;
            }
            Err(sentence) => {
                let shown = self.shown(&at.file.path);
                let from = format!("{shown}:{} includes it", at.file.line(line));
                found.refused.push(format!("{sentence} ({from})"));
                return;
            }
        };
        let next = Position {
            names: at.names.clone(),
            directory: path.parent().unwrap_or(&path).to_owned(),
            file: Rc::clone(&file),
            inline: Vec::new(),
            relative: None,
            held: self.below(&at.held, &read.cfgs),
            never: false,
        };
        self.items(found, &next, &file.tree.items, depth + 1);
    }
}

fn last_is_include(call: &syn::ItemMacro) -> bool {
    let last = call.mac.path.segments.last();
    last.is_some_and(|segment| segment.ident == "include")
}

/// `marked_in` collects the name and line of each `fn` in a macro's input that follows a
/// `#[test]` among its attributes.
fn marked_in(tokens: proc_macro2::TokenStream, found: &mut Vec<(String, usize)>) {
    use proc_macro2::{Delimiter, TokenTree};
    let trees: Vec<TokenTree> = tokens.into_iter().collect();
    let mut marked = false;
    let mut at = 0;
    while let Some(tree) = trees.get(at) {
        at += 1;
        match tree {
            TokenTree::Punct(punct) if punct.as_char() == '#' => match trees.get(at) {
                Some(TokenTree::Group(group)) if group.delimiter() == Delimiter::Bracket => {
                    marked |= group.stream().to_string() == "test";
                    at += 1;
                }
                _ => marked = false,
            },
            TokenTree::Ident(word) if word == "fn" => {
                if let (true, Some(TokenTree::Ident(name))) = (marked, trees.get(at)) {
                    found.push((name.to_string(), name.span().start().line));
                }
                marked = false;
            }
            TokenTree::Ident(word) => {
                let qualifiers = ["pub", "const", "async", "unsafe", "extern"];
                marked &= qualifiers.iter().any(|qualifier| word == qualifier);
            }
            TokenTree::Group(group) => {
                marked &= group.delimiter() == Delimiter::Parenthesis;
                marked_in(group.stream(), found);
            }
            TokenTree::Literal(_) => {}
            TokenTree::Punct(_) => marked = false,
        }
    }
}

fn shown(top: &Path, path: &Path) -> String {
    let below = path.strip_prefix(top).unwrap_or(path);
    below.display().to_string()
}

fn line_of(file: &Path, words: &str) -> usize {
    let text = fs::read_to_string(file).unwrap_or_default();
    let at = text.lines().position(|line| line.contains(words));
    at.map_or(1, |at| at + 1)
}

fn hashed(parts: &[&str]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for byte in parts.iter().flat_map(|part| part.bytes().chain([0])) {
        hash = (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

fn owner(id: &str, buckets: usize) -> usize {
    let key: Vec<&str> = id.splitn(3, "::").take(2).collect();
    (hashed(&key) % buckets as u64) as usize
}

const ADVICE: &str = "write each attribute on a line of its own above a header that starts its \
                      line with `fn`, `mod` or `pub`, or add the form to the reader with a \
                      case of its own";

const NO_VALUE: &str = ", which the workspace lane's build declares no value for";

fn fails_without(krate: &str, why: &str, words: &str, option: &str, arch: Arch) -> bool {
    let predicate = why.strip_prefix("cfg(");
    let predicate = predicate.and_then(|rest| rest.strip_suffix(words)?.strip_suffix(')'));
    let Some(formula) = predicate.and_then(|predicate| cfg_formula(predicate).ok()) else {
        return false;
    };
    let mut keyed = false;
    let held = |name: &str, value: Option<&str>| match value {
        None if name == option => Some(false),
        None => cfg_holds(krate, name, arch).ok(),
        Some(_) if name == option => {
            keyed = true;
            None
        }
        Some(value) => cfg_holds(krate, &format!("{name} = {value:?}"), arch).ok(),
    };
    match cfg_weigh(&formula, held) {
        Some(holds) => !holds,
        None => keyed,
    }
}

struct Job<'a> {
    krate: &'a str,
    target: &'a str,
    found: &'a Found,
    bucket: usize,
    buckets: usize,
}

impl Job<'_> {
    fn mine(&self, id: &str) -> bool {
        owner(id, self.buckets) == self.bucket
    }
}

/// `lane_differences` reports disagreements per architecture and skips descendants of a
/// disputed module.
fn lane_differences(
    top: &Path,
    job: &Job<'_>,
    accepted: &[(&str, &str)],
) -> (Vec<String>, Vec<usize>, usize) {
    let root = libtest_root(top, job.krate, job.target).expect("the target is rooted");
    let lane = root.lane();
    let found = job.found;
    let (mut out, mut used, mut owned) = (Vec::new(), Vec::new(), 0);
    let mut modules: Vec<(&String, &Named)> = found.modules.iter().collect();
    modules.sort_by_key(|(id, _)| id.matches("::").count());
    let modules = modules.into_iter().map(|named| (true, named));
    let names: Vec<(bool, (&String, &Named))> = modules
        .chain(found.tests.iter().map(|named| (false, named)))
        .collect();
    for (index, arch) in Arch::LANE.into_iter().enumerate() {
        let on = format!("of {}/{} on {}", job.krate, job.target, arch.name());
        let mut apart: Vec<String> = Vec::new();
        let mut agreed = HashSet::new();
        for &(module, (id, named)) in &names {
            let mine = job.mine(id);
            owned += usize::from(mine);
            let outer = module && !id.contains("::");
            if !(mine || outer) || apart.iter().any(|prefix| id.starts_with(prefix.as_str())) {
                continue;
            }
            let kind = if module { "module" } else { "test" };
            let place = &named.place;
            let at = format!("{}:{}", shown(top, &place.file), place.line);
            let held = &named.held[index];
            let declared = format!(
                "the parser finds it {}, declared as `{}`",
                held.words(),
                place.form
            );
            let sentence = match (held, lane.lane_compiles(id, arch, module)) {
                (Held::Built, Ok(true)) => {
                    agreed.insert((module, id.as_str()));
                    continue;
                }
                (Held::LeftOut, Ok(false)) => continue,
                (_, Err(fault)) => {
                    let reason = fault.reason().to_string();
                    let row = accepted.iter().position(|(option, _)| {
                        let words = format!(" names {option}{NO_VALUE}");
                        let left_out = matches!(held, Held::Undecided(why) if why.ends_with(&words)
                            && fails_without(job.krate, why, &words, option, arch));
                        left_out && reason.ends_with(&words)
                    });
                    used.extend(row.filter(|_| mine));
                    row.is_none().then(|| {
                        format!(
                            "{at}: the listing reader refuses the {kind} {id} {on} ({reason}), \
                             and {declared}: {ADVICE}, or name the option in REFUSED with the \
                             reason"
                        )
                    })
                }
                (_, Ok(read)) => {
                    let read = if read { "built" } else { "left out" };
                    Some(format!(
                        "{at}: the listing reader reads the {kind} {id} {on} as {read}, and \
                         {declared}: {ADVICE}"
                    ))
                }
            };
            if module {
                apart.push(format!("{id}::"));
            }
            out.extend(sentence.filter(|_| mine));
        }
        out.extend(read_as_built(
            top,
            job,
            &lane,
            (index, arch, &on),
            &agreed,
            &mut apart,
        ));
    }
    (out, used, owned)
}

fn read_as_built(
    top: &Path,
    job: &Job<'_>,
    lane: &LaneRoot<'_>,
    (index, arch, on): (usize, Arch, &str),
    agreed: &HashSet<(bool, &str)>,
    apart: &mut Vec<String>,
) -> Vec<String> {
    let found = job.found;
    let mut out = Vec::new();
    let mut pending = vec![Vec::<String>::new()];
    while let Some(names) = pending.pop() {
        let parts: Vec<&str> = names.iter().map(String::as_str).collect();
        let Ok(Some(scope)) = lane.scope_views(&parts, arch) else {
            continue;
        };
        for (kind, name, _) in scope.items().listed_index() {
            let module = kind == Kind::Mod;
            let id = joined(&names, name);
            let below = || names.iter().cloned().chain([name.to_owned()]).collect();
            let known = if module { &found.modules } else { &found.tests };
            let named = known.get(&id);
            let parsed = named.is_some_and(|named| named.held[index] == Held::Built);
            let mine = job.mine(&id);
            if !mine && !(module && names.is_empty() && parsed) {
                continue;
            }
            let built = agreed.contains(&(module, id.as_str()))
                || matches!(lane.lane_compiles(&id, arch, module), Ok(true));
            if !built {
                continue;
            }
            if parsed {
                pending.extend(module.then(below));
                continue;
            }
            if apart.iter().any(|prefix| id.starts_with(prefix.as_str())) {
                continue;
            }
            let (kind, word) = if module {
                ("module", "mod")
            } else {
                ("test", "fn")
            };
            let (at, parsed) = match named {
                Some(named) => (
                    format!("{}:{}", shown(top, &named.place.file), named.place.line),
                    format!(
                        "finds it {}, declared as `{}`",
                        named.held[index].words(),
                        named.place.form
                    ),
                ),
                None => {
                    let file = found.files.get(&names.join("::"));
                    let file = file.cloned().unwrap_or_default();
                    let line = line_of(&file, &format!("{word} {name}"));
                    (
                        format!("{}:{line}", shown(top, &file)),
                        format!("finds no {kind} of that name in the scope"),
                    )
                }
            };
            out.push(format!(
                "{at}: the listing reader reads the {kind} {id} {on} as built, and the parser \
                 {parsed}: {ADVICE}"
            ));
            if module {
                apart.push(format!("{id}::"));
            }
        }
    }
    out
}

type Scopes = BTreeMap<(PathBuf, Vec<String>), (bool, BTreeMap<String, usize>)>;

fn regression_differences(top: &Path, scopes: &Scopes, bucket: u64, buckets: u64) -> Vec<String> {
    let walk = ModuleWalk::new(top);
    let mut out = Vec::new();
    for ((file, inline), (never, tests)) in scopes {
        let path = shown(top, file);
        if hashed(&[&path]) % buckets != bucket {
            continue;
        }
        let names: Vec<&str> = inline.iter().map(String::as_str).collect();
        let within = if inline.is_empty() {
            "the file's own scope".to_owned()
        } else {
            format!("the inline module {}", inline.join("::"))
        };
        let taken = || {
            let ways = walk.module_walks(file, &names, true)?;
            let read = walk.read(file)?;
            let mut taken = BTreeSet::new();
            for way in &ways {
                let scope = way.scope();
                for (kind, name, items) in read.items().index() {
                    let inside = |item: &super::items::Item| scope.contains(&item.span().start);
                    if kind == Kind::Fn
                        && items.iter().any(inside)
                        && !walk.scope_tests(way, name, false)?.is_empty()
                    {
                        taken.insert(name.to_owned());
                    }
                }
            }
            Ok::<_, super::fault::Fault>(taken)
        };
        let taken = match taken() {
            Ok(taken) => taken,
            Err(fault) => {
                out.push(format!(
                    "{path}:1: the regression reader reads no scope for {within} ({}), and the \
                     parser reads the file: write the file in a form the reader takes",
                    fault.reason()
                ));
                continue;
            }
        };
        for (name, line) in tests {
            if !*never && !taken.contains(name) {
                out.push(format!(
                    "{path}:{line}: the regression reader finds no #[test] fn {name} in \
                     {within}, and the parser finds one: write `#[test]` alone on a line above \
                     the function's header, or add the form to the reader with a case of its own"
                ));
            }
        }
        for name in &taken {
            if *never || !tests.contains_key(name) {
                let line = line_of(file, &format!("fn {name}"));
                out.push(format!(
                    "{path}:{line}: the regression reader takes fn {name} in {within} for a \
                     #[test] function, and the parser finds no function of that name with a \
                     direct #[test] there: move the line `#[test]` out of the text above that \
                     header, or correct the reader with a case of its own"
                ));
            }
        }
    }
    out
}

fn required(inventory: &Value, krate: &str, target: &str) -> Vec<String> {
    let mut at = inventory;
    for name in ["ordinary", krate, "required", target, "tests"] {
        let Value::Object(members) = at else {
            return Vec::new();
        };
        let Some(next) = members.get(name) else {
            return Vec::new();
        };
        at = next;
    }
    let Value::Array(items) = at else {
        return Vec::new();
    };
    let texts = items.iter().filter_map(|item| match item {
        Value::String(text) => text.to_str().map(str::to_owned),
        _ => None,
    });
    texts.collect()
}

struct Compared {
    differences: Vec<String>,
    targets: usize,
    files: usize,
    modules: usize,
    tests: usize,
    scopes: usize,
    names: usize,
    required: usize,
}

const BUCKETS: usize = 8;

fn compared(top: &Path, inventory: &Value, anchors: &Value, accepted: &[(&str, &str)]) -> Compared {
    let roots = libtest_roots(top, inventory).expect("the inventory's targets are rooted");
    let mut walker = Walker::new(top);
    let mut out = Vec::new();
    let mut founds = Vec::new();
    let mut scopes = Scopes::new();
    let mut required_tests = 0;
    for (krate, target, root) in &roots {
        let mut found = walker.target(root);
        out.append(&mut found.refused);
        for test in required(anchors, krate, target) {
            required_tests += 1;
            if !found.tests.contains_key(&test) {
                out.push(format!(
                    "{}:1: the parser's walk from this root finds no test {test}, which the \
                     inventory requires of {krate}/{target}: declare the test as a function \
                     with a direct #[test] in a module the root declares",
                    walker.shown(root.source())
                ));
            }
        }
        for scope in std::mem::take(&mut found.scopes) {
            let merged = scopes.entry((scope.file, scope.inline));
            let (never, held) = merged.or_insert((true, BTreeMap::new()));
            *never &= scope.never;
            if !scope.never {
                held.extend(scope.tests);
            }
        }
        founds.push((krate.as_str(), target.as_str(), found));
    }
    let jobs: Vec<Job<'_>> = founds
        .iter()
        .flat_map(|(krate, target, found)| {
            let buckets = if found.tests.len() < 1000 { 1 } else { BUCKETS };
            (0..buckets).map(move |bucket| Job {
                krate,
                target,
                found,
                bucket,
                buckets,
            })
        })
        .collect();
    let mut used = HashSet::new();
    let mut names = 0;
    std::thread::scope(|threads| {
        let lanes: Vec<_> = jobs
            .iter()
            .map(|job| threads.spawn(move || lane_differences(top, job, accepted)))
            .collect();
        let scopes = &scopes;
        let regressions: Vec<_> = (0..BUCKETS as u64)
            .map(|bucket| {
                threads.spawn(move || regression_differences(top, scopes, bucket, BUCKETS as u64))
            })
            .collect();
        for lane in lanes {
            let (differences, rows, owned) = lane.join().expect("the lane's comparison ends");
            names += owned;
            out.extend(differences);
            used.extend(rows);
        }
        for regression in regressions {
            out.extend(regression.join().expect("the regression comparison ends"));
        }
    });
    for (row, (option, _)) in accepted.iter().enumerate() {
        if !used.contains(&row) {
            out.push(format!(
                "REFUSED names the option {option}, and the listing reader refuses no name the \
                 parser finds under it: take the row out"
            ));
        }
    }
    out.sort();
    out.dedup();
    Compared {
        differences: out,
        targets: roots.len(),
        files: walker.files.values().flatten().count(),
        modules: founds.iter().map(|(_, _, found)| found.modules.len()).sum(),
        tests: founds.iter().map(|(_, _, found)| found.tests.len()).sum(),
        scopes: scopes.len(),
        names,
        required: required_tests,
    }
}

const REFUSED: &[(&str, &str)] = &[
    (
        "kani",
        "the kani lane sets it for a build of the library with no test target",
    ),
    // Two parts, since the closed-gates rule admits the whole name in its listed files alone.
    (
        concat!("kestrike_", "lab"),
        "the lab lane passes it on its command line",
    ),
    (
        "kestrike_tsan",
        "the build script of kestrike sets it for a build under thread sanitizer",
    ),
    (
        "spdk_sys_ena_probe_marked",
        "the build script of spdk-sys sets it where the linked ENA driver defines the probe's mark",
    ),
    (
        "spdk_sys_ena_start_marked",
        "the build script of spdk-sys sets it where the linked ENA driver defines the start's mark",
    ),
    (
        "target_feature",
        "the compiler sets it from the target and its flags, which the lane's build leaves unread",
    ),
];

#[test]
fn the_readers_read_each_module_file_of_the_checkout_as_a_parser_does() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let (inventory, _) = checkout_with_tools_lists();
    let committed = [INVENTORY, REGISTRY, CATALOG].map(|file| top.join(file));
    let committed = load_inventory(&committed[0], &committed[1], &committed[2])
        .expect("the checkout's inventory loads");
    let read = compared(&top, &inventory, &committed, REFUSED);
    println!(
        "{} targets, {} files, {} modules, {} tests, {} scopes",
        read.targets, read.files, read.modules, read.tests, read.scopes
    );
    assert_eq!(read.names, 2 * (read.modules + read.tests));
    assert!(read.required > 0, "the inventory requires a test");
    let first: Vec<&str> = read
        .differences
        .iter()
        .map(String::as_str)
        .take(40)
        .collect();
    assert!(
        read.differences.is_empty(),
        "{} differences, the first of them:\n{}",
        read.differences.len(),
        first.join("\n")
    );
}
