use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::path::{Component, Path};

use super::anchor::{Across, anchor, line_path};
use super::next;
use super::registry::{self, ACTION, Model, Registry};
use crate::text::{Text, text};
use crate::tla_check::{Case, completes, definitions, identifiers};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The refusals in order; an empty list is a pass.
    Refused(Vec<Text>),
    /// The one line that ends the check, in place of every refusal gathered before it.
    Ended(Text),
    /// `stop` returned `true` after the registry's read, before a library step, before reading a
    /// cited Rust file, or during a write-lease wait on the registry, a model or a cited file.
    Stopped,
}

pub(super) enum End {
    Line(Text),
    Stopped,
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
/// counts a match when its span contains a non-whitespace character in the masked text:
/// [`crate::rust_text::code_text`] blanks each comment, and [`crate::rust_text::masked_literals`]
/// blanks each string and character literal behind its opening quote, and each raw literal behind
/// its `r`; a `b` or `c` prefix stays. In every other file, `check` counts each occurrence of the
/// quote.
///
/// `check` combines coverage from unmodified cases whose expected exit status is zero.
///
/// `check` asks `stop` once after reading the registry, once before each of a model's three
/// library steps, once before reading each cited Rust file, and at each retry of a write-lease
/// wait on the registry, a model or a cited file. `check` runs in the caller's process.
#[must_use]
pub fn check(root: &Path, cases: &[Case], stop: &mut dyn FnMut() -> bool) -> Outcome {
    let registry = match registry::read(root, stop) {
        Ok(registry) => registry,
        Err(End::Stopped) => return Outcome::Stopped,
        Err(End::Line(line)) => return Outcome::Ended(line),
    };
    match judge(root, &registry, cases, stop) {
        Err(End::Stopped) => Outcome::Stopped,
        Err(End::Line(line)) => Outcome::Ended(line),
        Ok(refusals) => Outcome::Refused(refusals),
    }
}

fn judge(
    root: &Path,
    registry: &Registry,
    cases: &[Case],
    stop: &mut dyn FnMut() -> bool,
) -> Result<Vec<Text>, End> {
    live(stop)?;
    let mut refusals = Vec::new();
    let mut known: BTreeMap<Text, BTreeSet<Text>> = BTreeMap::new();
    for model in &registry.models {
        let path = &model.path;
        let Some((name, file)) = inside(root, path) else {
            refusals.push(outside(path));
            continue;
        };
        let Some(model_text) = model_text(root, &file, path, stop)? else {
            refusals.push(outside(path));
            continue;
        };
        live(stop)?;
        let Some((body, defined)) = actions(path, &model_text)? else {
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
        live(stop)?;
        let (defined, unnamed) = named(&body, &defined);
        for piece in unnamed {
            refusals.push(text!(
                path,
                ": the disjunct ",
                piece.repr(),
                " of Next names no definition or takes a step of its own"
            ));
        }
        live(stop)?;
        let covered = coverage(path, &name, cases)?;
        for action in defined.difference(&covered) {
            refusals.push(text!(
                path,
                ": action ",
                action,
                " of Next is in no completing case's coverage in the TLC runner"
            ));
        }
        for action in covered.difference(&defined) {
            refusals.push(text!(
                path,
                ": coverage name ",
                action,
                " in the TLC runner is no action of Next"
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
            refusals.extend(anchor(stop, &mut across, root, &label, held)?);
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

pub(super) fn live(stop: &mut dyn FnMut() -> bool) -> Result<(), End> {
    if stop() { Err(End::Stopped) } else { Ok(()) }
}

fn outside(path: &Text) -> Text {
    text!(
        path,
        ": an enrolled model must be named tla/<file> and lie in tla/ of the tree, where \
         the TLC runner reads its models"
    )
}

fn unread_model(path: &Text, reason: &str) -> End {
    End::Line(text!(line_path(path), " cannot be read: ", reason))
}

pub(super) fn settled<T>(
    stop: &mut dyn FnMut() -> bool,
    mut open: impl FnMut() -> std::io::Result<T>,
) -> Result<std::io::Result<T>, End> {
    let limit = std::time::Instant::now() + std::time::Duration::from_secs(1);
    loop {
        match open() {
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                live(stop)?;
                let left = limit.saturating_duration_since(std::time::Instant::now());
                if left.is_zero() {
                    return Ok(Err(error));
                }
                std::thread::sleep(left.min(crate::process::POLL));
            }
            result => return Ok(result),
        }
    }
}

fn model_text(
    root: &Path,
    file: &std::ffi::OsStr,
    cited: &Text,
    stop: &mut dyn FnMut() -> bool,
) -> Result<Option<String>, End> {
    let file = match settled(stop, || registry::open_model(root, Path::new(file)))? {
        Ok(Some(file)) => file,
        Ok(None) => return Ok(None),
        Err(error)
            if error.raw_os_error() == Some(libc::ELOOP)
                && matches!(
                    crate::paths::walks_whole(root.join(file).as_os_str().as_encoded_bytes()),
                    Ok(false)
                ) =>
        {
            return Ok(None);
        }
        Err(error) => return Err(unread_model(cited, &error.to_string())),
    };
    let bytes =
        registry::model_bytes(file).map_err(|error| unread_model(cited, &error.to_string()))?;
    registry::decoded(bytes)
        .map(Some)
        .map_err(|error| unread_model(cited, &error))
}

pub(super) fn inside(root: &Path, path: &Text) -> Option<(Text, OsString)> {
    let (head, name) = path.rpartition(b'/');
    if head != "tla"
        || name.is_empty()
        || name == "."
        || crate::paths::root(root.as_os_str().as_encoded_bytes()) != "/"
        || root.components().any(|part| part == Component::ParentDir)
    {
        return None;
    }
    let file = path.to_os()?;
    (!file.as_encoded_bytes().contains(&0)).then_some((name, file))
}

type NextBody = (Vec<u32>, BTreeSet<Text>);

fn actions(path: &Text, module: &str) -> Result<Option<NextBody>, End> {
    let parsed = definitions(module).map_err(|error| {
        End::Line(text!(
            path.repr(),
            ": the TLC runner refuses the model: ",
            error.to_string()
        ))
    })?;
    Ok(parsed.get("Next").map(|body| {
        let defined = parsed
            .ordered()
            .iter()
            .filter(|d| d.name != "Next")
            .map(|d| Text::from(d.name.as_str()))
            .collect();
        (
            next::unquoted(&next::points(&Text::from(body.body.as_str()))),
            defined,
        )
    }))
}

fn named(body: &[u32], defined: &BTreeSet<Text>) -> (BTreeSet<Text>, Vec<Text>) {
    let known = |name: &str| defined.contains(&Text::from(name));
    let unnamed = next::disjuncts(body)
        .into_iter()
        .filter(|piece| next::structured(piece))
        .filter(|piece| {
            next::steps(piece)
                || !identifiers(next::text_of(piece).to_str().expect("a Unicode model")).any(known)
        })
        .map(next::collapsed)
        .collect();
    let body = next::text_of(body);
    let named = identifiers(body.to_str().expect("a Unicode model"))
        .filter(|name| known(name))
        .map(Text::from)
        .collect();
    (named, unnamed)
}

fn coverage(path: &Text, name: &Text, cases: &[Case]) -> Result<BTreeSet<Text>, End> {
    let mut covered = BTreeSet::new();
    for case in cases.iter().filter(|case| *name == case.target.as_str()) {
        let completes = completes(case).map_err(|error| {
            End::Line(text!(
                path.repr(),
                ": TLC runner case ",
                Text::from(case.name.as_str()).repr(),
                ": ",
                error.to_string()
            ))
        })?;
        if completes && case.mutation.is_none() {
            covered.extend(
                case.coverage
                    .iter()
                    .map(|action| Text::from(action.as_str())),
            );
        }
    }
    Ok(covered)
}
