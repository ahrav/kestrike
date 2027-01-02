//! [`Reader`] gives the source of the one `fn` a test id names in the scopes it reaches.

use std::cell::OnceCell;
use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::ownership::PathError;
use unicode_normalization::is_nfc;

use super::cases::{table_cases, table_dispatch, table_place};
use super::declarations::{inline_spans, nested};
use super::expected::{ExpectedPanic, Ignore, expected_panic, ignores, own_text};
use super::generated::includes_item;
use super::items::{
    Functions, Placed, headers, identifier, marked, one_line_start, placed_functions, placed_items,
};
use super::roots::LIMIT;
#[cfg(test)]
use super::walk::constant_gate;
use super::walk::{Declared, Gate, Start, scopes_from};
use crate::rust_text;

struct Prepared {
    /// Whether the walk read the scope: one that it did not read has no text.
    read: bool,
    /// The file that holds the scope's text, which a refusal of the reader's bound names.
    file: PathBuf,
    text: String,
    code: String,
    modules: Vec<Range<usize>>,
    groups: Vec<Range<usize>>,
    /// The functions of the scope, read once at the scope's first lookup and kept for
    /// each later name: the ids of one module share one read of its functions.
    functions: OnceCell<Functions>,
}

impl Prepared {
    /// The items of `name` that the build of `gate` holds, or `None` where the reader refuses the
    /// name.
    fn placed(&self, name: &str, gate: &mut Gate<'_>) -> Option<Vec<Placed>> {
        placed_items(&self.text, &self.code, self.functions(), name, gate)
    }

    fn functions(&self) -> &Functions {
        let (text, code) = (&self.text, &self.code);
        self.functions
            .get_or_init(|| placed_functions(text, code, &self.modules, &self.groups))
    }

    /// The count of the headers of `name` at this scope's outer depth behind the keyword `word`.
    fn headers(&self, word: &str, name: &str) -> usize {
        headers(&self.text, &self.code, &self.groups, word, name)
    }

    /// The span in this scope's text of each item of `name` that the build of `gate` holds.
    fn spans(&self, name: &str, gate: &mut Gate<'_>) -> Vec<Range<usize>> {
        let items = self.placed(name, gate).unwrap_or_default().into_iter();
        items.map(|item| item.span).collect()
    }

    fn items(&self, name: &str, gate: &mut Gate<'_>) -> Vec<&str> {
        let spans = self.spans(name, gate).into_iter();
        spans.map(|span| &self.text[span]).collect()
    }

    fn declares(&self, name: &str, gate: &mut Gate<'_>) -> bool {
        let items = self.placed(name, gate).unwrap_or_default();
        matches!(&items[..], [item] if item.test)
    }
}

/// The scopes an id reaches with the span of its one definition in the text of the first.
type Definition = (Rc<[Prepared]>, Option<Range<usize>>);

/// The most bytes of source that one [`Reader`] retains over all its walks and builds: the
/// texts and the masks of the scopes it keeps and of the scope texts whose declarations it
/// has read, and what the index of a name's declarations copies. It is 128 times the bound
/// of one root with its sibling includes, 1 GiB. The bound stops a read that runs away and
/// is no budget of a checkout's sources.
const RETAINED: u64 = 128 * LIMIT;

/// The key of one walk: an id's module path, the package, where the lookup starts and
/// the name of the build it reads for.
type Walk = (Option<String>, OsString, Root, String);

/// A [`Start`] as a key holds it.
#[derive(PartialEq, Eq, Hash)]
enum Root {
    First,
    Main,
    Target(String),
    Source(String),
}

impl Root {
    fn of(start: Start<'_>) -> Self {
        match start {
            Start::Library => Self::First,
            Start::Binary => Self::Main,
            Start::Target(target) => Self::Target(target.to_owned()),
            Start::Source(file) => Self::Source(file.to_owned()),
        }
    }
}

/// The name that `test`'s last segment holds, or `None` for an id with a segment that is no Rust
/// identifier, an empty one among them, which names no function.
fn leaf(test: &str) -> Option<&str> {
    identifiers(test).then(|| test.rsplit("::").next().unwrap_or(test))
}

/// `Reader` answers for one checkout whose sources stay unchanged while it lives: whether a test id
/// names a `#[test]` function, that function's text, and the expected panic text of the same
/// function. It keeps the scopes of each module path, package and
/// [`Start`] in one build once it reads them, with each scope's masked code and inline module
/// spans, so the ids
/// of one module share one walk. It keeps the definition it selects for an id from one start in
/// one build,
/// so the text and the expected panic text of one id come from one selection. The module path
/// of an id is its text before the last `::`, and an id with no `::` has none, which differs
/// from the empty path of an id that opens with `::`.
///
/// A lookup starts at one root: a package's `lib.rs`, its `main.rs`, the root of an integration
/// target, `tests/<target>.rs`, or the root of a target at another file directly in `src`. It is
/// the read of a test that a list places in one target, by these rules:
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
    /// The selection kept for an id, for its package, root and build.
    definitions: HashMap<(String, OsString, Root, String), Definition>,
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
        }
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
        // A scope is kept as its text and its mask; one that the walk did not read has none.
        let kept = found.iter();
        let sized = |text: &Option<String>| 2 * text.as_ref().map_or(0, String::len);
        declared.charged(kept.map(|(text, file)| (sized(text), file.as_path())))?;
        let found: Rc<[Prepared]> = found
            .into_iter()
            .map(|(text, file)| {
                let read = text.is_some();
                let text = text.unwrap_or_default();
                let code = rust_text::code(&text);
                Prepared {
                    read,
                    file,
                    modules: inline_spans(&code),
                    groups: nested(&code),
                    text,
                    code,
                    functions: OnceCell::new(),
                }
            })
            .collect();
        self.scopes.insert(key, Rc::clone(&found));
        Ok(found)
    }

    /// `definition` gives the scopes `test` reaches in `crate_name` from where `start` names,
    /// as the build named `build` holds them, with the span of its one definition in the one
    /// scope it reaches, selected on the id's first read. It gives no span for an id with a
    /// segment that is no Rust identifier, for a module path that reaches two scopes and for a
    /// name that two items of the scope have: one build holds one module and one function of a
    /// name.
    fn definition(
        &mut self,
        test: &str,
        crate_name: &OsStr,
        start: Start<'_>,
        build: &str,
        gate: &mut Gate<'_>,
    ) -> Result<Definition, PathError> {
        let key = (
            test.to_owned(),
            crate_name.to_owned(),
            Root::of(start),
            build.to_owned(),
        );
        if let Some(found) = self.definitions.get(&key) {
            return Ok(found.clone());
        }
        let scopes = self.rooted(test, crate_name, start, build, gate)?;
        let spans = match (leaf(test), &scopes[..]) {
            (Some(name), [scope]) => scope.spans(name, gate),
            _ => Vec::new(),
        };
        let one = <[_; 1]>::try_from(spans).ok().map(|[span]| span);
        let found = (scopes, one);
        self.definitions.insert(key, found.clone());
        Ok(found)
    }

    /// [`Self::control_text_in`] for a reader that holds no build: its gate weighs
    /// `cfg(any())` and `cfg(false)` alone.
    #[cfg(test)]
    pub(super) fn control_text_from(
        &mut self,
        test: &str,
        crate_name: &OsStr,
        start: Start<'_>,
    ) -> Result<String, PathError> {
        self.control_text_in(test, crate_name, start, "", &mut constant_gate)
    }

    /// `control_text_in` gives the text of the one `fn` that `test` names in `crate_name` from
    /// where `start` names, from its first attribute through its body, for the one build named
    /// `build`, for which `gate` answers: the lookup follows the modules, keeps the
    /// scopes and selects the function whose attributes that build compiles, each weighed by
    /// the same gate from the root through the function, so no part of the answer comes from
    /// another build. The answer is empty for an id that names no one function: one with a
    /// segment that is no Rust identifier, one whose function stands below its module's outer
    /// depth, and one whose attributes the gate has no meaning for.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a `crate_name` that is `*`, that holds a NUL or that is no one name of a
    /// directory entry, and for a target that holds a NUL or is no such name. `InvalidData` for a
    /// source that holds a carriage return with no line feed behind it, or in which the compiler
    /// reads an `r` ahead of a quote into the token ahead of it and the reader's mask does not, and
    /// with the file of the scope for a module or a scope on the way whose attributes the gate has
    /// no meaning for. `InvalidData` with the file's path for a root or a module file that
    /// resolves outside the checkout, and, with the file that holds the declarations, for a
    /// module on the way that the build declares twice. `FileTooLarge` with the file of the
    /// scope that takes the reader past the source it retains over its walks and builds,
    /// 1 GiB of texts, of masks and of what the index of a name's declarations copies: the
    /// reader then keeps none of the lookup's scopes, and the texts that the walk read on the
    /// way stay read and charged. Otherwise the path and error of a failed module lookup.
    pub fn control_text_in(
        &mut self,
        test: &str,
        crate_name: &OsStr,
        start: Start<'_>,
        build: &str,
        gate: &mut Gate<'_>,
    ) -> Result<String, PathError> {
        let (scopes, span) = self.definition(test, crate_name, start, build, gate)?;
        Ok(span.map_or_else(String::new, |span| scopes[0].text[span].to_owned()))
    }

    /// `own_text_in` gives the part of the item that
    /// [`Self::control_text_in`] gives for `test` which is the function's own: the item from the
    /// run of one-line attributes directly above the function's header on, whole where the
    /// function's body
    /// opens in it, and up to the end of the declaration where the search for the body
    /// ends in it with none. The item of such a declaration runs on through
    /// the first block behind it, which is a later item's, and this text holds no part of that
    /// item. Behind macro syntax the end is not known and the item
    /// stays whole; [`Self::expected_panic_in`] gives the unreadable answer for it. A scope holds
    /// neither as an item the lookup selects.
    ///
    /// The item is masked on its own, where the reader selected it in the mask of its scope.
    /// The two differ where the item's first line opens with the end of a block comment or of
    /// a literal that opens above it, which the scope's mask blanks: the search could start in
    /// that text and pass the declaration's end. So the text is empty where the item's own
    /// mask does not show the function's header at the item's start, and a `violation` stands
    /// in no part of it.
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

    /// `expected_panic_in` reads the attributes of the `fn` whose text
    /// [`Self::control_text_in`] gives for `test`, and gives [`ExpectedPanic::NoText`] for an id
    /// with no such `fn`. One selection gives that text and this answer.
    /// The attributes are read from the item of [`Self::own_text_in`]: an attribute over
    /// several lines in the run that the function owns stands above that item.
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
        let (scopes, span) = self.definition(test, crate_name, start, build, gate)?;
        let Some(span) = span else {
            return Ok(ExpectedPanic::NoText);
        };
        let scope = &scopes[0];
        let own = span.start + one_line_start(&scope.code[span.clone()]);
        Ok(expected_panic(&scope.text, &scope.code, own..span.end))
    }

    /// `ignores_in` reads the attributes of the `fn` whose text [`Self::control_text_in`]
    /// gives for `test`, as [`Self::expected_panic_in`] reaches them, and gives what each
    /// one that applies `ignore` says: none for an id with no such `fn`.
    ///
    /// # Errors
    ///
    /// The errors of [`Self::control_text_in`].
    pub fn ignores_in(
        &mut self,
        test: &str,
        crate_name: &OsStr,
        start: Start<'_>,
        build: &str,
        gate: &mut Gate<'_>,
    ) -> Result<Vec<Ignore>, PathError> {
        let (scopes, span) = self.definition(test, crate_name, start, build, gate)?;
        let Some(span) = span else {
            return Ok(Vec::new());
        };
        let scope = &scopes[0];
        let own = span.start + one_line_start(&scope.code[span.clone()]);
        Ok(ignores(&scope.text, &scope.code, own..span.end))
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
        if held.is_none() {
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

    /// [`Self::declares_test_in`] for a reader that holds no build, by the gate of
    /// [`Self::control_text_from`].
    #[cfg(test)]
    pub(super) fn declares_test_from(
        &mut self,
        test: &str,
        crate_name: &OsStr,
        start: Start<'_>,
    ) -> Result<bool, PathError> {
        self.declares_test_in(test, crate_name, start, "", &mut constant_gate)
    }

    /// `declares_test_in` returns whether the one `fn` that `test` names by the lookup of
    /// [`Self::control_text_in`] holds the attribute `#[test]`, whole and direct, in its run, for
    /// the one build named `build`, for which `gate` answers.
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
        Ok(match (leaf(test), &scopes[..]) {
            (Some(name), [scope]) => scope.declares(name, gate),
            _ => false,
        })
    }

    /// `unread_in` returns whether the one build named `build` can hold `test` in a form that the
    /// lookup of [`Self::control_text_in`] does not read: behind a module declared in such a form,
    /// in one of two scopes that the module path reaches, as a function of the name that the
    /// lookup refuses or finds twice, or in the file of an `include!` that stays as written in a
    /// scope with no such module or function. So can a build in whose scope a header of the module
    /// or of the function stands that the lookup does not see, as one behind another item on its
    /// line, whatever `cfg` it stands under, and a build whose one function of the name is no
    /// `#[test]` and has another attribute than `cfg`, which can make it one. A `false` of
    /// [`Self::declares_test_in`] with a `true` here is no proof that the build lacks the test. Any
    /// other macro call that expands to the function is not seen.
    ///
    /// # Errors
    ///
    /// The errors of [`Self::control_text_in`].
    pub fn unread_in(
        &mut self,
        test: &str,
        crate_name: &OsStr,
        start: Start<'_>,
        build: &str,
        gate: &mut Gate<'_>,
    ) -> Result<bool, PathError> {
        let Some(name) = leaf(test) else {
            return Ok(false);
        };
        let scopes = self.rooted(test, crate_name, start, build, gate)?;
        Ok(match &scopes[..] {
            // The way ends in the last scope that the build holds. An include of that scope can go on
            // with it, and so can a declaration of its next module that no walk sees.
            [] => {
                let mut way = test;
                while let Some((above, _)) = way.rsplit_once("::") {
                    let scopes = self.rooted(above, crate_name, start, build, gate)?;
                    if !scopes.is_empty() {
                        let module = above.rsplit("::").next().unwrap_or(above);
                        let declared = &mut self.declared;
                        for scope in scopes.iter() {
                            if includes_item(&scope.code)
                                || scope.headers("mod", module)
                                    > declared.count(&scope.text, module, &scope.file)?
                            {
                                return Ok(true);
                            }
                        }
                        return Ok(false);
                    }
                    way = above;
                }
                false
            }
            [scope] if scope.read => {
                let items = scope.placed(name, gate);
                items.is_none_or(|items| match &items[..] {
                    [] => {
                        let seen = scope.functions().get(name).map_or(0, Vec::len);
                        includes_item(&scope.code) || scope.headers("fn", name) > seen
                    }
                    [item] => !item.test && marked(&scope.code[item.span.clone()]),
                    _ => true,
                })
            }
            _ => true,
        })
    }
}

/// `identifiers` checks whether every segment of `test` is a Rust identifier: an optional
/// `r#`, one character of XID_Start or `_`, then characters of XID_Continue, other than a
/// lone `_`, and in NFC. Empty segments and macro
/// metavariables such as `$case` fail the identifier check.
fn identifiers(test: &str) -> bool {
    test.split("::").all(|segment| {
        identifier(segment).is_some_and(|(raw, word)| {
            2 * usize::from(raw) + word.len() == segment.len() && word != "_" && is_nfc(word)
        })
    })
}

#[cfg(test)]
#[path = "reader_tests.rs"]
mod tests;
