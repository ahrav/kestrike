//! The transcription check holds each binding of the GenMC declaration to its production and kernel
//! sources: each side's callee stands in its scope as often as the site's `among` says, as many of
//! those calls as its `matching` says carry the bound operands, each count 1 where the site names none,
//! and the first such call has the bound orderings and stands on the declared side of its anchors;
//! each constant of a declared strength is bound. The sources are
//! read as text with comments removed and literals emptied; a call is found by its callee's spelling.
//! After reading a source, the transcription check rejects a lone `\r` and treats `\r\n` as `\n`.
//!
//! Each source stands under the checkout root: a declared path that is absolute, holds a `..` component
//! or leaves the root through a link is refused before the file is read, as
//! [`confined`](crate::paths::confined) decides it.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

use super::refusal::{
    Error, Refusal, listed, lookup, member, openable, read_error, string, strings, text, texts,
    tool_failure,
};
use crate::classes::compiled;
use crate::genmc::{bodies, normalized, read_decoded};
use crate::json::{Integer, Text, Value};
use crate::orderings::check::{STAND_IN_PLANES, normal_forms};
use crate::orderings::sites::SourceRefusal;
use crate::paths::{confined, joined};
use crate::python::{self, WORD, equal, repr, same, str_of, truthy};

static ORDERING: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"^(?:{w}+::)*Ordering::({w}+)$", w = *WORD)));

static STRENGTH: LazyLock<Regex> = LazyLock::new(|| compiled(&format!(r"^S::({w}+)$", w = *WORD)));

static CONSTANT: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"const ({w}+):Ordering=Ordering::({w}+);",
        w = *WORD
    ))
});

/// The method rule of each binding kind: whether the last segment of a site's callee is an operation of
/// that kind. A kind outside this table is unknown.
fn kind_rule(kind: &str) -> Option<fn(&str) -> bool> {
    Some(match kind {
        "load" => |method| method == "load",
        "store" => |method| method == "store",
        "rmw" => |method| method == "swap" || method.starts_with("fetch_"),
        "cas" => |method| {
            matches!(
                method,
                "compare_exchange" | "compare_exchange_weak" | "fetch_update" | "try_update"
            )
        },
        "fence" => |method| matches!(method, "fence" | "$fence" | "fence_release"),
        "call" => |_| true,
        _ => return None,
    })
}

fn present<'v>(value: &'v Value, key: &str) -> Result<Option<&'v Value>, Error> {
    Ok(lookup(value, key)?.filter(|found| !matches!(found, Value::Null)))
}

fn count_is(count: usize, wanted: Option<&Value>) -> bool {
    let count = Value::Integer(Integer::from(count));
    match wanted {
        Some(wanted) => equal(&count, wanted),
        None => equal(&count, &Value::Integer(Integer::from(1_u64))),
    }
}

/// `contains` is Python's `needle in container` for JSON values: an array's member by [`same`], an
/// object's key, or a substring of a text.
///
/// # Errors
///
/// [`Error::Type`] for a number, a boolean or null as the container, an array or an object as the needle
/// of an object, and a needle other than a text in a text.
fn contains(container: &Value, needle: &Value) -> Result<bool, Error> {
    match (container, needle) {
        (Value::Array(items), _) => Ok(items.iter().any(|item| same(item, needle))),
        (Value::Object(_), Value::Array(_) | Value::Object(_)) => {
            Err(Error::Type("a transcribed file is unhashable".into()))
        }
        (Value::Object(object), Value::String(key)) => Ok(object.get_text(key).is_some()),
        (Value::Object(_), _) => Ok(false),
        (Value::String(text), Value::String(part)) => {
            let (text, part): (Vec<u32>, Vec<u32>) =
                (text.code_points().collect(), part.code_points().collect());
            Ok(part.is_empty() || text.windows(part.len()).any(|window| window == part))
        }
        (Value::String(_), _) => Err(Error::Type(
            "'in <string>' requires string as left operand".into(),
        )),
        _ => Err(Error::Type("the transcribed files are not iterable".into())),
    }
}

/// The [`normalized`] form of a declared text, whose code points may include lone surrogates. A
/// surrogate is neither white space nor a word character and opens no comment or literal, and a comment
/// or a literal that holds one is replaced whole; a surrogate outside them stays in the result, which
/// then equals no text of a source file.
///
/// The two forms [`normal_forms`] gives, with each surrogate read as a private-use code point of one
/// plane and then of another, differ exactly where a surrogate stays, and there the result takes the
/// surrogate. A private-use code point of the text itself is the same in both forms and stays.
pub(crate) fn normalized_text(text: &Text) -> Text {
    if let Some(plain) = text.to_str() {
        return Text::from(normalized(plain));
    }
    let [one, other] = normal_forms(text);
    assert_eq!(
        one.chars().count(),
        other.chars().count(),
        "the two stand-ins of a surrogate are read alike, so the forms have one length"
    );
    let restored = one.chars().zip(other.chars()).map(|(one, other)| {
        if one == other {
            u32::from(one)
        } else {
            u32::from(one) - (STAND_IN_PLANES[0] << 16) + 0xd800
        }
    });
    Text::from_code_points(restored).expect("scalar values and surrogates are code points")
}

/// The bodies [`bodies`] finds in `text` for the normalized `header`; a header that holds a lone
/// surrogate stands in no source text and has none.
fn bodies_of(text: &str, header: &Text) -> Vec<String> {
    header
        .to_str()
        .map_or_else(Vec::new, |header| bodies(text, header))
}

fn arguments(text: &str, start: usize) -> Option<Vec<String>> {
    let bytes = text.as_bytes();
    let mut depth = 0_usize;
    let mut args = Vec::new();
    let mut begun = start + 1;
    for index in start..bytes.len() {
        match bytes[index] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth -= 1;
                if depth == 0 {
                    args.push(text[begun..index].to_owned());
                    return Some(args.into_iter().filter(|arg| !arg.is_empty()).collect());
                }
            }
            b',' if depth == 1 => {
                args.push(text[begun..index].to_owned());
                begun = index + 1;
            }
            _ => {}
        }
    }
    None
}

struct Sources<'r> {
    root: &'r Path,
    read: HashMap<String, String>,
}

impl Sources<'_> {
    /// The [`normalized`] text of the declared file `path`, read once.
    ///
    /// # Errors
    ///
    /// The method returns a tool failure before reading an absolute path, a path containing a `..`
    /// component, or a path that escapes the root through a link. It also returns a tool failure for a
    /// file that holds a lone `\r`, with its line;
    /// [`Error::Value`] for a path that holds a NUL byte or bytes that are no UTF-8; [`Error::Os`] for a
    /// failed read.
    fn normalized(&mut self, path: &str) -> Result<String, Error> {
        if let Some(text) = self.read.get(path) {
            return Ok(text.clone());
        }
        openable(Path::new(path))?;
        confined(self.root, Path::new(path)).map_err(|outside| {
            let named = format!("the declared file {}", Text::from(path).repr());
            tool_failure(outside.named(named).to_string())
        })?;
        let text = read_decoded(self.root, path).map_err(read_error)?;
        let text = SourceRefusal::lines(text)
            .map_err(|refusal| tool_failure(format!("{path}:{}: {refusal}", refusal.line())))?;
        let text = normalized(&text);
        self.read.insert(path.to_owned(), text.clone());
        Ok(text)
    }
}

type Strengths = BTreeMap<String, BTreeMap<String, String>>;

fn strengths(
    declared: &Value,
    package: &str,
    sources: &mut Sources<'_>,
) -> Result<(Strengths, Vec<String>), Error> {
    let mut found = BTreeMap::new();
    let mut drift = Vec::new();
    let Some(listed_strengths) = lookup(declared, "strengths")? else {
        return Ok((found, drift));
    };
    for strength in listed(listed_strengths, "the declared strengths")?.iter() {
        let file = member(strength, "file")?;
        let path = package_path(package, string(file, "a strength's file")?);
        let source = sources.normalized(&path)?;
        let implementation = member(strength, "impl")?;
        let header = normalized_text(text(implementation, "a strength's impl")?);
        let blocks = bodies_of(&source, &header);
        if blocks.len() != 1 {
            drift.push(format!(
                "{} declares {} {} times",
                str_of(file),
                str_of(implementation),
                blocks.len()
            ));
            continue;
        }
        let constants = CONSTANT
            .captures_iter(&blocks[0])
            .map(|found| (found[1].to_owned(), found[2].to_owned()))
            .collect();
        found.insert(path, constants);
    }
    Ok((found, drift))
}

struct Located {
    scope: String,
    offset: usize,
    orderings: Vec<String>,
    constants: BTreeSet<String>,
}

/// The byte offset of the `(` after each occurrence of `call` in `scope` that no word character, `.` or
/// `$` precedes, with an optional `::<...>` holding no `>` between the callee and the `(`. A word
/// character is a member of [`WORD`]. A rejected occurrence moves the search one code point on, and an
/// accepted one past its `(`.
fn calls(scope: &str, call: &str) -> Vec<usize> {
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(start) = scope
        .get(at..)
        .and_then(|rest| rest.find(call))
        .map(|offset| at + offset)
    {
        let before = scope[..start].chars().next_back();
        let next = start + scope[start..].chars().next().map_or(1, char::len_utf8);
        if before.is_some_and(|c| python::is_word(c) || c == '.' || c == '$') {
            at = next;
            continue;
        }
        let rest = &scope[start + call.len()..];
        let open = if rest.starts_with('(') {
            Some(0)
        } else {
            rest.strip_prefix("::<")
                .and_then(|generic| generic.find('>'))
                .map(|close| close + 4)
                .filter(|&open| rest[open..].starts_with('('))
        };
        match open {
            Some(open) => {
                let open = start + call.len() + open;
                found.push(open);
                at = open + 1;
            }
            None => at = next,
        }
    }
    found
}

fn locate(
    entry: &Value,
    side: &str,
    site: &Value,
    file: &Value,
    sources: &mut Sources<'_>,
    strength: Option<&BTreeMap<String, String>>,
) -> Result<Result<Located, String>, Error> {
    let id = str_of(member(entry, "id")?);
    let scope_value = member(site, "scope")?;
    let headers = texts(scope_value, "a site's scope")?;
    let joined_headers = Text::join(" > ", &headers);
    let where_ = if joined_headers.is_empty() {
        Text::from("the file")
    } else {
        joined_headers
    };
    let mut scopes = vec![sources.normalized(string(file, "a site's file")?)?];
    for header in &headers {
        let header = normalized_text(header);
        scopes = scopes
            .iter()
            .flat_map(|scope| bodies_of(scope, &header))
            .collect();
    }
    if scopes.len() != 1 {
        return Ok(Err(format!(
            "{id}: the {side} scope {where_} in {} appears {} times",
            str_of(file),
            scopes.len()
        )));
    }
    let scope = scopes.remove(0);
    let call_value = member(site, "call")?;
    let call_text = text(call_value, "a site's call")?;
    let call = normalized_text(call_text);
    let operands = match lookup(site, "operands")? {
        Some(operands) if truthy(operands) => operands,
        _ => member(entry, "operands")?,
    };
    let bound: Vec<Text> = texts(operands, "a binding's operands")?
        .iter()
        .map(normalized_text)
        .collect();
    let found = call
        .to_str()
        .map_or_else(Vec::new, |call| calls(&scope, call));
    if !count_is(found.len(), lookup(site, "among")?) {
        return Ok(Err(format!(
            "{id}: the {side} {call_text} appears {} times in {where_}",
            found.len()
        )));
    }
    let mut candidates = Vec::new();
    for offset in found {
        let (mut operands, mut orderings, mut constants) =
            (Vec::new(), Vec::new(), BTreeSet::new());
        for arg in arguments(&scope, offset).unwrap_or_default() {
            if let Some(ordering) = ORDERING.captures(&arg) {
                orderings.push(ordering[1].to_owned());
            } else if let Some(constant) = STRENGTH.captures(&arg).filter(|_| side == "kernel") {
                let name = &constant[1];
                let Some(ordering) = strength.and_then(|strength| strength.get(name)) else {
                    return Ok(Err(format!(
                        "{id}: the kernel names {arg}, which no declared strength of {} defines",
                        str_of(file)
                    )));
                };
                orderings.push(ordering.clone());
                constants.insert(name.to_owned());
            } else {
                operands.push(Text::from(arg));
            }
        }
        candidates.push((operands, orderings, constants, offset));
    }
    let matching: Vec<usize> = (0..candidates.len())
        .filter(|&index| candidates[index].0 == bound)
        .collect();
    if !count_is(matching.len(), lookup(site, "matching")?) {
        let listed =
            |texts: &[Text]| Value::Array(texts.iter().cloned().map(Value::String).collect());
        let found_operands = Value::Array(
            candidates
                .iter()
                .map(|candidate| listed(&candidate.0))
                .collect(),
        );
        return Ok(Err(format!(
            "{id}: the {side} {call_text} operands are {}, bound {}",
            repr(&found_operands),
            repr(&listed(&bound))
        )));
    }
    let Some(&first) = matching.first() else {
        return Err(Error::Index(format!(
            "{id}: the {side} {call_text} has no matching occurrence"
        )));
    };
    let (_, orderings, constants, offset) = candidates.swap_remove(first);
    Ok(Ok(Located {
        scope,
        offset,
        orderings,
        constants,
    }))
}

fn package_path(package: &str, file: &str) -> String {
    joined(if package.is_empty() { "." } else { package }, file)
}

/// Each located site by its binding's id and side: the site, the file its operation stands in (a kernel
/// file joined to the package) and where it was found.
type Sites<'d> = BTreeMap<(Text, &'static str), (&'d Value, Value, Located)>;

fn anchor_drift(
    name: &Text,
    side: &str,
    (site, file, found): (&Value, &Value, &Located),
    sites: &Sites,
    ids: &[Value],
    drift: &mut Vec<String>,
) -> Result<(), Error> {
    for relation in ["before", "after"] {
        let anchors = match lookup(site, relation)? {
            Some(anchors) => listed(anchors, "a site's anchors")?,
            None => Cow::Borrowed(&[][..]),
        };
        for anchor in anchors.iter() {
            if matches!(anchor, Value::Array(_) | Value::Object(_)) {
                return Err(Error::Type("an anchor is unhashable".into()));
            }
            let places = if ids.iter().any(|id| same(id, anchor)) {
                let other = match anchor {
                    Value::String(anchor) => sites.get(&(anchor.clone(), side)),
                    _ => None,
                };
                let Some((other_site, other_file, other)) = other else {
                    drift.push(format!(
                        "{name}: the {side} anchor entry {} was not located",
                        str_of(anchor)
                    ));
                    continue;
                };
                let together = equal(other_file, file)
                    && equal(member(other_site, "scope")?, member(site, "scope")?);
                if !together {
                    drift.push(format!(
                        "{name}: the {side} anchor entry {} sits in another scope",
                        str_of(anchor)
                    ));
                    continue;
                }
                vec![other.offset]
            } else {
                let text = normalized_text(text(anchor, "an anchor")?);
                text.to_str().map_or_else(Vec::new, |text| {
                    found
                        .scope
                        .match_indices(text)
                        .map(|(start, _)| start)
                        .collect()
                })
            };
            if places.len() != 1 {
                drift.push(format!(
                    "{name}: the {side} anchor {} appears {} times in its scope",
                    repr(anchor),
                    places.len()
                ));
            } else if (found.offset < places[0]) != (relation == "before") {
                drift.push(format!(
                    "{name}: the {side} operation no longer comes {relation} {}",
                    repr(anchor)
                ));
            }
        }
    }
    Ok(())
}

/// The drift lines of `declared`'s bindings against the sources under `root`, in the order they are
/// found. An empty list means every binding resolves.
///
/// # Errors
///
/// `transcription_drift` returns [`Error::Os`] or [`Error::Value`] for a source that does not read,
/// [`Error::Key`] or [`Error::Type`] for a declaration without a member it reads, and [`Error::Index`]
/// for a `matching` count that leaves no occurrence. Where it comes to read the file of a strength or of
/// a binding's side, a path that is absolute, holds a `..` component or leaves `root` through a link is
/// a tool failure whose completion is `tool failure`, which [`Refusal::is_drift`] tells from a drift;
/// path validation fails before the read. A lone `\r` in a source triggers a tool failure of the same
/// completion, with the path given to `Sources::normalized`, which for a strength's file and for a
/// kernel side is `package_path(package, file)` and for a production side the declared file, and
/// the line of that `\r` counted by line feeds.
pub fn transcription_drift(declared: &Value, root: &Path) -> Result<Vec<String>, Error> {
    let package = string(member(declared, "package")?, "the declared package")?;
    let bindings = match lookup(declared, "bindings")? {
        Some(bindings) => listed(bindings, "the declared bindings")?,
        None => Cow::Borrowed(&[][..]),
    };
    let mut ids = Vec::new();
    for entry in bindings.iter() {
        let id = member(entry, "id")?;
        if matches!(id, Value::Array(_) | Value::Object(_)) {
            return Err(Error::Type("a binding's id is unhashable".into()));
        }
        ids.push(id.clone());
    }
    let mut sources = Sources {
        root,
        read: HashMap::new(),
    };
    let (declared_strengths, mut drift) = strengths(declared, package, &mut sources)?;
    let mut sites: Sites = BTreeMap::new();
    let mut bound: BTreeMap<String, BTreeSet<String>> = declared_strengths
        .keys()
        .map(|path| (path.clone(), BTreeSet::new()))
        .collect();
    for entry in bindings.iter() {
        let id = member(entry, "id")?;
        let kind_value = member(entry, "kind")?;
        let known = match kind_value {
            Value::String(kind) => kind.to_str().and_then(kind_rule),
            _ => None,
        };
        let (kind, holds) = match (kind_value, known) {
            (Value::String(kind), Some(holds)) => (kind.to_string(), holds),
            (Value::Array(_) | Value::Object(_), _) => {
                return Err(Error::Type("a binding's kind is unhashable".into()));
            }
            _ => {
                drift.push(format!("{}: unknown kind {}", str_of(id), repr(kind_value)));
                continue;
            }
        };
        for side in ["production", "kernel"] {
            let Some(site) = present(entry, side)? else {
                continue;
            };
            let file = member(site, "file")?;
            if side == "production" && !contains(member(declared, "transcribed")?, file)? {
                drift.push(format!(
                    "{}: {} is not among the transcribed files",
                    str_of(id),
                    str_of(file)
                ));
                continue;
            }
            let file = if side == "kernel" {
                Value::String(package_path(package, string(file, "a site's file")?).into())
            } else {
                file.clone()
            };
            let call_value = member(site, "call")?;
            // `Display` writes a surrogate as an escape, which no method name or prefix of a kind's
            // rule holds, so the rule reads the written segment as it reads the declared one.
            let call = text(call_value, "a site's call")?.to_string();
            let method = call.rsplit('.').next().unwrap_or(&call);
            let method = method.rsplit("::").next().unwrap_or(method);
            if !holds(method) {
                drift.push(format!("{}: the {side} {call} is no {kind}", str_of(id)));
                continue;
            }
            if matches!(file, Value::Array(_) | Value::Object(_)) {
                return Err(Error::Type("a site's file is unhashable".into()));
            }
            let path = str_of(&file).to_string();
            let located = match locate(
                entry,
                side,
                site,
                &file,
                &mut sources,
                declared_strengths.get(&path),
            )? {
                Ok(located) => located,
                Err(problem) => {
                    drift.push(problem);
                    continue;
                }
            };
            if let Some(names) = bound.get_mut(&path) {
                names.extend(located.constants.iter().cloned());
            }
            let orderings = member(entry, "orderings")?;
            if !equal(&strings(&located.orderings), orderings) {
                drift.push(format!(
                    "{}: the {side} orderings are {}, bound {}",
                    str_of(id),
                    repr(&strings(&located.orderings)),
                    str_of(orderings)
                ));
            }
            let Value::String(key) = id else {
                return Err(Error::Type("a located binding's id is no string".into()));
            };
            sites.insert((key.clone(), side), (site, file, located));
        }
    }
    for ((name, side), (site, file, found)) in &sites {
        anchor_drift(name, side, (site, file, found), &sites, &ids, &mut drift)?;
    }
    for (path, names) in &bound {
        for constant in declared_strengths[path].keys() {
            if !names.contains(constant) {
                drift.push(format!(
                    "{path} transcribes {constant} in its strength and no binding entry binds it"
                ));
            }
        }
    }
    Ok(drift)
}

/// Refuses a declaration with any drift, as [`Refusal::drift`] of its lines.
///
/// # Errors
///
/// `check_transcription` returns that refusal and the errors of [`transcription_drift`].
pub fn check_transcription(root: &Path, expected: &Value) -> Result<(), Error> {
    let drift = transcription_drift(expected, root)?;
    if drift.is_empty() {
        Ok(())
    } else {
        Err(Error::Refusal(Refusal::drift(&drift)))
    }
}

#[cfg(test)]
#[path = "transcription_tests.rs"]
mod tests;
