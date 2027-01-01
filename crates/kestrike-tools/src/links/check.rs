use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::path::{Component, Path};

use super::anchor::{Across, anchor};

use super::next;
use super::registry::End;
use super::registry::lease::{live, settled};
use super::registry::{self, ACTION, Model, Registry};
use crate::json::{Object, UniqueError, Value, parse_unique};
use crate::quint_check::{Case as QuintCase, DISPATCH, Refusal, forms, model_actions};
use crate::text::{Text, text};
use crate::tla_check::digest::{self, Texts};
use crate::tla_check::reading::{self, Now};
use crate::tla_check::{Case, Definitions, completes, definitions, identifiers};

/// The digest of each action's definition, with the reading of it.
const DEFINITIONS: &str = "verification/models/definitions.json";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The refusals in order; an empty list is a pass.
    Refused(Vec<Text>),
    /// The one line that ends the check, in place of every refusal gathered before it. A refusal
    /// and this line hold a row's label, a cited path, a resolved path and the path of an unread
    /// model as written, a carriage return or a line feed included, so a caller that prints lines
    /// escapes them. The two lines on a model the runner refuses and on a case with an unknown
    /// outcome quote the model path, and the second the case name, as [`Text::repr`] writes them.
    Ended(Text),
    /// `stop` returned `true` after the registry's read, before a library step, before reading a
    /// cited Rust file, or during a write-lease wait on the registry, a model or a cited file.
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
    let root_valid = crate::paths::root(root.as_os_str().as_encoded_bytes()) == "/"
        && !root.components().any(|part| part == Component::ParentDir)
        && root.canonicalize().map_err(|error| {
            End::Line(text!("the root cannot be resolved: ", error.to_string()))
        })? == root;
    let mut refusals = Vec::new();
    let mut known: BTreeMap<Text, (BTreeSet<Text>, Texts)> = BTreeMap::new();
    for model in &registry.models {
        let path = &model.path;
        let Some((name, file)) = root_valid.then(|| inside(path)).flatten() else {
            refusals.push(outside(path));
            continue;
        };
        let Some(model_text) = model_text(root, &file, path, stop)? else {
            refusals.push(outside(path));
            continue;
        };
        live(stop)?;
        if let Some(family) = family(path) {
            let (picked, taken) = quint_actions(path, family, &model_text, stop)?;
            for action in picked.difference(&taken) {
                refusals.push(text!(
                    path,
                    ": action ",
                    action,
                    " of step is in no reached recipe of the Quint runner"
                ));
            }
            for action in taken.difference(&picked) {
                refusals.push(text!(
                    path,
                    ": recipe name ",
                    action,
                    " in the Quint runner is no action of step"
                ));
            }
            let texts = Texts::quint(&model_text).map_err(|name| {
                End::Line(text!(path, ": the model names two items ", name.as_str()))
            })?;
            known.insert(path.clone(), (picked, texts));
            continue;
        }
        let parsed = definitions(&model_text).map_err(|error| {
            End::Line(text!(
                path.repr(),
                ": the TLC runner refuses the model: ",
                error.to_string()
            ))
        })?;
        let Some((body, defined)) = actions(&parsed) else {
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
        known.insert(path.clone(), (defined, Texts::tla(&model_text, &parsed)));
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
        if known
            .get(&row.model)
            .is_some_and(|(actions, _)| !actions.contains(&row.name))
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
    for (model, (actions, _)) in &known {
        for action in actions {
            let key = (model.clone(), Text::from(ACTION), action.clone());
            if !seen.contains_key(&key) {
                refusals.push(text!(model, " action ", action, ": the action has no row"));
            }
        }
    }
    if !known.is_empty() {
        let (recorded, citing, none) = (recorded(root, stop)?, citing(root)?, Object::new());
        for (model, _) in recorded
            .iter()
            .filter(|(model, _)| !enrolled.contains_key(model))
        {
            refusals.push(text!(
                DEFINITIONS,
                ": ",
                model,
                ": the model is not enrolled"
            ));
        }
        for (model, (actions, texts)) in &known {
            let entries = match recorded.get_text(model) {
                None => &none,
                Some(Value::Object(entries)) => entries,
                Some(_) => {
                    return Err(unread_model(&DEFINITIONS.into(), "a model holds no object"));
                }
            };
            // A name that the rows and the actions do not share is refused above, and its entry is no second fault.
            let row =
                |name: &Text| seen.contains_key(&(model.clone(), Text::from(ACTION), name.clone()));
            let mut shared = Object::new();
            for (name, entry) in entries.iter() {
                if row(name) == actions.contains(name) {
                    shared.insert(name.clone(), entry.clone());
                }
            }
            let cited = actions.iter().filter(|name| row(name));
            let now = |name: &Text| {
                let words = citing.get(&(model.clone(), name.clone()))?;
                Some(Now {
                    digest: texts.digest(name.to_str()?)?,
                    words: words.clone(),
                })
            };
            for gap in reading::gaps(&shared, cited, now) {
                refusals.push(text!(DEFINITIONS, ": ", model, " ", gap.as_str()));
            }
        }
    }
    Ok(refusals)
}

/// The entries of [`DEFINITIONS`], by model and then by action.
fn recorded(root: &Path, stop: &mut dyn FnMut() -> bool) -> Result<Object, End> {
    let path = Text::from(DEFINITIONS);
    let unread = |reason: &str| unread_model(&path, reason);
    let text = model_text(root, DEFINITIONS.as_ref(), &path, stop)?;
    let text = text.ok_or_else(|| unread("it lies outside the tree"))?;
    match parse_unique(&text) {
        Ok(Value::Object(recorded)) => Ok(recorded),
        Ok(_) => Err(unread("it is no object")),
        Err(UniqueError::Syntax(error)) => Err(unread(&error.to_string())),
        Err(UniqueError::Repeated(..)) => Err(unread("an object repeats a name")),
    }
}

/// The digest of the words of each row, by model and name. The digests of the cited items are no words of it: they
/// move with the code, and the check holds each to its item.
fn citing(root: &Path) -> Result<BTreeMap<(Text, Text), String>, End> {
    let unread = |reason: String| unread_model(&registry::REGISTRY.into(), &reason);
    let file = std::fs::File::open(root.join(registry::REGISTRY));
    let bytes = file.and_then(registry::model_bytes);
    let bytes = bytes.map_err(|error| unread(error.to_string()))?;
    let text = registry::decoded(bytes).map_err(unread)?;
    let rows = match parse_unique(&text) {
        Ok(Value::Object(mut registry)) => registry.remove("rows"),
        _ => None,
    };
    let Some(Value::Array(rows)) = rows else {
        return Err(unread("it changed under the check".to_owned()));
    };
    let mut found = BTreeMap::new();
    for row in rows {
        let Value::Object(mut row) = row else {
            continue;
        };
        if let Some(Value::Array(anchors)) = row.get_mut("anchors") {
            for anchor in anchors {
                if let Value::Object(anchor) = anchor {
                    anchor.remove("digest");
                }
            }
        }
        if let (Some(Value::String(model)), Some(Value::String(name))) =
            (row.get("model"), row.get("name"))
        {
            let key = (model.clone(), name.clone());
            found.insert(key, reading::words(&Value::Object(row)));
        }
    }
    Ok(found)
}

impl Outcome {
    /// One line for each enrolled model that names what stands outside the digests of its actions, as
    /// [`digest::outside`] reads it. `root` passes [`check`].
    ///
    /// # Errors
    ///
    /// `outside_digests` returns the line that ends the check where the registry or a model is not read again.
    pub fn outside_digests(root: &Path) -> Result<Vec<Text>, Text> {
        let read = || -> Result<Vec<Text>, End> {
            let stop = &mut || false;
            let registry = registry::read(root, stop)?;
            let mut lines = Vec::new();
            for Model { path, .. } in &registry.models {
                let model = match inside(path) {
                    Some((_, file)) => model_text(root, &file, path, stop)?,
                    None => None,
                };
                let model = model.ok_or_else(|| End::Line(outside(path)))?;
                let names = digest::outside(&model, family(path).is_some());
                if !names.is_empty() {
                    let names = names.join(", and ");
                    lines.push(text!(path, ": no digest covers ", names.as_str()));
                }
            }
            Ok(lines)
        };
        read().map_err(|end| match end {
            End::Line(line) => line,
            End::Stopped => unreachable!("the probe never asks for a stop"),
        })
    }
}

fn outside(path: &Text) -> Text {
    text!(
        path,
        ": an enrolled model must be named tla/<file> or quint/<family>.qnt and lie in that directory of \
         the tree, where its runner reads its models"
    )
}

fn unread_model(path: &Text, reason: &str) -> End {
    End::Line(text!(path, " cannot be read: ", reason))
}

fn model_text(
    root: &Path,
    file: &std::ffi::OsStr,
    cited: &Text,
    stop: &mut dyn FnMut() -> bool,
) -> Result<Option<String>, End> {
    let file = match settled(stop, crate::process::POLL, || {
        registry::open_model(root, Path::new(file))
    })? {
        Ok(Some(file)) => file,
        Ok(None) => return Ok(None),
        Err(error) => return Err(unread_model(cited, &error.to_string())),
    };
    let bytes =
        registry::model_bytes(file).map_err(|error| unread_model(cited, &error.to_string()))?;
    registry::decoded(bytes)
        .map(Some)
        .map_err(|error| unread_model(cited, &error))
}

fn inside(path: &Text) -> Option<(Text, OsString)> {
    let (head, name) = path.rpartition(b'/');
    if (head != "tla" && family(path).is_none()) || name.is_empty() || name == "." {
        return None;
    }
    let file = path.to_os()?;
    (!file.as_encoded_bytes().contains(&0)).then_some((name, file))
}

fn family(path: &Text) -> Option<&str> {
    let family = (path.to_str()?.strip_prefix("quint/")?).strip_suffix(".qnt")?;
    (!family.is_empty() && !family.contains(['/', '\0'])).then_some(family)
}

fn quint_actions(
    path: &Text,
    family: &str,
    model: &str,
    stop: &mut dyn FnMut() -> bool,
) -> Result<(BTreeSet<Text>, BTreeSet<Text>), End> {
    let refused = |refusal: Refusal| {
        End::Line(text!(
            path.repr(),
            ": the Quint runner refuses the model: ",
            refusal.to_string()
        ))
    };
    let picked = model_actions(model, Path::new(family)).map_err(refused)?;
    let picked = picked.iter().filter(|action| *action != "init");
    live(stop)?;
    let own = forms::typecheck(family).map_err(refused)?;
    let cases = DISPATCH.family_cases(&own, Some(model)).map_err(refused)?;
    let reached = cases.iter().map(QuintCase::fields).filter(|case| {
        case.mutations.is_empty() && case.trace.is_some() && !case.recipe.is_empty()
    });
    let taken = reached.flat_map(|case| &case.recipe).map(|entry| {
        let action = entry.split('(').next().unwrap_or(entry);
        Text::from(action)
    });
    Ok((
        picked.map(|action| Text::from(action.as_str())).collect(),
        taken.collect(),
    ))
}

type NextBody = (Vec<u32>, BTreeSet<Text>);

fn actions(parsed: &Definitions) -> Option<NextBody> {
    parsed.get("Next").map(|body| {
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
    })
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
