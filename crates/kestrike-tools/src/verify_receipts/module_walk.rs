//! The ways a module path leads from a root file to a scope, with the `cfg` predicates on each
//! way. A name is a `mod` item its scope declares directly, itself or through a file it includes
//! with `include!`: an inline block, or a file at a place rustc looks for it. The walk reads every
//! file through [`crate_source`] under the walk's directory. The walk caches successful reads by
//! path spelling, and a module path holds at most [`WALK_NAMES`] names.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::convert::Infallible;
use std::fs;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::LazyLock;

use regex::Regex;

use super::fault::Fault;
use super::items::{ATTRIBUTE, Item, Items, Kind, UNBUILT};
use super::lane::weighed;
use super::shared::spelled;
use super::source::{Source, crate_source};
use crate::classes::{SPACE, compiled, is_word};
use crate::control_text::{cfg_truth, name_of, word_of};
use crate::orderings::sources::installed_paths;
use crate::production_text::closing;
use crate::text::text;

/// The most names of a module path that [`ModuleWalk::module_walks`] follows.
pub const WALK_NAMES: usize = 128;

/// [`cfg_met`] returns `ValueError` when the predicates contain more than `CFG_ATOMS` distinct
/// options and key-value pairs absent from `given`.
pub const CFG_ATOMS: usize = 16;

/// The key-value options of which a build holds one value.
const SINGLE_VALUED: [&str; 8] = [
    "panic",
    "target_abi",
    "target_arch",
    "target_endian",
    "target_env",
    "target_os",
    "target_pointer_width",
    "target_vendor",
];

static ATTRIBUTES: LazyLock<Regex> = LazyLock::new(|| compiled(ATTRIBUTE));

/// The call of the standard library's `include!` by its rooted path, which no macro of a crate takes,
/// at a line's start through the quote of its file's name.
static INCLUDE: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r#"(?m)^[ \t]*::core::include!\({SPACE}*""#)));

/// The file's name in code, from its quote through the `;` of the call: one with no escape, which
/// the compiler decodes and this walk does not.
static INCLUDED: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r#"\A"([^"\\]+)"{SPACE}*\){SPACE}*;"#)));

/// Blank and attributes alone, the whole text between an attribute and the call under it.
static ATTRIBUTES_BELOW: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"\A{SPACE}*(?:{ATTRIBUTE}{SPACE}*)*\z")));

static CFG_NAMED: LazyLock<Regex> = LazyLock::new(|| compiled(&format!(r"\A\[{SPACE}*cfg")));

/// Group 1 is the predicate: masked code blanks each literal, so the bracket's last
/// parenthesis closes it.
static CFG_WHOLE: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"(?s)\A\[{SPACE}*cfg{SPACE}*\((.*)\){SPACE}*\]\z")));

static TEST_LINE: LazyLock<Regex> = LazyLock::new(|| compiled(r"(?m)^[ \t]*#\[test\][ \t]*$"));

/// An attribute, in masked code, that can supply a module's file: its first word is `path`, or is
/// `cfg_attr` with the word `path` behind it.
static PATH_HOLDS: LazyLock<Regex> =
    LazyLock::new(|| compiled(r"(?s)\A#\[\W*(?:r#)?(?:path\b|cfg_attr\b.*\bpath\b)"));

/// One file as the walk reads it: its source and the items of its masked code.
pub struct Read {
    source: Source,
    items: Items,
}

impl Read {
    pub fn source(&self) -> &Source {
        &self.source
    }

    pub fn items(&self) -> &Items {
        &self.items
    }

    fn code(&self) -> &str {
        self.source.views.code()
    }

    fn masked(&self) -> &str {
        self.source.views.masked()
    }
}

/// One way to a scope: the file, the scope of its masked code, the inline modules the walk
/// entered in that file, and the predicate of each `cfg` on the way.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Walked {
    file: PathBuf,
    scope: Range<usize>,
    inline: Vec<String>,
    conditions: Vec<String>,
}

impl Walked {
    /// The file's canonical path.
    pub fn file(&self) -> &Path {
        &self.file
    }

    pub fn scope(&self) -> Range<usize> {
        self.scope.clone()
    }

    pub fn inline(&self) -> &[String] {
        &self.inline
    }

    pub fn conditions(&self) -> &[String] {
        &self.conditions
    }
}

/// The walk's place in one file: the scope, the directory in which a `mod` item without a
/// `path` value has its file, and the directory a `path` value is relative to.
#[derive(Clone)]
struct State {
    read: Rc<Read>,
    scope: Range<usize>,
    directory: PathBuf,
    base: PathBuf,
}

enum Step {
    /// An inline block: the walk's state in it under each directory the block may name.
    Block(Vec<State>),
    /// A `mod` item that ends in `;`: each place rustc looks for its file, with whether the file
    /// owns its directory and whether a `path` value names the place.
    File(Vec<(PathBuf, bool, bool)>),
    /// A `mod` item with a `path` value that this walk cannot read as the compiler does: the
    /// fault that ends the walk at this item and not ahead of it.
    Unread(Fault),
}

/// `ModuleWalk` caches each successful read for its lifetime and retries failed reads on later
/// calls.
pub struct ModuleWalk {
    under: PathBuf,
    reads: RefCell<HashMap<PathBuf, Rc<Read>>>,
}

fn parent(file: &Path) -> PathBuf {
    file.parent().unwrap_or(file).to_owned()
}

impl ModuleWalk {
    pub fn new(under: &Path) -> Self {
        Self {
            under: under.to_owned(),
            reads: RefCell::new(HashMap::new()),
        }
    }

    /// `read` caches the first successful result for `spelled(path)` and returns the same
    /// `Rc<Read>` on later calls for that key.
    ///
    /// # Errors
    ///
    /// `read` returns the fault of [`crate_source`]: `Unreadable` for a source that cannot be
    /// read, and the `OSError` of a read buffer that finds no room.
    pub fn read(&self, path: &Path) -> Result<Rc<Read>, Fault> {
        let path = spelled(path);
        if let Some(read) = self.reads.borrow().get(&path) {
            return Ok(Rc::clone(read));
        }
        let source = crate_source(&path, &self.under)?;
        let items = Items::new(source.views.masked());
        let read = Rc::new(Read { source, items });
        self.reads.borrow_mut().insert(path, Rc::clone(&read));
        Ok(read)
    }

    /// `file_scope` sets `scope` to the full range of the masked file. An owner, a crate root, a
    /// `mod.rs` or a file that a `path` value names, has its modules' files beside it, as does a
    /// file without a stem. Any other file has them in the directory of its stem.
    fn file_scope(&self, path: &Path, owner: bool) -> Result<State, Fault> {
        let read = self.read(path)?;
        let file = &read.source.file;
        let base = parent(file);
        let directory = match file.file_stem() {
            Some(stem) if !owner => base.join(stem),
            _ => base.clone(),
        };
        Ok(State {
            scope: 0..read.masked().len(),
            read,
            directory,
            base,
        })
    }

    /// `included` appends to `found` the state of each file that `state.scope` includes with
    /// `include!` outside its nested inline modules. Each recursive call increments `depth`;
    /// calls with `depth >= 4` append nothing. An included file owns its directory. A scope that
    /// is unbuilt includes nothing, and neither does a call under `#[cfg(any())]` or
    /// `#[cfg(false)]`. A file that cannot be read adds nothing; a file whose read buffer finds
    /// no room is the fault of [`ModuleWalk::read`], since that read says nothing of the file.
    fn included(&self, state: &State, depth: usize, found: &mut Vec<State>) -> Result<(), Fault> {
        let read = &state.read;
        if read.items.unbuilt_scope(&state.scope) || !read.masked().contains("include!") {
            return Ok(());
        }
        let (masked, scope) = (read.masked(), &state.scope);
        let modules = read.items.inline_modules();
        for site in INCLUDE.find_iter(masked) {
            let start = site.start();
            let nested = |module: &Range<usize>| {
                scope.start <= module.start && module.start < start && start < module.end
            };
            if !scope.contains(&start) || modules.iter().any(nested) {
                continue;
            }
            let gated = UNBUILT
                .find_iter(&masked[..start])
                .any(|gate| ATTRIBUTES_BELOW.is_match(&masked[gate.end()..start]));
            // `site.end() - 1` points to the filename's opening quote in `read.code()`.
            let named = INCLUDED.captures(&read.code()[site.end() - 1..]);
            let Some(named) = named.filter(|_| !gated && depth < 4) else {
                continue;
            };
            let beside = parent(&read.source.file).join(&named[1]);
            let other = match self.read(&beside) {
                Err(fault) if fault.class() == "Unreadable" => continue,
                other => other?,
            };
            let base = parent(&other.source.file);
            let inner = State {
                scope: 0..other.masked().len(),
                read: other,
                directory: base.clone(),
                base,
            };
            found.push(inner.clone());
            self.included(&inner, depth + 1, found)?;
        }
        Ok(())
    }

    /// Each `mod` item `name` that the scope of `state` declares directly and that ends in `;`
    /// or `{`, and then each that an included file declares, with the state it stands in. With
    /// `unbuilt`, the items under `#[cfg(any())]` or `#[cfg(false)]` in place of the others.
    fn declarations(
        &self,
        state: &State,
        name: &str,
        unbuilt: bool,
    ) -> Result<Vec<(State, Item)>, Fault> {
        let mut holders = vec![state.clone()];
        self.included(state, 0, &mut holders)?;
        let mut declared = Vec::new();
        for held in holders {
            let items = held
                .read
                .items
                .direct_matches(&held.scope, Kind::Mod, name, unbuilt);
            for item in items.into_iter().filter(|item| !item.ending().is_empty()) {
                declared.push((held.clone(), item.clone()));
            }
        }
        Ok(declared)
    }

    /// Each predicate the formula reader does not parse among the `cfg` attributes of the `mod`
    /// items `name` that the scope declares under `#[cfg(any())]` or `#[cfg(false)]`. Each path
    /// through the scope treats the returned predicates as conditions. The gates disable the
    /// items; `weighed` classifies the predicates as `Unparsed`.
    fn unparsed_conditions(&self, state: &State, name: &str) -> Result<Vec<String>, Fault> {
        let mut torn = Vec::new();
        for (held, item) in self.declarations(state, name, true)? {
            for predicate in item_conditions(&held.read, &item) {
                if weighed(&predicate).is_err_and(|fault| fault.class() == "Unparsed") {
                    torn.push(predicate);
                }
            }
        }
        Ok(torn)
    }

    /// `module_steps` follows the order of `declarations(state, name, false)` and pairs each
    /// returned item's step with the predicates of the `cfg` attributes on its attribute lines.
    /// A `path` value on an item outside every inline block is relative to its file's
    /// directory, and inside one to the directory the blocks name. The default place of an item
    /// is `<word>.rs` or `<word>/mod.rs` in the scope's directory and of a block the directory
    /// `<word>` there, the word a raw identifier without its `r#`. An item or a block has its
    /// default place unless one of its values is plain. An item with a value that [`path_values`]
    /// refuses has a step of its own, so the refusal waits for the walk to reach it.
    fn module_steps(&self, state: &State, name: &str) -> Result<Vec<(Step, Vec<String>)>, Fault> {
        let named = name_of(name);
        let word = word_of(&named);
        let mut steps = Vec::new();
        for (held, item) in self.declarations(state, name, false)? {
            let conditions = item_conditions(&held.read, &item);
            let (values, plain) = match path_values(&held.read, &item) {
                Ok(read) => read,
                Err(fault) => {
                    steps.push((Step::Unread(fault), conditions));
                    continue;
                }
            };
            let masked = held.read.masked();
            let step = if &masked[item.ending()] == "{" {
                let opened = item.ending().start;
                let scope = opened..closing(masked, opened).unwrap_or(masked.len());
                let mut places: Vec<PathBuf> =
                    values.iter().map(|value| held.base.join(value)).collect();
                if !plain {
                    places.push(held.directory.join(word));
                }
                let block = |place: PathBuf| State {
                    read: Rc::clone(&held.read),
                    scope: scope.clone(),
                    directory: place.clone(),
                    base: place,
                };
                Step::Block(places.into_iter().map(block).collect())
            } else {
                let mut places: Vec<(PathBuf, bool, bool)> = values
                    .iter()
                    .map(|value| (held.base.join(value), true, true))
                    .collect();
                if !plain {
                    places.push((held.directory.join(format!("{word}.rs")), false, false));
                    places.push((held.directory.join(word).join("mod.rs"), true, false));
                }
                Step::File(places)
            };
            steps.push((step, conditions));
        }
        Ok(steps)
    }

    /// Calls `visit` with each way from `state` along `names`, in the order of the `mod` items,
    /// until it returns `false`; the result is whether the walk goes on. The file of a plain
    /// `path` value is read whether or not it exists. The file of a value inside `cfg_attr` is
    /// read where it exists, and the default place where one of its two files exists and the
    /// other does not.
    fn walk(
        &self,
        state: &State,
        names: &[&str],
        total: usize,
        inline: &[String],
        mut way: Vec<String>,
        visit: &mut dyn FnMut(Walked) -> bool,
    ) -> Result<bool, Fault> {
        if total - names.len() > WALK_NAMES {
            return Err(Fault::new(
                "RecursionError",
                format!("a module path of {total} names holds more than {WALK_NAMES}"),
            ));
        }
        let read = &state.read;
        let opening = read.items.scope_opening(&state.scope);
        way.extend(cfg_predicates(read, opening));
        let Some((&name, rest)) = names.split_first() else {
            return Ok(visit(Walked {
                file: read.source.file.clone(),
                scope: state.scope.clone(),
                inline: inline.to_vec(),
                conditions: way,
            }));
        };
        way.extend(self.unparsed_conditions(state, name)?);
        for (step, conditions) in self.module_steps(state, name)? {
            let below = || way.iter().chain(&conditions).cloned().collect::<Vec<_>>();
            match step {
                Step::Unread(fault) => return Err(fault),
                Step::Block(places) => {
                    let entered: Vec<String> =
                        inline.iter().cloned().chain([name.to_owned()]).collect();
                    for inner in places {
                        if !self.walk(&inner, rest, total, &entered, below(), visit)? {
                            return Ok(false);
                        }
                    }
                }
                Step::File(places) => {
                    let exists = |place: &&(PathBuf, bool, bool)| {
                        fs::symlink_metadata(spelled(&place.0)).is_ok()
                    };
                    let (mut values, mut default): (Vec<_>, Vec<_>) =
                        places.iter().partition(|place| place.2);
                    if !default.is_empty() {
                        values.retain(exists);
                        default.retain(exists);
                    }
                    if default.len() != 1 {
                        default.clear();
                    }
                    for (path, owns, _) in values.into_iter().chain(default) {
                        let next = self.file_scope(path, *owns)?;
                        if !self.walk(&next, rest, total, &[], below(), visit)? {
                            return Ok(false);
                        }
                    }
                }
            }
        }
        Ok(true)
    }

    fn walked(
        &self,
        root: &Path,
        names: &[&str],
        owner: bool,
        visit: &mut dyn FnMut(Walked) -> bool,
    ) -> Result<(), Fault> {
        let state = self.file_scope(root, owner)?;
        self.walk(&state, names, names.len(), &[], Vec::new(), visit)
            .map(|_| ())
    }

    /// Every way the module path `names` leads from the file `root` to a scope, once for each
    /// way the `mod` items on the path lead there. `owner` says whether `root` has its modules'
    /// files beside it, as a crate root has.
    ///
    /// # Errors
    ///
    /// The `Unreadable` fault of a file on a way and, on an item the walk reaches, of a `path`
    /// value with an escape, of a `path` attribute whose value is no plain string literal and of
    /// an attribute that can supply a `path` and whose text gives no tokens, and a
    /// `RecursionError` fault for a way that
    /// descends through more than [`WALK_NAMES`] declared modules.
    pub fn module_walks(
        &self,
        root: &Path,
        names: &[&str],
        owner: bool,
    ) -> Result<Vec<Walked>, Fault> {
        let mut ways = Vec::new();
        self.walked(root, names, owner, &mut |way| {
            ways.push(way);
            true
        })?;
        Ok(ways)
    }

    /// The first way of [`ModuleWalk::module_walks`], or `None` where a module on the path is
    /// undeclared or no item's file exists. The walk ends at that way, so a file behind it is
    /// left unread.
    ///
    /// # Errors
    ///
    /// The faults of [`ModuleWalk::module_walks`] that arise ahead of the first way.
    pub fn module_walk(
        &self,
        root: &Path,
        names: &[&str],
        owner: bool,
    ) -> Result<Option<Walked>, Fault> {
        let mut first = None;
        self.walked(root, names, owner, &mut |way| {
            first = Some(way);
            false
        })?;
        Ok(first)
    }

    /// The conditions of each `#[test]` fn `leaf` that the scope `found` declares directly: the
    /// predicate of each `cfg` attribute on its attribute lines. With `unbuilt`, those of each
    /// such fn under `#[cfg(any())]` or `#[cfg(false)]`.
    ///
    /// # Errors
    ///
    /// The `Unreadable` fault of the scope's file.
    pub fn scope_tests(
        &self,
        found: &Walked,
        leaf: &str,
        unbuilt: bool,
    ) -> Result<Vec<Vec<String>>, Fault> {
        let read = self.read(&found.file)?;
        let tests = read
            .items
            .direct_matches(&found.scope, Kind::Fn, leaf, unbuilt);
        Ok(tests
            .into_iter()
            .filter(|item| TEST_LINE.is_match(&read.masked()[item.attributes()]))
            .map(|item| item_conditions(&read, item))
            .collect())
    }
}

/// `cfg_predicates` returns one predicate per `cfg` attribute in `brackets`: the code between
/// the attribute's parentheses, as written. A `cfg` that holds no predicate between parentheses
/// gives the empty text. `cfg_predicates` matches attributes in masked code, so the words of a
/// `cfg` in a string, and a `cfg` inside a `cfg_attr`, give none.
fn cfg_predicates(read: &Read, brackets: impl IntoIterator<Item = Range<usize>>) -> Vec<String> {
    let mut predicates = Vec::new();
    for bracket in brackets {
        let text = &read.masked()[bracket.clone()];
        let named = CFG_NAMED
            .find(text)
            .is_some_and(|found| !text[found.end()..].starts_with(is_word));
        if !named {
            continue;
        }
        let predicate = CFG_WHOLE
            .captures(text)
            .and_then(|whole| whole.get(1))
            .map_or("", |group| {
                &read.code()[bracket.start + group.start()..bracket.start + group.end()]
            });
        predicates.push(predicate.to_owned());
    }
    predicates
}

fn item_conditions(read: &Read, item: &Item) -> Vec<String> {
    let lines = item.attributes();
    let brackets = ATTRIBUTES
        .find_iter(&read.masked()[lines.clone()])
        .map(|found| lines.start + found.start() + 1..lines.start + found.end());
    cfg_predicates(read, brackets)
}

/// `path_values` returns the `path` values above `item` and a flag indicating whether any
/// `path` attribute is plain: `#[path = "file"]` itself, where a value inside `cfg_attr` holds
/// only in the builds that meet its condition. A value is the text between the quotes of a
/// string. The attributes are those of [`installed_paths`], so a `path` that the predicate of a
/// `cfg_attr` compares, or that another attribute takes as data, gives no value and no fault. An
/// attribute that `PATH_HOLDS` does not match is not read, so it gives no fault whatever its tokens
/// are. An attribute whose `#` stands apart
/// from its `[` is not read: its item keeps the default place.
///
/// # Errors
///
/// `path_values` returns the `Unreadable` fault of the first value that is a cooked string with a
/// backslash, inside `cfg_attr` too. The compiler decodes the escape that the backslash opens and
/// this walk decodes none, so the value names another file than the one the compiler builds. The
/// fault names the item's file, the item and the value as written. A `path` attribute with a value
/// of another form, as a string literal with a suffix, is an `Unreadable` fault that names the file
/// and the item, and so is an attribute that `PATH_HOLDS` matches and whose text gives no tokens.
fn path_values(read: &Read, item: &Item) -> Result<(Vec<String>, bool), Fault> {
    let lines = item.attributes();
    let named = &read.masked()[item.name()];
    let (mut values, mut plain) = (Vec::new(), false);
    let attributes = ATTRIBUTES.find_iter(&read.masked()[lines.clone()]);
    for attribute in attributes.filter(|found| PATH_HOLDS.is_match(found.as_str())) {
        let text = lines.start + attribute.start()..lines.start + attribute.end();
        let installed = installed_paths(&read.code()[text]).map_err(|refusal| {
            let reason = refusal.reason().to_string();
            let of = ": an attribute of `mod ";
            Fault::new(
                "Unreadable",
                text!(read.source.file, of, named, "`: ", reason),
            )
        })?;
        let Some(installed) = installed else {
            let of = ": a `path` of `mod ";
            let form = "` takes no plain string literal, and the walk reads no other value";
            return Err(Fault::new(
                "Unreadable",
                text!(read.source.file, of, named, form),
            ));
        };
        for path in installed {
            if path.cooked && path.target.contains('\\') {
                return Err(Fault::new(
                    "Unreadable",
                    text!(
                        read.source.file,
                        ": the `path` value \"",
                        path.target,
                        "\" of `mod ",
                        named,
                        "` holds a backslash, and the walk decodes no escape"
                    ),
                ));
            }
            plain |= path.direct;
            values.push(path.target);
        }
    }
    Ok((values, plain))
}

/// Returns whether some build that holds each option and key-value pair of `given` meets every
/// predicate of `predicates` together: some choice of the other options and pairs they name
/// makes each hold, with one value at most of a key of [`SINGLE_VALUED`]. The choice is free
/// otherwise.
///
/// # Errors
///
/// `cfg_met` returns the fault from the first predicate the formula reader rejects, class
/// `Unparsed` or `ValueError`, and a `ValueError` fault with
/// `<n> options and key-value pairs stand in the conditions, more than 16` for more than
/// [`CFG_ATOMS`] distinct `(name, value)` pairs absent from `given`.
pub fn cfg_met(predicates: &[String], given: &[(&str, Option<&str>)]) -> Result<bool, Fault> {
    let mut formulas = Vec::new();
    for predicate in predicates {
        formulas.push(weighed(predicate)?);
    }
    type Atom = (String, Option<String>);
    let (mut seen, mut atoms) = (HashSet::new(), Vec::<Atom>::new());
    for formula in &formulas {
        let asked = cfg_truth(formula, |name, value| {
            let atom = (name.to_owned(), value.map(str::to_owned));
            if !given.contains(&(name, value)) && seen.insert(atom.clone()) {
                atoms.push(atom);
            }
            Ok::<_, Infallible>(true)
        });
        let Ok(_) = asked;
    }
    if atoms.len() > CFG_ATOMS {
        return Err(Fault::new(
            "ValueError",
            format!(
                "{} options and key-value pairs stand in the conditions, more than {CFG_ATOMS}",
                atoms.len()
            ),
        ));
    }
    for choice in 0..1_u32 << atoms.len() {
        let chosen = |at: usize| choice >> at & 1 == 1;
        let single = SINGLE_VALUED.iter().all(|key| {
            let valued = given
                .iter()
                .filter(|(name, value)| name == key && value.is_some())
                .count();
            let further = atoms
                .iter()
                .enumerate()
                .filter(|(at, (name, value))| name == key && value.is_some() && chosen(*at))
                .count();
            valued + further <= 1
        });
        let held = |name: &str, value: Option<&str>| {
            let at = atoms
                .iter()
                .position(|(key, held)| key == name && held.as_deref() == value);
            Ok::<_, Infallible>(at.is_none_or(chosen))
        };
        if single
            && formulas
                .iter()
                .all(|formula| matches!(cfg_truth(formula, held), Ok(true)))
        {
            return Ok(true);
        }
    }
    Ok(false)
}
