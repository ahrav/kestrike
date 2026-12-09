//! [`history_names`] reads the quoted history names from the world tests' sources, so a history
//! resolves by name directly from source. A constructor is a `fn` whose first parameter is
//! `name: &'static str` and that returns a `History`; a name is the string literal a constructor
//! call passes first inside a `[History; N]` array that `every` or `scenarios` of `histories.rs`
//! chains.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::LazyLock;

use regex::Regex;

use super::fault::Fault;
use super::module_walk::{ModuleWalk, Read};
use super::world_tests::{WORLD_TESTS, array_bodies, fn_body, starts_word};
use crate::classes::{SPACE, WORD, compiled, is_word};
use crate::control_text::word_of;
use crate::json::Text;
use crate::text::text;

/// A chained array: group 1 is its module path, each name with its `::`, and group 2 its name.
static CHAINED: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"((?:{WORD}+::)*)([A-Z][A-Z0-9_]*){SPACE}*\.iter\(\)"
    ))
});

/// The header of a `fn` whose first parameter is a history's name; group 1 is the `fn`'s name,
/// and the parenthesis that opens its parameter list stands behind that name.
static CONSTRUCTOR: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"fn ((?:r#)?{WORD}+)\({SPACE}*name: &'static str")));

static RETURNS_HISTORY: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"\A{SPACE}*->{SPACE}*History")));

static HISTORY_ARRAY: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"const ({WORD}+): \[History; \d+\] = \[")));

/// A call: group 1 is the called name, and the match ends behind the quote of its first
/// argument.
static CALL: LazyLock<Regex> = LazyLock::new(|| compiled(&format!(r#"({WORD}+)\({SPACE}*""#)));

/// The offset past the parenthesis that closes the one at `opened`, or `None`. A parameter
/// list runs to it, so the parentheses of a tuple parameter stand inside the list.
fn closing_parenthesis(masked: &str, opened: usize) -> Option<usize> {
    let mut depth = 0_usize;
    for (at, byte) in masked.bytes().enumerate().skip(opened) {
        match byte {
            b'(' => depth += 1,
            b')' => depth = depth.checked_sub(1)?,
            _ => continue,
        }
        if depth == 0 {
            return Some(at + 1);
        }
    }
    None
}

fn constructors(masked: &str) -> impl Iterator<Item = &str> {
    CONSTRUCTOR
        .captures_iter(masked)
        .filter(|header| starts_word(masked, header.get_match().start()))
        .filter_map(move |header| {
            let name = header.get(1).expect("the name always takes part");
            let closed = closing_parenthesis(masked, name.end())?;
            let returned = RETURNS_HISTORY.find(&masked[closed..])?;
            let rest = &masked[closed + returned.end()..];
            (!rest.starts_with(is_word)).then(|| word_of(name.as_str()))
        })
}

/// `history_names` returns the quoted history names of the world tests under `top`. A name
/// with and without `r#` is one constructor.
///
/// # Errors
///
/// `history_names` returns the `Unreadable` fault of `histories.rs` or of a chained file, and a
/// `Crash` fault with `histories.rs chains <path><NAME>, whose module it does not declare` or
/// `histories.rs chains <NAME>, which <file> declares as no [History; N] array`, the arrays of
/// one file in the order of their names.
pub fn history_names(top: &Path) -> Result<HashSet<Text>, Fault> {
    let under = top.join(WORLD_TESTS);
    let root = under.join("histories.rs");
    let walk = ModuleWalk::new(&under);
    let histories = walk.read(&root)?;
    let masked = histories.source().views.masked();
    let chains = format!(
        "{}{}",
        fn_body(masked, "every"),
        fn_body(masked, "scenarios")
    );
    let mut chained: Vec<(PathBuf, BTreeSet<&str>)> = Vec::new();
    for found in CHAINED.captures_iter(&chains) {
        if !starts_word(&chains, found.get_match().start()) {
            continue;
        }
        let (path, name) = (
            found.get(1).expect("the path always takes part").as_str(),
            found.get(2).expect("the name always takes part").as_str(),
        );
        let parts: Vec<&str> = path.split("::").filter(|part| !part.is_empty()).collect();
        let Some(way) = walk.module_walk(&root, &parts, false)? else {
            return Err(Fault::new(
                "Crash",
                format!("histories.rs chains {path}{name}, whose module it does not declare"),
            ));
        };
        match chained.iter_mut().find(|(file, _)| file == way.file()) {
            Some((_, names)) => {
                names.insert(name);
            }
            None => chained.push((way.file().to_owned(), BTreeSet::from([name]))),
        }
    }
    let mut sources: BTreeMap<&Path, Rc<Read>> = BTreeMap::new();
    let resolved = histories.source().file.clone();
    let files = chained.iter().map(|(file, _)| file.as_path());
    for file in std::iter::once(resolved.as_path()).chain(files) {
        sources.insert(file, walk.read(file)?);
    }
    let made: HashSet<&str> = sources
        .values()
        .flat_map(|read| constructors(read.source().views.masked()))
        .collect();
    let mut names = HashSet::new();
    if made.is_empty() {
        return Ok(names);
    }
    for (file, arrays) in &chained {
        let views = &sources[file.as_path()].source().views;
        let masked = views.masked();
        let bodies = array_bodies(masked, &HISTORY_ARRAY);
        for array in arrays {
            let Some(body) = bodies.get(array) else {
                let shown = file.file_name().map(Text::from_os).unwrap_or_default();
                return Err(Fault::new(
                    "Crash",
                    text!(
                        "histories.rs chains ",
                        *array,
                        ", which ",
                        shown,
                        " declares as no [History; N] array"
                    ),
                ));
            };
            for call in CALL.captures_iter(&masked[body.clone()]) {
                let called = call.get(1).expect("the name always takes part").as_str();
                let quote = body.start + call.get_match().end() - 1;
                if made.contains(called)
                    && let Some(value) = views.string(quote)
                {
                    names.insert(Text::from(value));
                }
            }
        }
    }
    Ok(names)
}
