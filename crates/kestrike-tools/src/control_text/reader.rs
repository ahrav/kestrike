//! [`control_text`] returns the source of the one `fn` a test id names in the scopes it reaches.

use std::cell::OnceCell;
use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::ops::Range;
use std::path::Path;
use std::rc::Rc;

use crate::ownership::PathError;
use unicode_normalization::is_nfc;

use super::cases::{table_cases, table_dispatch, table_place};
use super::declarations::{inline_spans, nested};
use super::expected::{ExpectedPanic, expected_panic, own_text};
use super::items::{
    Functions, attributes, coded_spans, direct_items, header_behind, identifier, one_line_start,
    placed_functions, placed_items,
};
use super::module_scopes;
use super::roots::LIMIT;
use super::walk::{Declared, Gate, Start, constant_gate, scopes_from};
use crate::classes::is_word;
use crate::rust_text;

struct Prepared {
    crate_name: OsString,
    text: String,
    code: String,
    modules: Vec<Range<usize>>,
    groups: Option<Vec<Range<usize>>>,
    /// The functions of a placed scope, read once at the scope's first lookup and kept for
    /// each later name: the ids of one module share one read of its functions.
    functions: OnceCell<Functions>,
    opens_file: bool,
}

impl Prepared {
    /// The functions of this scope by their listed names, for a scope with `groups`.
    fn placed(&self, groups: &[Range<usize>]) -> &Functions {
        self.functions
            .get_or_init(|| placed_functions(&self.text, &self.code, &self.modules, groups))
    }

    /// The span in this scope's text of each item of `name` that the build of `gate` holds.
    fn spans(&self, name: &str, gate: &mut Gate<'_>) -> Vec<Range<usize>> {
        let (text, code, modules) = (&self.text, &self.code, &self.modules);
        match &self.groups {
            Some(groups) => placed_items(text, code, self.placed(groups), name, gate)
                .unwrap_or_default()
                .into_iter()
                .map(|item| item.span)
                .collect(),
            None => coded_spans(text, code, modules, name),
        }
    }

    fn items(&self, name: &str, gate: &mut Gate<'_>) -> Vec<&str> {
        let spans = self.spans(name, gate).into_iter();
        spans.map(|span| &self.text[span]).collect()
    }

    fn declares(&self, name: &str, gate: &mut Gate<'_>) -> bool {
        let (text, code) = (&self.text, &self.code);
        match &self.groups {
            Some(groups) => placed_items(text, code, self.placed(groups), name, gate)
                .is_some_and(|items| items.iter().any(|item| item.test)),
            None => self
                .items(name, gate)
                .iter()
                .any(|item| is_test(item, name)),
        }
    }
}

/// The scopes an id reaches with each place of its one definition in them: a scope's index and
/// the item's span in that scope's text.
type Definition = (Rc<[Prepared]>, Rc<[(usize, Range<usize>)]>);

/// The text of the item at `place` of `scopes`.
fn text_at<'s>(scopes: &'s [Prepared], (scope, span): &(usize, Range<usize>)) -> &'s str {
    &scopes[*scope].text[span.clone()]
}

/// `places` gives each place of the one definition that `name` has in `scopes`, as a scope's
/// index and the item's span in its text; the places hold equal text. It gives none where the
/// id has no unique definition across the reached scopes of one defining package: no scope
/// holds an item, two items differ in text, a scope of the defining package holds none, or a
/// second package defines the name. A scope's items are those the build of `gate` holds.
fn places(scopes: &[Prepared], name: &str, gate: &mut Gate<'_>) -> Vec<(usize, Range<usize>)> {
    let mut selected = Vec::new();
    let mut first = 0;
    for package in scopes.chunk_by(|a, b| a.crate_name == b.crate_name) {
        let mut missing = false;
        let mut found = Vec::new();
        for (offset, scope) in package.iter().enumerate() {
            let spans = scope.spans(name, gate);
            missing |= spans.is_empty();
            for span in spans {
                let place = (first + offset, span);
                if found
                    .first()
                    .is_some_and(|seen| text_at(scopes, seen) != text_at(scopes, &place))
                {
                    return Vec::new();
                }
                found.push(place);
            }
        }
        first += package.len();
        if !found.is_empty() {
            if missing || !selected.is_empty() {
                return Vec::new();
            }
            selected = found;
        }
    }
    selected
}

/// The most bytes of source that one [`Reader`] retains over all its walks and builds: the
/// texts and the masks of the scopes it keeps and of the scope texts whose declarations it
/// has read, and what the index of a name's declarations copies. It is 128 times the bound
/// of one root with its sibling includes, 1 GiB. The bound
/// stops a read that runs away and is no budget of a checkout's sources.
const RETAINED: u64 = 128 * LIMIT;

/// The key of one walk: an id's module path, the package selector, where the lookup starts and
/// the name of the build it reads for.
type Walk = (Option<String>, OsString, Root, String);

/// A [`Start`] as a key holds it.
#[derive(PartialEq, Eq, Hash)]
enum Root {
    Each,
    First,
    Main,
    Target(String),
    Source(String),
}

impl Root {
    fn of(start: Start<'_>) -> Self {
        match start {
            Start::Roots => Self::Each,
            Start::Library => Self::First,
            Start::Binary => Self::Main,
            Start::Target(target) => Self::Target(target.to_owned()),
            Start::Source(file) => Self::Source(file.to_owned()),
        }
    }
}

/// The name a test id's last segment holds, or `None` for an empty one, which names no
/// function. The free [`declares_test`] refuses such an id as the [`Reader`] does; the free
/// [`control_text`] refuses an id that ends at a separator and keeps the matcher's answer for
/// the empty id, which a recorded case holds.
fn leaf(test: &str) -> Option<&str> {
    let name = test.rsplit("::").next().unwrap_or(test);
    (!name.is_empty()).then_some(name)
}

/// `Reader` answers [`control_text`] and [`declares_test`] for one checkout whose sources stay
/// unchanged while it lives, and reads the expected panic text of the `fn` that
/// [`control_text`] selects. It keeps the scopes of each module path, package selector and
/// [`Start`] once it reads them, with each scope's masked code and inline module spans, so the ids
/// of one module share one walk, and a lookup from one root shares none with a lookup from the
/// package's roots. It keeps the definition it selects for an id from one start in one build,
/// so the text and the expected panic text of one id come from one selection. The module path
/// of an id is its text before the last `::`, and an id with no `::` has none, which differs
/// from the empty path of an id that opens with `::`. An id whose last segment is empty names
/// no function.
///
/// A lookup starts at a package's `lib.rs` and `main.rs`, at its `lib.rs` alone, at
/// its `main.rs`, at the root of an integration target, `tests/<target>.rs` of the one
/// package named, or at the root of a target at another file directly in `src`. The start at
/// `main.rs` is the root of a target whose table names that file, and of the plain binary
/// that Cargo infers there, under the conditions that [`Start::Binary`] states; the start at
/// another file of `src` is the source that a target's one table names. A lookup from one root is the read of a test that a list places in one
/// target. Single-root lookups apply these rules:
///
/// - Each segment of the id matches `(r#)? (XID_Start | _) XID_Continue*`, is in NFC and is
///   more than a lone `_`.
/// - The lookup reads module and function declarations at their module's outer depth,
///   outside each function body and macro definition.
/// - The lookup strips the `r#` prefix from a segment when naming a module's default file
///   and directory.
/// - The lookup follows the module, and selects the function, whose whole name, normalized to
///   NFC, equals its segment of the id. A segment carries `r#` exactly where the source
///   writes `r#` ahead of a keyword, as libtest lists the name.
/// - One function owns one whole run of attributes: each attribute stands at a line's start
///   and its closing bracket ends its line, and an attribute may span lines. A function of
///   the id's name behind a run in another form is refused for its test status and for its
///   text: the lookup reads no later line of the run and no bare header as the item, and no
///   other function of the name answers in its place.
/// - A function of the id's name whose body opens with an inner attribute is refused the
///   same way. An inner attribute at the head of a file or of a module is not one of a
///   function's body.
/// - `#[cfg(any())]` and `#[cfg(false)]` disable the annotated function in every build. The
///   lookup answers for such a function as for an absent one.
/// - A lookup for one build ([`Self::declares_test_in`], [`Self::control_text_in`]) hands the
///   caller's gate the attributes of each module on the way, of each scope it reaches and of
///   the function, and follows what that build compiles from the root through the function.
///   A condition the gate has no meaning for is no answer of `true`: on a module or a scope
///   it is an error with the file's path, and on the function it refuses the name.
/// - One build holds one module of a name. A lookup whose module path reaches two scopes, two
///   declarations of one module that the lookup's build both compiles or one of them with a
///   path the reader does not read, names no test and gives no text: no declaration answers
///   in another's place.
pub struct Reader<'a> {
    top: &'a Path,
    declared: Declared,
    scopes: HashMap<Walk, Rc<[Prepared]>>,
    /// The selection kept for an id that is read from each root of its package.
    definitions: HashMap<(String, OsString), Definition>,
    /// The selection kept for an id that is read from one root, for that root and build.
    placed: HashMap<(String, OsString, Root, String), Definition>,
}

impl<'a> Reader<'a> {
    pub fn new(top: &'a Path) -> Self {
        Self::with_ceiling(top, RETAINED)
    }

    /// A reader of `top` that retains at most `ceiling` bytes of source over its walks.
    fn with_ceiling(top: &'a Path, ceiling: u64) -> Self {
        Self {
            top,
            declared: Declared::bounded(ceiling),
            scopes: HashMap::new(),
            definitions: HashMap::new(),
            placed: HashMap::new(),
        }
    }

    /// The scopes of a lookup from the roots of `crate_name`, which the reader's cases compare.
    #[cfg(test)]
    fn scopes(&mut self, test: &str, crate_name: &OsStr) -> Result<Rc<[Prepared]>, PathError> {
        self.rooted(test, crate_name, Start::Roots, "", &mut constant_gate)
    }

    /// The scopes of `test`'s module path in `crate_name` from where `start` names, as the
    /// build named `build` holds them, for which `gate` answers. One name stands for one
    /// build while the reader lives: the scopes are kept under it.
    fn rooted(
        &mut self,
        test: &str,
        crate_name: &OsStr,
        start: Start<'_>,
        build: &str,
        gate: &mut Gate<'_>,
    ) -> Result<Rc<[Prepared]>, PathError> {
        let path = test.rsplit_once("::").map(|(path, _)| path.to_owned());
        let root = Root::of(start);
        let key = (path, crate_name.to_owned(), root, build.to_owned());
        if let Some(scopes) = self.scopes.get(&key) {
            return Ok(Rc::clone(scopes));
        }
        let declared = &mut self.declared;
        let found = scopes_from(self.top, test, crate_name, start, declared, gate)?;
        // A scope is kept as its text and its mask.
        let kept = found.iter();
        declared.charged(kept.map(|scope| (2 * scope.text.len(), scope.file.as_path())))?;
        let found: Rc<[Prepared]> = found
            .into_iter()
            .map(|scope| {
                let code = rust_text::code(&scope.text);
                let modules = inline_spans(&code);
                let groups = (start != Start::Roots).then(|| nested(&code));
                Prepared {
                    crate_name: scope.crate_name,
                    text: scope.text,
                    code,
                    modules,
                    groups,
                    functions: OnceCell::new(),
                    opens_file: scope.opens_file,
                }
            })
            .collect();
        self.scopes.insert(key, Rc::clone(&found));
        Ok(found)
    }

    /// `definition` gives the scopes `test` reaches in `crate_name` from where `start` names,
    /// as the build named `build` holds them, with the [`places`] of its one definition there,
    /// selected on the id's first read. A lookup from each root of a package asks the gate
    /// nothing, so one selection stands for the id in every build; a lookup from one root
    /// keeps one selection for each root and build. It gives no place for an id whose last
    /// segment is empty and, from one root, for an id with a segment that is no Rust
    /// identifier and for a module path that reaches two scopes.
    fn definition(
        &mut self,
        test: &str,
        crate_name: &OsStr,
        start: Start<'_>,
        build: &str,
        gate: &mut Gate<'_>,
    ) -> Result<Definition, PathError> {
        let each = (test.to_owned(), crate_name.to_owned());
        let one = (start != Start::Roots).then(|| {
            (
                each.0.clone(),
                each.1.clone(),
                Root::of(start),
                build.to_owned(),
            )
        });
        let kept = match &one {
            None => self.definitions.get(&each),
            Some(one) => self.placed.get(one),
        };
        if let Some((scopes, places)) = kept {
            return Ok((Rc::clone(scopes), Rc::clone(places)));
        }
        let scopes = self.rooted(test, crate_name, start, build, gate)?;
        let name = leaf(test).filter(|_| start == Start::Roots || identifiers(test));
        let places = match name {
            // One build holds one module of a name, so a lookup from one root that reaches two
            // scopes has no one function to give.
            Some(name) if start == Start::Roots || scopes.len() <= 1 => places(&scopes, name, gate),
            _ => Vec::new(),
        };
        let places: Rc<[_]> = places.into();
        let found = (Rc::clone(&scopes), Rc::clone(&places));
        match one {
            None => self.definitions.insert(each, found),
            Some(one) => self.placed.insert(one, found),
        };
        Ok((scopes, places))
    }

    /// `control_text` gives [`control_text`]'s answer for `test` in `crate_name`, with two
    /// exceptions. The reader gives the empty id no text, since an id whose last segment is
    /// empty names no function, where the free lookup keeps the matcher's answer for it. And
    /// a reader past the bound on the source it retains answers `FileTooLarge`, where the
    /// free lookup, which keeps nothing over its one walk, answers.
    ///
    /// # Errors
    ///
    /// Propagates the path and error of a failed [module lookup](module_scopes), and
    /// `FileTooLarge` as [`Self::control_text_from`] states it.
    pub fn control_text(&mut self, test: &str, crate_name: &OsStr) -> Result<String, PathError> {
        self.control_text_from(test, crate_name, Start::Roots)
    }

    /// `control_text_from` gives [`control_text`]'s answer for `test` over the scopes its module
    /// path reaches in `crate_name` from where `start` names: each root of the package, one of
    /// its roots alone, the root of one integration target, or the source directly in `src`
    /// that a target's table names. The empty id gets no text, as [`Self::control_text`]
    /// states. From one root the answer is
    /// empty for an id with a segment that is no Rust identifier and for a function below its
    /// module's outer depth. The reader holds no build here: a lookup from one root weighs
    /// `cfg(any())` and `cfg(false)` alone, and [`Self::control_text_in`] reads for a build.
    /// So two declarations of a module on the way that a build's gate would separate, as
    /// `cfg(unix)` and `cfg(windows)` do, both count here, and the lookup refuses the module
    /// as declared twice.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a start at one root beside a `crate_name` that is `*`, that holds a
    /// NUL or that is no one name of a directory entry, and for a target that holds a NUL or is
    /// no such name; `InvalidData` for a source read from one root that holds a carriage return
    /// with no line feed behind it; `FileTooLarge` with the file of the scope that takes the
    /// reader past the source it retains over its walks and builds, 1 GiB of texts, of
    /// masks and of what the index of a name's declarations copies: the reader then keeps
    /// none of the lookup's scopes, and the texts that the walk read on the way stay read
    /// and charged; and the path and error of a failed
    /// [module lookup](module_scopes).
    pub fn control_text_from(
        &mut self,
        test: &str,
        crate_name: &OsStr,
        start: Start<'_>,
    ) -> Result<String, PathError> {
        self.control_text_in(test, crate_name, start, "", &mut constant_gate)
    }

    /// `control_text_in` gives [`Self::control_text_from`]'s answer for the one build named
    /// `build`, for which `gate` answers: a lookup from one root follows the modules, keeps the
    /// scopes and selects the function whose attributes that build compiles, each weighed by
    /// the same gate from the root through the function, so no part of the answer comes from
    /// another build. The answer is empty for a function of the name whose attributes the gate
    /// has no meaning for. A lookup from each root of a package asks the gate nothing.
    ///
    /// # Errors
    ///
    /// The errors of [`Self::control_text_from`], and `InvalidData` with the file of the scope
    /// for a module or a scope on the way whose attributes the gate has no meaning for.
    pub fn control_text_in(
        &mut self,
        test: &str,
        crate_name: &OsStr,
        start: Start<'_>,
        build: &str,
        gate: &mut Gate<'_>,
    ) -> Result<String, PathError> {
        let (scopes, places) = self.definition(test, crate_name, start, build, gate)?;
        let place = places.first();
        Ok(place.map_or_else(String::new, |place| text_at(&scopes, place).to_owned()))
    }

    /// `own_text` gives the part of the item that [`Reader::control_text`] gives for `test` in
    /// `crate_name` which is the function's own: the whole item where the function's body
    /// opens in it, and the item up to the end of the declaration where the search for the body
    /// ends in it with none. The item of such a declaration runs on through
    /// the first block behind it, which is a later item's, and this text holds no part of that
    /// item. Behind macro syntax the end is not known and the item
    /// stays whole; [`Reader::expected_panic`] gives the unreadable answer for it.
    ///
    /// The item is masked on its own, where the reader selected it in the mask of its scope.
    /// The two differ where the item's first line opens with the end of a block comment or of
    /// a literal that opens above it, which the scope's mask blanks: the search could start in
    /// that text and pass the declaration's end. So the text is empty where the item's own
    /// mask does not show the function's header at the item's start, and a `violation` stands
    /// in no part of it; [`Reader::declares_test`] reads such an item as no test.
    ///
    /// # Errors
    ///
    /// Propagates the path and error of a failed [module lookup](super::module_scopes).
    pub fn own_text(&mut self, test: &str, crate_name: &OsStr) -> Result<String, PathError> {
        let item = self.control_text(test, crate_name)?;
        let name = test.rsplit("::").next().unwrap_or(test);
        Ok(own_text(item, name))
    }

    /// `own_text_in` gives [`Self::own_text`]'s part of the item that
    /// [`Self::control_text_in`] gives for `test` from where `start` names, for the one build
    /// named `build`, for which `gate` answers. A lookup from one root owns the function's
    /// whole run of attributes, and the function's own text is read in the item of the
    /// one-line attributes directly above its header, as a lookup over a package's roots
    /// reads it.
    ///
    /// # Errors
    ///
    /// The errors of [`Self::control_text_in`].
    pub fn own_text_in(
        &mut self,
        test: &str,
        crate_name: &OsStr,
        start: Start<'_>,
        build: &str,
        gate: &mut Gate<'_>,
    ) -> Result<String, PathError> {
        let item = self.control_text_in(test, crate_name, start, build, gate)?;
        let name = test.rsplit("::").next().unwrap_or(test);
        let own = one_line_start(&rust_text::code(&item));
        Ok(own_text(item[own..].to_owned(), name))
    }

    /// `expected_panic` reads the attributes of the one `fn` whose text
    /// [`Reader::control_text`] gives for `test` in `crate_name`, at each place where that
    /// definition stands: [`ExpectedPanic::NoText`] for an id with no such `fn`, and
    /// [`ExpectedPanic::Unreadable`] where the read gives two answers at two places.
    ///
    /// # Errors
    ///
    /// Propagates the path and error of a failed [module lookup](module_scopes).
    pub fn expected_panic(
        &mut self,
        test: &str,
        crate_name: &OsStr,
    ) -> Result<ExpectedPanic, PathError> {
        self.expected_panic_in(test, crate_name, Start::Roots, "", &mut constant_gate)
    }

    /// `expected_panic_in` gives [`Self::expected_panic`]'s answer for the `fn` whose text
    /// [`Self::control_text_in`] gives for `test` from where `start` names, for the one build
    /// named `build`, for which `gate` answers: one selection gives that text and this answer.
    /// The attributes are read from the item of [`Self::own_text_in`]: an attribute over
    /// several lines in the run that a lookup from one root owns stands above that item.
    ///
    /// # Errors
    ///
    /// The errors of [`Self::control_text_in`].
    pub fn expected_panic_in(
        &mut self,
        test: &str,
        crate_name: &OsStr,
        start: Start<'_>,
        build: &str,
        gate: &mut Gate<'_>,
    ) -> Result<ExpectedPanic, PathError> {
        let (scopes, places) = self.definition(test, crate_name, start, build, gate)?;
        let mut said = places.iter().map(|(scope, span)| {
            let scope = &scopes[*scope];
            let own = span.start + one_line_start(&scope.code[span.clone()]);
            expected_panic(&scope.text, &scope.code, own..span.end, scope.opens_file)
        });
        let Some(first) = said.next() else {
            return Ok(ExpectedPanic::NoText);
        };
        Ok(if said.all(|next| next == first) {
            first
        } else {
            ExpectedPanic::Unreadable
        })
    }

    /// `cases_from` returns the names of the cases that the root `start` names for
    /// `crate_name` declares in its table of cases, as [`table_cases`] reads it, for the one
    /// build named `build`, for which `gate` answers: the cases of a target that runs its own
    /// harness. The root is read as a placed test's source: a root directly in `src` with
    /// the sibling files it includes spliced, as a crate's root is, and the flat root of an
    /// integration target, `tests/<target>.rs`, with no sibling include spliced. The
    /// table counts where the build compiles it: the reader follows the inline modules that
    /// enclose the table from the root, by [`table_place`], and weighs each one's attributes
    /// with `gate`, as a lookup from one root weighs the way to a function. The inner `Err`
    /// says why the root gives the build no case: no root file stands there, the table stands
    /// in a module that the build leaves out, or the table is in a form the reader does not
    /// read.
    ///
    /// The walk returns the table's cases when the reached scope's text matches the text of
    /// the module that holds the table in the root. A scope of another declaration of that
    /// module, or of the module with a sibling file spliced into it, gives an inner `Err`.
    /// The cases of a table inside an inline module are read from that module's body, so the
    /// declarations of a constant that names a case are counted in the body: a `const` or a
    /// `static` of the same name outside the module is no second declaration of it.
    ///
    /// A case table counts when the build's `main` passes the table to a call, in the form
    /// [`table_dispatch`] accepts, of a function that is the target's own: the call's path
    /// names, from the root, one function that the target's sources declare under that
    /// path, as a lookup from one root reads it, and that the build compiles. The `main`
    /// stands at the root's own scope, so a leading `crate::` or `self::` of the call's path
    /// names the root and the lookup takes the path behind it. A call of any
    /// other function, one of the prelude, of another crate or of a declaration the build
    /// leaves out, gives an inner `Err`: no reader follows the table into it.
    ///
    /// # Errors
    ///
    /// The errors of [`Self::control_text_in`] for the root's read and for the walk to the
    /// table's module, among them `InvalidData` with the root's path for a module on the way
    /// whose attributes the gate has no meaning for.
    pub fn cases_from(
        &mut self,
        crate_name: &OsStr,
        start: Start<'_>,
        build: &str,
        gate: &mut Gate<'_>,
    ) -> Result<Result<Vec<String>, String>, PathError> {
        // An id with no module path reaches the root's own scope.
        let scopes = self.rooted("case", crate_name, start, build, gate)?;
        let [root] = &scopes[..] else {
            return Ok(Err(
                "has no root file to read a table of cases from".to_owned()
            ));
        };
        let place = match table_place(&root.text) {
            Ok(place) => place,
            Err(unread) => return Ok(Err(unread)),
        };
        // A target with a custom harness uses its root `main` as the harness entry point.
        let mains = root.items("main", gate);
        let [main] = mains[..] else {
            let words = "declares no one `fn main` at its own scope that the build compiles \
                         behind attributes the reader weighs";
            return Ok(Err(words.to_owned()));
        };
        let callee = match table_dispatch(main, &place.modules) {
            Ok(callee) => callee,
            Err(unread) => return Ok(Err(unread)),
        };
        // The call runs the table's cases where its function is the target's own. In the
        // root's `main`, `crate::` and `self::` both open a path at the root.
        let rooted = ["crate::", "self::"];
        let own = rooted.iter().find_map(|root| callee.strip_prefix(*root));
        let own = own.unwrap_or(&callee);
        let (_, held) = self.definition(own, crate_name, start, build, gate)?;
        if held.is_empty() {
            return Ok(Err(format!(
                "declares a `fn main` that passes its table to `{callee}`, which is no \
                 function that the root declares and the build compiles"
            )));
        }
        if place.modules.is_empty() {
            return Ok(table_cases(&root.text));
        }
        // The table's own module is the scope that the path of its enclosing modules reaches.
        let table = format!("{}::CASES", place.modules.join("::"));
        let held = &root.text[place.scope];
        let scopes = self.rooted(&table, crate_name, start, build, gate)?;
        Ok(match &scopes[..] {
            // A second declaration along `place.modules` can lead the walk to different
            // module text.
            [module] if module.text == held => table_cases(&module.text),
            [_] => Err(
                "declares its table `const CASES` in an inline module whose text the build \
                 reaches by no walk of the module's path: a second declaration of a module \
                 on the way stands in its place, or the module includes a sibling file"
                    .to_owned(),
            ),
            [] => Err(
                "declares its table `const CASES` in a module that the build leaves out".to_owned(),
            ),
            _ => Err("declares the module of its table `const CASES` more than once".to_owned()),
        })
    }

    /// `declares_test` gives [`declares_test`]'s answer for `test` in `crate_name`, but past
    /// the bound on the source the reader retains, as [`Self::control_text`] states.
    ///
    /// # Errors
    ///
    /// Propagates the path and error of a failed [module lookup](module_scopes), and
    /// `FileTooLarge` as [`Self::control_text_from`] states it.
    pub fn declares_test(&mut self, test: &str, crate_name: &OsStr) -> Result<bool, PathError> {
        self.declares_test_from(test, crate_name, Start::Roots)
    }

    /// `declares_test_from` gives [`declares_test`]'s answer for `test` over the scopes that
    /// [`Self::control_text_from`] reads for `crate_name` and `start`. It holds no build
    /// either: two declarations of a module on the way that a build's gate would separate
    /// are refused as declared twice, as that lookup states.
    ///
    /// # Errors
    ///
    /// The errors of [`Self::control_text_from`].
    pub fn declares_test_from(
        &mut self,
        test: &str,
        crate_name: &OsStr,
        start: Start<'_>,
    ) -> Result<bool, PathError> {
        self.declares_test_in(test, crate_name, start, "", &mut constant_gate)
    }

    /// `declares_test_in` gives [`Self::declares_test_from`]'s answer for the one build named
    /// `build`, over the scopes and with the gate of [`Self::control_text_in`].
    ///
    /// # Errors
    ///
    /// The errors of [`Self::control_text_in`].
    pub fn declares_test_in(
        &mut self,
        test: &str,
        crate_name: &OsStr,
        start: Start<'_>,
        build: &str,
        gate: &mut Gate<'_>,
    ) -> Result<bool, PathError> {
        let scopes = self.rooted(test, crate_name, start, build, gate)?;
        let Some(name) = leaf(test).filter(|_| start == Start::Roots || identifiers(test)) else {
            return Ok(false);
        };
        if start != Start::Roots && scopes.len() > 1 {
            return Ok(false);
        }
        Ok(scopes.iter().any(|scope| scope.declares(name, gate)))
    }
}

/// `is_test` returns true when `item` starts with a header that matches `name` in the original
/// text, including comments and literals, and the run of attributes at its head, each read to
/// its closing bracket on the item's masked code, holds the attribute `#[test]` on a line of its
/// own.
fn is_test(item: &str, name: &str) -> bool {
    let mask = rust_text::code(item);
    let word = !name.is_empty() && name.chars().all(is_word);
    let marked = |attribute: &Range<usize>| {
        item[attribute.clone()].trim_start_matches([' ', '\t']) == "#[test]"
    };
    header_behind(item, item, &mask, name, word).is_some() && attributes(&mask).iter().any(marked)
}

/// `identifiers` checks whether every segment of `test` is a Rust identifier: an optional
/// `r#`, one character of XID_Start or `_`, then characters of XID_Continue, other than a
/// lone `_`, and in NFC. When a segment fails the identifier check, `control_text_from`
/// returns an empty string for a lookup from one root. Empty segments and macro
/// metavariables such as `$case` fail the identifier check.
fn identifiers(test: &str) -> bool {
    test.split("::").all(|segment| {
        identifier(segment).is_some_and(|(raw, word)| {
            2 * usize::from(raw) + word.len() == segment.len() && word != "_" && is_nfc(word)
        })
    })
}

/// Reads a trusted checkout whose paths stay stable during the lookup. `*` searches all packages.
/// An empty result means the id has no unique definition across the reached scopes of one
/// defining package, or that it ends at a separator and so names no function. The owned text
/// describes this read; the next call consults the tree again.
///
/// # Errors
///
/// Propagates the path and error of a failed [module lookup](module_scopes).
pub fn control_text(top: &Path, test: &str, crate_name: &OsStr) -> Result<String, PathError> {
    let scopes = module_scopes(top, test, crate_name)?;
    if test.ends_with("::") {
        return Ok(String::new());
    }
    let name = test.rsplit("::").next().unwrap_or(test);
    let mut selected = None;
    for package in scopes.chunk_by(|a, b| a.crate_name == b.crate_name) {
        let mut missing = false;
        let mut definition = None;
        for scope in package {
            let items = direct_items(&scope.text, name);
            missing |= items.is_empty();
            for item in items {
                if definition.is_some_and(|seen| seen != item) {
                    return Ok(String::new());
                }
                definition = Some(item);
            }
        }
        if let Some(item) = definition {
            if missing || selected.is_some() {
                return Ok(String::new());
            }
            selected = Some(item);
        }
    }
    Ok(selected.unwrap_or_default().to_owned())
}

/// `declares_test` returns whether a scope that `test`'s module path reaches in `crate_name`
/// declares the test's name as a direct `fn` whose header starts its item text and whose run of
/// attribute lines above the signature holds the line `#[test]`. An id that ends at a separator
/// names no function.
///
/// # Errors
///
/// Propagates the path and error of a failed [module lookup](module_scopes).
pub fn declares_test(top: &Path, test: &str, crate_name: &OsStr) -> Result<bool, PathError> {
    let scopes = module_scopes(top, test, crate_name)?;
    let Some(name) = leaf(test) else {
        return Ok(false);
    };
    Ok(scopes.iter().any(|scope| {
        direct_items(&scope.text, name)
            .iter()
            .any(|item| is_test(item, name))
    }))
}

#[cfg(test)]
#[path = "reader_tests.rs"]
mod tests;
