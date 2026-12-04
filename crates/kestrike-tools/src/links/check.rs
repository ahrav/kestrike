use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::os::fd::OwnedFd;
use std::path::Path;

use super::anchor::{Across, anchor, resolved_under};
use super::next;
use super::registry::{self, ACTION, Model, Registry};
use super::{Definitions, Failed, Failure, Links, Started, start};
use crate::text::{Text, text};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The refusals in order; an empty list is a pass.
    Refused(Vec<Text>),
    /// The one line that ends the check, in place of every refusal gathered before it.
    Ended(Text),
    /// `stop` returned `true` before the start, before a request to the child, or while a cited
    /// file that the check reads itself was under a write lease.
    Stopped,
}

pub(super) enum End {
    Line(Text),
    Stopped,
}

pub(super) struct Asker<'a> {
    links: Links,
    stop: &'a mut dyn FnMut() -> bool,
}

impl Asker<'_> {
    /// `stopped` polls `stop` once during a write-lease wait.
    pub(super) fn stopped(&mut self) -> bool {
        (self.stop)()
    }
    pub(super) fn ask<T>(
        &mut self,
        call: impl FnOnce(&mut Links) -> Result<T, Failure>,
    ) -> Result<T, End> {
        if (self.stop)() {
            return Err(End::Stopped);
        }
        call(&mut self.links).map_err(|failure| End::Line(child_failed(&failure)))
    }
}

fn child_failed(failure: &Failure) -> Text {
    text!("the check stopped: ", failure.0)
}

pub(super) fn raised(class: &Text, text: &Text) -> Text {
    text!("the check stopped on ", class, ": ", text)
}

pub(super) fn typed(what: &str, file: &str, class: &Text) -> Text {
    text!(
        "the check stopped on TypeError: ",
        what,
        " of ",
        file,
        " gives a ",
        class
    )
}

/// `root` is absolute with every link resolved, holds no `..` part, and starts with one slash or
/// with three or more, which compare as one. `check` compares paths against `root` as given. If
/// `root` violates these requirements, `check` classifies every model and anchor as outside the
/// tree.
///
/// `check` treats an enrolled model or anchor file as outside the tree when path resolution stops
/// at a symlink cycle. A row's anchor passes when its tree-relative path is in normal form and
/// resolves to a regular file under `root`, its quote matches exactly once in that file, and its
/// digest, if present, equals the digest of the Rust item the quote opens. For `.rs` files, `check`
/// counts a match when its span contains a non-whitespace character in the judge's masked text.
/// The judge blanks each comment, each string and character literal behind its opening quote, and
/// each raw literal behind its `r`; a `b` or `c` prefix stays. In every other file, `check` counts
/// each occurrence of the quote.
#[must_use]
pub fn check(
    root: &Path,
    env: &[(OsString, OsString)],
    errors: OwnedFd,
    stop: &mut dyn FnMut() -> bool,
) -> Outcome {
    let registry = match registry::read(root) {
        Ok(registry) => registry,
        Err(line) => return Outcome::Ended(line),
    };
    if stop() {
        return Outcome::Stopped;
    }
    let links = match start(root, env, errors) {
        Ok(Started::Loaded(links)) => links,
        Ok(Started::Refused { file, error }) => {
            return Outcome::Ended(text!(file, " cannot be loaded: ", error));
        }
        Ok(Started::Unrendered { class, text, .. }) => {
            return Outcome::Ended(raised(&class, &text));
        }
        Err(failure) => return Outcome::Ended(child_failed(&failure)),
    };
    let mut asker = Asker { links, stop };
    let judged = judge(root, &registry, &mut asker);
    let closed = asker.links.close();
    match (judged, closed) {
        (Err(End::Stopped), _) => Outcome::Stopped,
        (Err(End::Line(line)), _) => Outcome::Ended(line),
        (Ok(_), Err(failure)) => Outcome::Ended(child_failed(&failure)),
        (Ok(refusals), Ok(())) => Outcome::Refused(refusals),
    }
}

fn judge(root: &Path, registry: &Registry, asker: &mut Asker<'_>) -> Result<Vec<Text>, End> {
    let mut refusals = Vec::new();
    let mut known: BTreeMap<Text, BTreeSet<Text>> = BTreeMap::new();
    for model in &registry.models {
        let path = &model.path;
        let Some((name, file)) = inside(root, path) else {
            refusals.push(text!(
                path,
                ": an enrolled model must be named tla/<file> and lie in tla/ of the tree, where \
                 tla/check.py reads its models"
            ));
            continue;
        };
        // `inside` tested the resolved path, and this read opens the cited name under `root`. A
        // link that the walk cannot inspect, below a path of `PATH_MAX` bytes or more, can lead
        // this read out of the tree.
        let read = registry::utf8(&root.join(&file));
        let model_text = match read {
            Ok(read) => Text::from(read),
            Err(reason) => return Err(End::Line(text!(path, " cannot be read: ", reason))),
        };
        let Some((body, defined)) = actions(asker, &model_text)? else {
            refusals.push(text!(path, ": the model defines no Next"));
            continue;
        };
        let Some(body) = next::unbound(&body) else {
            refusals.push(text!(
                path,
                ": a quantifier bound in Next reaches the end of Next without its ':'"
            ));
            continue;
        };
        let (defined, unnamed) = named(asker, &body, &defined)?;
        for piece in unnamed {
            refusals.push(text!(
                path,
                ": the disjunct ",
                piece.repr(),
                " of Next names no definition or takes a step of its own"
            ));
        }
        let covered = coverage(asker, &name)?;
        for action in defined.difference(&covered) {
            refusals.push(text!(
                path,
                ": action ",
                action,
                " of Next is in no completing case's coverage in tla/check.py"
            ));
        }
        for action in covered.difference(&defined) {
            refusals.push(text!(
                path,
                ": coverage name ",
                action,
                " in tla/check.py is no action of Next"
            ));
        }
        known.insert(path.clone(), defined);
    }
    let mut seen: BTreeMap<(Text, Text, Text), usize> = BTreeMap::new();
    let mut across = Across::default();
    let enrolled: BTreeMap<&Text, &Model> = registry
        .models
        .iter()
        .map(|model| (&model.path, model))
        .collect();
    for row in &registry.rows {
        let label = text!(row.model, " ", row.kind, " ", row.name);
        let Some(model) = enrolled.get(&row.model) else {
            refusals.push(text!(label, ": the row's model is not enrolled"));
            continue;
        };
        if !model.kinds.contains(&row.kind) {
            refusals.push(text!(
                label,
                ": ",
                row.model,
                " does not enroll ",
                row.kind,
                " rows"
            ));
            continue;
        }
        if let Some(actions) = known.get(&row.model)
            && !actions.contains(&row.name)
        {
            refusals.push(text!(
                label,
                ": the row names no ",
                row.kind,
                " of ",
                row.model
            ));
        }
        let key = (row.model.clone(), row.kind.clone(), row.name.clone());
        let count = seen.entry(key).or_default();
        *count += 1;
        if *count == 2 {
            refusals.push(text!(label, ": two rows name this ", row.kind));
        }
        if row.anchors.is_some() == row.abstraction {
            let held = if row.abstraction { "both" } else { "neither" };
            refusals.push(text!(
                label,
                ": the row holds ",
                held,
                " of an anchor and an abstraction text"
            ));
        }
        for (number, held) in row.anchors.iter().flatten().enumerate() {
            let label = text!(label, " anchor ", number);
            refusals.extend(anchor(asker, &mut across, root, &label, held)?);
        }
    }
    for (model, actions) in &known {
        for action in actions {
            let key = (model.clone(), Text::from(ACTION), action.clone());
            if !seen.contains_key(&key) {
                refusals.push(text!(model, " action ", action, ": the action has no row"));
            }
        }
    }
    Ok(refusals)
}

fn inside(root: &Path, path: &Text) -> Option<(Text, OsString)> {
    let (head, name) = path.rpartition(b'/');
    if head != "tla" || name.is_empty() || name == "." {
        return None;
    }
    resolved_under(root, path)?;
    Some((name, path.to_os()?))
}

type NextBody = (Vec<u32>, BTreeSet<Text>);

fn actions(asker: &mut Asker<'_>, text: &Text) -> Result<Option<NextBody>, End> {
    match asker.ask(|links| links.definitions(text))? {
        Ok(Definitions { next: None, .. }) => Ok(None),
        Ok(Definitions {
            names,
            next: Some(body),
        }) => {
            let mut defined: BTreeSet<Text> = names.into_iter().collect();
            defined.remove(&Text::from("Next"));
            Ok(Some((next::unquoted(&next::points(&body)), defined)))
        }
        Err(Failed::Exception { text, .. } | Failed::Exit { text, .. }) => Err(End::Line(text!(
            "the definition reader of tla/check.py refuses the model: ",
            text
        ))),
        Err(Failed::Rendering { class, text } | Failed::Reading { class, text }) => {
            Err(End::Line(raised(&class, &text)))
        }
        Err(Failed::Type { class }) => Err(End::Line(typed("definitions", "tla/check.py", &class))),
    }
}

/// `named` relies on `identifiers` returning one list per text in request order: each `true`
/// entry in `asked` consumes one list, and `body` consumes the last.
fn named(
    asker: &mut Asker<'_>,
    body: &[u32],
    defined: &BTreeSet<Text>,
) -> Result<(BTreeSet<Text>, Vec<Text>), End> {
    let pieces: Vec<(&[u32], bool)> = next::disjuncts(body)
        .into_iter()
        .filter(|piece| next::structured(piece))
        .map(|piece| (piece, !next::steps(piece)))
        .collect();
    let mut texts: Vec<Text> = pieces
        .iter()
        .filter(|(_, asked)| *asked)
        .map(|(piece, _)| next::text_of(piece))
        .collect();
    texts.push(next::text_of(body));
    let lists = match asker.ask(|links| links.identifiers(&texts))? {
        Ok(lists) => lists,
        Err(Failed::Type { class }) => {
            return Err(End::Line(typed(
                "findall of IDENTIFIER",
                "tla/check.py",
                &class,
            )));
        }
        Err(
            Failed::Exception { class, text }
            | Failed::Exit { class, text }
            | Failed::Rendering { class, text }
            | Failed::Reading { class, text },
        ) => return Err(End::Line(raised(&class, &text))),
    };
    let mut lists = lists.into_iter();
    let mut taken = || {
        lists
            .next()
            .expect("the child answers one list for each text")
    };
    let mut unnamed = Vec::new();
    for (piece, asked) in pieces {
        let names = asked && taken().iter().any(|name| defined.contains(name));
        if !names {
            unnamed.push(next::collapsed(piece));
        }
    }
    let named = taken()
        .into_iter()
        .filter(|name| defined.contains(name))
        .collect();
    Ok((named, unnamed))
}

fn coverage(asker: &mut Asker<'_>, name: &Text) -> Result<BTreeSet<Text>, End> {
    match asker.ask(|links| links.cases(name))? {
        Ok(rows) => Ok(rows.into_iter().flatten().flatten().collect()),
        Err(Failed::Exception { text, .. } | Failed::Exit { text, .. }) => Err(End::Line(text!(
            "tla/check.py cannot list its cases: ",
            text
        ))),
        Err(Failed::Rendering { class, text } | Failed::Reading { class, text }) => {
            Err(End::Line(raised(&class, &text)))
        }
        Err(Failed::Type { class }) => Err(End::Line(typed("cases", "tla/check.py", &class))),
    }
}
