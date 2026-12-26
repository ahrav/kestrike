//! The module checks whether a producer or a campaign anchor resolves to a declaration of a Rust
//! file inside the checkout, and whether a ticket or a hand-off source matches the format
//! required for its source kind. [`classed`] judges an anchor in one order and returns at the first
//! test that fails: the path and the symbol are filled texts, the symbol has a declaration's or a
//! variant's form, the cited path's text does not end in `.py`, the path resolves inside the
//! repository where the caller gives no target, the resolved path's last name does not end in `.py`
//! and is longer than `.rs` and ends in it, the file stands below the root, a producer's path names
//! no test code, the file reads, the lister lists it, a producer's file is placed and is no test
//! code by the lines that declare its module, and the file declares the symbol. A path that ends in
//! `.py`, as cited or as resolved, gets one fixed sentence at its turn: the tree holds no Python
//! source, and the check starts no interpreter to read one.

use std::path::PathBuf;

use super::gates::{Stopped, stopped_gates};
use super::lister::rust_declarations;
use super::patterns::{DECLARATION, OWNER, VARIANT};
use super::records::spelled_path;
use super::repository::{Sources, test_code};
use super::spelled::components;
use super::values::{text, texts};
use super::vocabulary::{HANDOFF, LABELS, SOURCES};
use crate::hit_gate::{Form, Kind, Refusal, read_file};
use crate::json::{Object, Value};
use crate::paths;
use crate::text::{Text, text};

/// This item names `crate::ownership::execute_access`, so the function counts as used in every
/// Linux build of the crate, the builds that define it, and the lints pass over the file that
/// defines it. Nothing calls it through the item, which leaves with the function.
#[cfg(target_os = "linux")]
const _: fn(&std::path::Path) -> std::io::Result<()> = crate::ownership::execute_access;

/// The answer [`classed`] gives for an anchor. Each member but `Production` holds the problem
/// [`resolve`] returns for that anchor.
///
/// The check judges a link's cited path by its text first: a link whose cited text ends in `.py`
/// is refused whatever it leads to. Past that test it judges a link by its target: by the
/// target's last name, by the target's path and by the target's place in its own tree. A Rust
/// producer link is `Unplaced` when the walk finds no placement for its target, and
/// `Excluded` when the target's tree places it under a test gate or holds it below a `tests`
/// directory, though the crate that holds the link compiles each.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Anchor {
    /// The anchor resolves to a declaration. For a producer, the declaration belongs to the
    /// production build.
    Production,
    /// The check's own finding that the anchor names no production declaration: the source is
    /// test code by its path or by the walk's gated answer, the source declares no such item
    /// outside test items, or the symbol has a form the anchor's pattern does not read. A
    /// constant under `pub(in path)` has such a form, though a build compiles it.
    Excluded(Text),
    /// The walk listed the tracked regular files above the producer's source, scanned the tracked
    /// regular `.rs` files beside a source other than `mod.rs`, and found no placement for the
    /// source among the declarations and crate roots the walk checks. For a source named `mod.rs`
    /// the walk reads the files above alone. A compiled source can be `Unplaced` when the walk
    /// skips its declaration. Among those sources are one that an inline module declares, one
    /// that a `#[path]` line of a file in another directory declares, a `mod.rs` that a `#[path]`
    /// line of a file in its own directory declares, and one whose declaring file is a tracked
    /// symbolic link.
    Unplaced(Text),
    /// The check could not judge the anchor: the source's read, its listing or the walk above it
    /// was refused, the anchor names no path and symbol, the path does not resolve below the
    /// root, or the source is no Rust file, a Python file among them.
    Refused(Text),
}

impl Anchor {
    pub fn problem(self) -> Option<Text> {
        match self {
            Self::Production => None,
            Self::Excluded(text) | Self::Unplaced(text) | Self::Refused(text) => Some(text),
        }
    }
}

/// `resolve` checks the `path` and `symbol` strings in `source`. It returns `Ok(Some(problem))` for
/// an invalid anchor or `Ok(None)` where the path resolves to a Rust file below the root of
/// `sources` that declares the symbol. For every `sources`, an anchor whose symbol is a declaration
/// or an enum variant and whose cited path's bytes end in `.py`, a path that is `.py` alone among
/// them, is invalid, with the problem `source <path> is a Python file, and this check reads Rust
/// sources alone`, whatever the file holds and whether or not it exists: `resolve` judges the cited
/// path by its text, ahead of a target and of any look at the file system. An anchor of such a
/// symbol whose resolved path's last name ends in `.py`, a name that is `.py` alone among them, has
/// the same problem. `resolve` judges a given `target` by that name first, ahead of the check of
/// its components against the root and of any read of the file. Where the caller gives no target,
/// `spelled_path` resolves the path first, and its problem stands for a path that does not resolve
/// or that leads outside the repository, whatever the name it leads to; a path it resolves is
/// judged by its last name next, ahead of any read of the file. `resolve` starts no interpreter.
/// With `producer` set, `resolve` rejects test files and
/// requires the Rust declaration to belong to the production build; a Rust producer is also test code
/// where `spelled_gates` finds every line that declares its module gated out of a build without
/// `test`. `resolve` prefixes a refusal of the lister or `spelled_gates` with
/// `source <path>`. The root of `sources` is an absolute, resolved path, since `resolve` compares the
/// target's components with it.
///
/// Where the caller supplies no `target`, `resolve` resolves `path` with `spelled_path`. The text
/// that names the target keeps the spelling of each component of `path` that survives the
/// resolution, and holds a link's target as its bytes decode. The walk of `spelled_gates` and the
/// `PosixPath(...)` inside a refused read of the source take that text, and the `source <path>`
/// before them quotes `path` as given. A folder or a file name of that text that spells the UTF-8
/// bytes of a character as surrogate escapes equals no tracked name. When the caller supplies
/// `target`, `resolve` takes it as that text: the anchor's resolved path as the caller spells it.
/// Supplied `content` holds the bytes the caller read from that file. With `content` set to `None`,
/// `resolve` reads the file the text's bytes name and requires a regular file within the blob limit
/// of `sources`; a text that encodes to no path is a problem of that read. `resolve` judges the
/// resolved name and then opens the file by that name, with an open that follows links, so its
/// answer holds for a path that stays stable from the resolution to the read: the caller reads a
/// tree that no writer changes during the call. A component or a link replaced in between is read
/// as it then stands, under the verdict of the name judged before.
///
/// Judging an anchor can start the build of the lister and the lister through
/// `output_within`, and Git's listing of the tracked files through `command_within`, each under the
/// limit of `sources` and under the conditions `output_within` states: the call is each child's only
/// waiter until the child is reaped, SIGCHLD stays at its default disposition or at a handler without
/// `SA_NOCLDWAIT`, and SIGPIPE stays ignored until the call returns.
///
/// # Errors
///
/// `resolve` returns [`Refusal::fault`] if `source` is not an object. Once the path, the symbol and
/// the suffix pass, it returns a fault where the text of `target` names the root, lies outside the
/// root's text or holds a `..` component below it. A given `target` is the text of an absolute,
/// resolved path, since the root check compares the leading slashes and the components of the two
/// texts. `resolve` also propagates faults of the read, the lister and
/// `spelled_gates`.
pub fn resolve(
    sources: &mut Sources,
    source: &Value,
    producer: bool,
    content: Option<&[u8]>,
    target: Option<&Text>,
) -> Result<Option<Text>, Refusal> {
    classed(sources, source, producer, content, target).map(Anchor::problem)
}

/// `classed` judges an anchor as [`resolve`] does, on its conditions and with its faults, and
/// returns the [`Anchor`] for the answer `resolve` gives. It walks a producer's Rust source
/// through `stopped_gates`, the walk of `spelled_gates`, so only such an anchor is `Unplaced`.
pub fn classed(
    sources: &mut Sources,
    source: &Value,
    producer: bool,
    content: Option<&[u8]>,
    target: Option<&Text>,
) -> Result<Anchor, Refusal> {
    let Value::Object(members) = source else {
        return Err(Refusal::fault(Text::from(
            "an anchor to resolve is no object",
        )));
    };
    let (path, symbol) = match (members.get("path"), members.get("symbol")) {
        (Some(Value::String(path)), Some(Value::String(symbol)))
            if !path.is_empty() && !symbol.is_empty() =>
        {
            (path, symbol)
        }
        _ => return Ok(Anchor::Refused(Text::from("names no path and symbol"))),
    };
    let variant = VARIANT.fullmatch(symbol);
    if !(DECLARATION.fullmatch(symbol) || variant) {
        return Ok(Anchor::Excluded(text!(
            "symbol ",
            symbol.repr(),
            " is no declaration or enum variant"
        )));
    }
    let python = || {
        Anchor::Refused(text!(
            "source ",
            path,
            " is a Python file, and this check reads Rust sources alone"
        ))
    };
    // A cited path whose bytes end in `.py` is refused by its own text, a path that is `.py` alone
    // among them, ahead of a target and of any look at the file system. The resolved path is
    // judged below, by the same test of its last name.
    if path.as_bytes().ends_with(b".py") {
        return Ok(python());
    }
    let (file, spelled) = match target {
        Some(target) => (target.to_os().map(PathBuf::from), target.clone()),
        None => match spelled_path(sources.root(), path) {
            Ok((file, spelled)) => (Some(file), spelled),
            Err(problem) => return Ok(Anchor::Refused(problem)),
        },
    };
    let names: Vec<Text> = components(&spelled).collect();
    let last = names.last().map_or(&[][..], |name| name.as_bytes());
    if last.ends_with(b".py") {
        return Ok(python());
    }
    if !(last.len() > ".rs".len() && last.ends_with(b".rs")) {
        return Ok(Anchor::Refused(text!(
            "source ",
            path,
            " is no Rust file, and this check reads Rust sources alone"
        )));
    }
    let root = Text::from_os(sources.root().as_os_str());
    let above: Vec<Text> = components(&root).collect();
    let rooted = |text: &Text| paths::root(text.as_bytes());
    let parts = (rooted(&spelled) == rooted(&root) && names.starts_with(&above))
        .then(|| &names[above.len()..])
        .filter(|parts| !parts.is_empty() && parts.iter().all(|part| *part != ".."))
        .ok_or_else(|| {
            Refusal::fault(text!(
                "the source ",
                spelled.repr(),
                " is not below the root"
            ))
        })?;
    let tested = || text!("producer ", path, " is test code");
    if producer && test_code(parts)? {
        return Ok(Anchor::Excluded(tested()));
    }
    let read;
    let bytes = match content {
        Some(content) => content,
        None => {
            let named = text!("source ", path);
            let written = |text: &Text| text!(&named, " PosixPath(", text.repr(), ")");
            let Some(file) = &file else {
                return Ok(Anchor::Refused(text!(
                    written(&spelled),
                    " is unreadable: surrogates not allowed"
                )));
            };
            match read_file(file, Form::Path, &named, Some(sources.blob_limit())) {
                Ok(data) => {
                    read = data;
                    &read
                }
                Err(refusal) if refusal.kind() == Kind::Refused => {
                    let decoded = written(&Text::from_os(file.as_os_str()));
                    return Ok(Anchor::Refused(
                        refusal.sentence().replace(&decoded, &written(&spelled)),
                    ));
                }
                Err(fault) => return Err(fault),
            }
        }
    };
    let content = String::from_utf8_lossy(bytes);
    let named = |joint: &str, refusal: &Refusal| text!("source ", path, joint, refusal.sentence());
    let wrapped = |refusal: Refusal| match refusal.kind() {
        Kind::Refused => Ok(Anchor::Refused(named(": ", &refusal))),
        _ => Err(refusal),
    };
    let rows = match rust_declarations(sources, &content) {
        Ok(rows) => rows,
        Err(refusal) => return wrapped(refusal),
    };
    let declared = scoped(symbol.as_bytes());
    let found = rows.iter().any(|row| {
        (*row.kind() == "variant") == variant
            && match declared {
                None => row.text() == symbol,
                Some(declared) => unscoped(row.text().as_bytes(), |_| true) == Some(declared),
            }
            && (*row.build() == "production" || !producer)
    });
    if producer {
        match stopped_gates(sources, &spelled) {
            Ok(true) => return Ok(Anchor::Excluded(tested())),
            Ok(false) => {}
            Err(Stopped::Absent(end)) => return Ok(Anchor::Unplaced(named(": ", &end))),
            Err(Stopped::Undecoded(refusal) | Stopped::Other(refusal)) => {
                return wrapped(refusal);
            }
        }
    }
    if found {
        Ok(Anchor::Production)
    } else {
        Ok(Anchor::Excluded(text!(
            path,
            " declares no ",
            symbol.repr(),
            " outside test items"
        )))
    }
}

/// `scoped` returns `Some(suffix)` after `pub ` or `pub(scope) ` when the suffix is LF-free and any
/// scope consists of one or more lowercase ASCII letters. Otherwise it returns `None`. A row matches
/// a scoped symbol where the bytes after the row's own `pub ` or `pub(...) ` prefix equal the suffix,
/// and an unscoped symbol where the row's text equals it.
fn scoped(symbol: &[u8]) -> Option<&[u8]> {
    unscoped(symbol, |scope| {
        !scope.is_empty() && scope.iter().all(u8::is_ascii_lowercase)
    })
    .filter(|declared| !declared.contains(&b'\n'))
}

/// `unscoped` returns the bytes after `pub ` or after `pub(<scope>) `, where the scope ends at the
/// first `)` and passes `allowed`.
fn unscoped(text: &[u8], allowed: impl Fn(&[u8]) -> bool) -> Option<&[u8]> {
    let rest = text.strip_prefix(b"pub")?;
    let rest = match rest.strip_prefix(b"(") {
        Some(inside) => {
            let end = inside.iter().position(|&byte| byte == b')')?;
            if !allowed(&inside[..end]) {
                return None;
            }
            &inside[end + 1..]
        }
        None => rest,
    };
    rest.strip_prefix(b" ")
}

/// An object's keys are distinct, so equal counts and the presence of each of the distinct `keys`
/// give the same keys.
fn keyed(members: &Object, keys: &[&str]) -> bool {
    members.iter().count() == keys.len() && keys.iter().all(|key| members.get(key).is_some())
}

/// `source_problem` returns the problem of one field source, or `None`: a producer names a production
/// file and declaration, a campaign its computation and an optional anchor, a ticket its owner and
/// draft text, and a hand-off the completion plan's report unit, labels of [`LABELS`] and draft text.
///
/// A producer and an anchored campaign go to [`resolve`], which can start children. Until the call
/// returns, the caller keeps the conditions [`resolve`] states: the call is each child's only waiter
/// until the child is reaped, SIGCHLD stays at its default disposition or at a handler without
/// `SA_NOCLDWAIT`, and SIGPIPE stays ignored.
///
/// # Errors
///
/// `source_problem` propagates errors from [`resolve`] for producers and anchored campaigns.
pub fn source_problem(sources: &mut Sources, source: &Value) -> Result<Option<Text>, Refusal> {
    let problem = |sentence: &str| Ok(Some(Text::from(sentence)));
    let kind = match source {
        Value::Object(members) => match members.get("kind") {
            Some(Value::String(kind)) if SOURCES.iter().any(|known| *kind == *known) => {
                Some((members, kind))
            }
            _ => None,
        },
        _ => None,
    };
    let Some((members, kind)) = kind else {
        return problem("kind is not one of ('producer', 'campaign', 'ticket', 'handoff')");
    };
    if *kind == "producer" {
        if !keyed(members, &["kind", "path", "symbol"]) {
            return problem("a producer names other keys than a path and a symbol");
        }
        return resolve(sources, source, true, None, None);
    }
    if *kind == "campaign" {
        let anchored = keyed(members, &["kind", "computation", "path", "symbol"]);
        let shaped = keyed(members, &["kind", "computation"]) || anchored;
        if !(shaped && members.get("computation").is_some_and(text)) {
            return problem("a campaign source names no computation or more than one anchor");
        }
        return if anchored {
            resolve(sources, source, false, None, None)
        } else {
            Ok(None)
        };
    }
    let owner = match members.get("owner") {
        Some(Value::String(owner))
            if !owner.is_empty() && members.get("draft").is_some_and(text) =>
        {
            owner
        }
        _ => {
            return Ok(Some(text!(
                "a ",
                kind,
                " source names no owner or no draft text"
            )));
        }
    };
    if *kind == "ticket" {
        let shaped = keyed(members, &["kind", "owner", "draft"]) && OWNER.fullmatch(owner);
        return if shaped {
            Ok(None)
        } else {
            problem("a ticket source names other keys or an owner that is not a name")
        };
    }
    if !keyed(members, &["kind", "owner", "draft", "labels"]) || *owner != HANDOFF {
        return problem(
            "an unowned gap hands off to another owner than completion-plan U5 or without labels",
        );
    }
    if !labelled(members.get("labels")) {
        return problem(
            "labels are not drawn from the closed label table {'state': ('published', 'abandoned'), 'bound': ('entries', 'words')}",
        );
    }
    Ok(None)
}

/// `labelled` accepts nonempty objects whose keys appear in [`LABELS`]. Each value must be a nonempty
/// array of pairwise distinct strings allowed for its key.
fn labelled(labels: Option<&Value>) -> bool {
    let Some(Value::Object(labels)) = labels else {
        return false;
    };
    !labels.is_empty()
        && labels.iter().all(|(name, values)| {
            let Some((_, allowed)) = LABELS.iter().find(|(key, _)| *name == *key) else {
                return false;
            };
            let Value::Array(members) = values else {
                return false;
            };
            members.len() <= allowed.len()
                && texts(values)
                && members.iter().all(|value| {
                    matches!(value, Value::String(value) if allowed.iter().any(|known| *value == *known))
                })
        })
}

#[cfg(test)]
#[path = "sources_tests.rs"]
mod tests;
