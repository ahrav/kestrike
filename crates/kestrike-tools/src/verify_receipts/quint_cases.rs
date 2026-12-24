//! [`Runner`] reads the Quint runner's cases for one command through starts of `quint-check
//! cases`, each one [`Starts::run`] under [`LISTING`] whose end [`printed`] reads. The first
//! judgment that reads a
//! case starts `quint-check cases --fields`, which lists the fields of every family's cases in
//! the runner's order from their declarations alone, and with them what the runner states of
//! the step it passes for a case; the runner keeps that list for the
//! judgments behind it, since the committed runner and models stay unchanged for one command. A
//! judgment that reads the texts of passing cases starts `quint-check cases` with one `--case`
//! pair for each of them, so the runner writes the input texts of those cases alone, and a
//! judgment that reads the names of the input files of the cases a record names does the same
//! for the cases it has not asked for yet.

use std::cell::{OnceCell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::num::NonZeroU32;

use super::fault::Fault;
use super::shared::{Crash, same_json};
use super::starts::{Ended, Limit, Starts};
use crate::json::{Integer, Object, Value};
use crate::text::text;

const TOOL: &str = "quint-check";
const COMMAND: &str = "cases";
const FIELDS: &str = "--fields";
const CASE: &str = "--case";

/// The bounds of one listing: 300 seconds and 512 MiB of cases, each with the texts it checks.
pub(super) const LISTING: Limit = Limit::new(NonZeroU32::new(300).unwrap(), 1 << 29);

/// A listed case's fields.
#[derive(Debug, PartialEq)]
pub(super) struct Listed {
    pub name: String,
    /// `ok` or `violation`.
    pub expected: String,
    pub family: String,
    /// The case's invariant where it names one, and its temporal property otherwise.
    pub property: Option<String>,
    /// Whether the case is a `tlc` or `simulate` case that expects `ok` and applies no mutation.
    pub passes: bool,
    /// Each replacement the case declares for its model's text, the old text with the new one,
    /// in the case's order: the listing's `mutations`.
    pub replacements: Vec<(String, String)>,
    /// The step the case names, and `None` for a case that names none or the empty text.
    pub step: Option<String>,
    /// Every member the case holds in both forms of the listing, as listed.
    pub declared: Declared,
    /// Whether the case counts as an exhaustive check: a `tlc` case among those that follows no
    /// recipe and that names no step, or names one of which the fields listing states what
    /// [`unscripted`] holds, a search of every state within the case's bounds. A case that
    /// names no step counts by its declaration alone: the reader reads nothing of what the
    /// listing states of the step the runner passes for it, which can be an action narrower
    /// than the model's `step`, as the `fixedStep` of the detect family's command is. A
    /// `simulate` case samples the states, a case with a recipe checks the one trace its
    /// recipe scripts, and any other case with a step searches what that step admits: the
    /// states behind a scripted prefix, the states of a narrower action, of a start of the
    /// case's own or of reduced inputs, a search whose depth nothing pins, or a step of which
    /// the listing states nothing.
    pub exhaustive: bool,
    /// The outcome that the lane's expected-outcome file pins for the case, as the Quint judge
    /// writes it: `ok` or `violation`, and for a `tlc` case that word, a space and its property.
    pub outcome: String,
    /// Whether that file pins a count of states for the case: a `tlc` case that expects `ok`.
    pub counted: bool,
}

/// The texts a passing case checks.
pub(super) struct Passing {
    /// The definitions the case adds to its instance module.
    pub extra: String,
    /// Each input file's name with the text the case checks under that name.
    pub inputs: Vec<(String, String)>,
    /// The projection module of `joins.qnt` that a case of the family `join` checks.
    pub module: Option<String>,
}

/// The members of a listed case that only one form of the listing states: the fields form
/// leaves `inputs` empty and `module` null, and it alone holds `stepped`.
const FORM: [&str; 3] = ["inputs", "module", "stepped"];

/// A listed case less its members of [`FORM`]: what the fields form and the named form both
/// state of the case's declaration, each member as the runner listed it. Two are equal by
/// [`same_json`], whatever the order of their members.
#[derive(Debug)]
pub(super) struct Declared(Value);

impl Declared {
    /// The members of `listed`, a case of either form, less those of [`FORM`].
    fn of(mut listed: Object) -> Self {
        for member in FORM {
            listed.remove(member);
        }
        Self(Value::Object(listed))
    }
}

impl PartialEq for Declared {
    fn eq(&self, other: &Self) -> bool {
        same_json(&self.0, &other.0)
    }
}

fn unlisted(reason: &str) -> Fault {
    let sentence = text!(TOOL, " ", COMMAND, " printed no list of cases: ", *reason);
    Fault::from(Crash::new(sentence))
}

fn held<'a>(case: &'a Object, name: &str) -> Result<&'a Value, Fault> {
    case.get(name)
        .ok_or_else(|| unlisted(&format!("a case holds no {name}")))
}

fn word(case: &Object, name: &str) -> Result<String, Fault> {
    match held(case, name)? {
        Value::String(text) => text.to_str().map(str::to_owned),
        _ => None,
    }
    .ok_or_else(|| unlisted(&format!("a case's {name} is no text")))
}

fn optional(case: &Object, name: &str) -> Result<Option<String>, Fault> {
    match held(case, name)? {
        Value::Null => Ok(None),
        _ => word(case, name).map(Some),
    }
}

fn passing(case: &Object) -> Result<Passing, Fault> {
    let Value::Object(texts) = held(case, "inputs")? else {
        return Err(unlisted("a case's inputs are no object"));
    };
    let inputs = texts
        .iter()
        .map(|(name, text)| match (name.to_str(), text) {
            (Some(name), Value::String(text)) => {
                text.to_str().map(|text| (name.into(), text.into()))
            }
            _ => None,
        })
        .collect::<Option<_>>()
        .ok_or_else(|| unlisted("a case's inputs hold a value that is no text"))?;
    Ok(Passing {
        extra: word(case, "extra")?,
        inputs,
        module: optional(case, "module")?,
    })
}

/// `replacement` reads one item of a case's `mutations`: the old text with the new one.
fn replacement(mutation: &Value) -> Option<(String, String)> {
    let Value::Array(pair) = mutation else {
        return None;
    };
    match pair.as_slice() {
        [Value::String(old), Value::String(new)] => {
            Some((old.to_str()?.to_owned(), new.to_str()?.to_owned()))
        }
        _ => None,
    }
}

/// `unscripted` is the member `stepped` that the fields listing holds for a case under `step`
/// whose search leaves no state of its bounds out: the runner passes the case's own step, the
/// step scripts no turn, the action behind it is the model family's whole `step`, the search
/// starts at the model's own `init`, the model's inputs are unreduced, and the case pins its
/// depth at its bound plus one. The runner states each value from its generators and its
/// commands; the verifier reads the statement and no name of a step.
fn unscripted(step: &str) -> Value {
    let mut stated = Object::new();
    stated.insert("step", Value::String(step.into()));
    stated.insert("turns", Value::Array(Vec::new()));
    stated.insert("count", Value::Integer(Integer::from(0u64)));
    stated.insert("action", Value::String("step".into()));
    stated.insert("model_init", Value::Bool(true));
    stated.insert("reduced", Value::Bool(false));
    stated.insert("pinned", Value::Bool(true));
    Value::Object(stated)
}

/// `case` reads a listed case's fields, and the texts of a case that passes, and keeps the
/// members of its declaration that both forms of the listing hold.
fn case(listed: Value) -> Result<(Listed, Option<Passing>), Fault> {
    let Value::Object(listed) = listed else {
        return Err(unlisted("a case is no object"));
    };
    let case = &listed;
    let Value::Array(mutations) = held(case, "mutations")? else {
        return Err(unlisted("a case's mutations are no array"));
    };
    let replacements: Option<Vec<_>> = mutations.iter().map(replacement).collect();
    let unpaired = || unlisted("a case's mutations hold a value that is no pair of texts");
    let replacements = replacements.ok_or_else(unpaired)?;
    let Value::Array(recipe) = held(case, "recipe")? else {
        return Err(unlisted("a case's recipe is no array"));
    };
    let (command, expected) = (word(case, "command")?, word(case, "expected")?);
    let checks = matches!(command.as_str(), "tlc" | "simulate") && expected == "ok";
    let invariant = optional(case, "invariant")?.filter(|name| !name.is_empty());
    let property = invariant.or(optional(case, "temporal")?);
    let tlc = command == "tlc";
    let step = optional(case, "step")?.filter(|step| !step.is_empty());
    let whole = step.as_deref().is_none_or(|step| {
        let stated = case.get("stepped");
        stated.is_some_and(|stated| same_json(stated, &unscripted(step)))
    });
    let outcome = match tlc {
        true => format!("{expected} {}", property.as_deref().unwrap_or_default()),
        false => expected.clone(),
    };
    let (name, family) = (word(case, "name")?, word(case, "family")?);
    let passes = checks && replacements.is_empty();
    let exhaustive = tlc && passes && recipe.is_empty() && whole;
    let texts = passes.then(|| passing(case)).transpose()?;
    let fields = Listed {
        name,
        family,
        property,
        passes,
        exhaustive,
        outcome,
        counted: tlc && expected == "ok",
        expected,
        replacements,
        step,
        declared: Declared::of(listed),
    };
    Ok((fields, texts))
}

/// `printed` reads what `ended`, the end of a start of `quint-check` with `words`, printed: as
/// UTF-8 and as strict JSON, one array, whose items are the cases.
///
/// # Errors
///
/// `printed` returns a `Crash` fault: the crash of [`Ended::json`], or `quint-check cases
/// printed no list of cases: <reason>` for any other output.
fn printed(ended: Ended, words: &[OsString]) -> Result<Vec<Value>, Fault> {
    let printed = ended.json(TOOL, words)?;
    match printed.map_err(|reason| unlisted(&reason))? {
        Value::Array(cases) => Ok(cases),
        _ => Err(unlisted("it holds no JSON array")),
    }
}

/// `listed` starts `quint-check` with `words` under [`LISTING`] and reads the cases that
/// [`printed`] gives for its end.
///
/// # Errors
///
/// `listed` returns the crash of [`Starts::run`] and the fault of [`printed`], and `quint-check
/// cases printed no list of cases: <reason>` for a case that lacks a member the verifier reads
/// or holds it as another kind.
/// The member `stepped` is none of those: a case that lacks it, or holds another value than
/// the one [`unscripted`] gives, reads as a case whose step does not leave its search whole.
fn listed(starts: &Starts, words: &[OsString]) -> Result<Vec<(Listed, Option<Passing>)>, Fault> {
    let ended = starts.run(TOOL, words, LISTING, &[])?;
    printed(ended, words)?.into_iter().map(case).collect()
}

/// The exit code with which `quint-check cases` refuses a listing of its own accord, by one
/// line on its standard error: the cases cannot load, or the inputs of a named case cannot be
/// read. A listing that the runner ends because its own read of a model's text found no room
/// has another status, the listing's `NO_ROOM`, and is no refusal: [`Ended::output`] makes
/// its crash of it.
const DECLINED: u8 = 2;

/// `refusal` returns the runner's own sentence where `ended` is the end of a start by which
/// the runner refuses a listing: it ended with [`DECLINED`], printed nothing and wrote one line
/// of UTF-8 to its standard error, not empty and closed by a line feed. Any other end is
/// `None`. The sentence is the runner's answer to the question it was asked, that it lists no
/// inputs for these cases, and it passes nothing: a caller refuses its entry for it, so a model
/// the runner cannot open is the entry's fault by name and ends no run as a crash.
fn refusal(ended: &Ended) -> Option<String> {
    let said = str::from_utf8(ended.stderr()).ok();
    let line = said.and_then(|said| said.strip_suffix('\n'));
    let line = line.filter(|line| !line.is_empty() && !line.contains('\n'));
    let refused = ended.code() == DECLINED && ended.stdout().is_empty();
    line.filter(|_| refused).map(str::to_owned)
}

/// The Quint runner's cases for one command: the fields of every case, listed once by the first
/// call of [`Runner::cases`] that succeeds, the texts of the cases [`Runner::passing`] names, and
/// the names of the input files of the cases [`Runner::inputs`] names, each answer kept.
pub(super) struct Runner {
    starts: Starts,
    cases: OnceCell<Vec<Listed>>,
    inputs: RefCell<HashMap<String, Vec<String>>>,
}

impl Runner {
    pub(super) fn new(starts: Starts) -> Self {
        Self {
            starts,
            cases: OnceCell::new(),
            inputs: RefCell::default(),
        }
    }

    /// `cases` returns the fields of every case the runner lists, in the runner's order.
    ///
    /// # Errors
    ///
    /// `cases` returns the fault of [`listed`].
    pub(super) fn cases(&self) -> Result<&[Listed], Fault> {
        if self.cases.get().is_none() {
            let listed = listed(&self.starts, &[COMMAND.into(), FIELDS.into()])?;
            let fields = listed.into_iter().map(|(fields, _)| fields).collect();
            let _ = self.cases.set(fields);
        }
        Ok(self.cases.get().map_or(&[], Vec::as_slice))
    }

    /// `passing` returns the texts of each case of `chosen`, in the order of `chosen`, from one
    /// start that names each of those cases once. `chosen` holds cases of [`Runner::cases`] that
    /// pass, in the runner's order, and the start happens where it holds at least one case.
    ///
    /// # Errors
    ///
    /// `passing` returns the fault of [`listed`], and `quint-check cases printed no list of
    /// cases: <reason>` for a listing that holds a case under a name `chosen` lacks and for one
    /// whose passing cases are other cases than `chosen`: by a member of the declaration that
    /// both forms hold, or by any field read from them but the exhaustive mark. The fields
    /// listing alone states what a step scripts, so a named case takes that mark from its
    /// entry of `chosen`.
    pub(super) fn passing(&self, chosen: &[&Listed]) -> Result<Vec<Passing>, Fault> {
        if chosen.is_empty() {
            return Ok(Vec::new());
        }
        let mut words = vec![OsString::from(COMMAND)];
        let mut named = HashSet::new();
        for case in chosen {
            if named.insert(case.name.as_str()) {
                words.extend([OsString::from(CASE), OsString::from(&case.name)]);
            }
        }
        let listed = listed(&self.starts, &words)?;
        if let Some((other, _)) = listed
            .iter()
            .find(|(case, _)| !named.contains(case.name.as_str()))
        {
            let reason = format!("it lists the case {}, which no --case names", other.name);
            return Err(unlisted(&reason));
        }
        let (mut cases, texts): (Vec<Listed>, Vec<Passing>) = listed
            .into_iter()
            .filter_map(|(case, texts)| Some((case, texts?)))
            .unzip();
        for (case, chosen) in cases.iter_mut().zip(chosen) {
            case.exhaustive = chosen.exhaustive;
        }
        if !cases.iter().eq(chosen.iter().copied()) {
            return Err(unlisted("its passing cases differ from the cases named"));
        }
        Ok(texts)
    }

    /// `inputs` returns, under the name of each case of `named` that the runner lists for it, the
    /// names of the files the runner writes as that case's inputs: the models the case reads and
    /// the instance the runner generates for it. One start names each case of `named` that no
    /// earlier answer gave, once, and the runner keeps each answer for the calls behind it,
    /// since the committed runner and models stay unchanged for one command; a selection that
    /// asks for no new case starts nothing. A case the answer lacks has no entry, and a later
    /// call asks for it again. The inner error is the runner's own sentence where that one
    /// start is the runner's refusal of the listing, by [`refusal`]: the start is judged by its
    /// own end, so no second start is asked which answer the first one gave. A case of the
    /// answer whose name [`Runner::cases`] lists is held to an entry of that name in every
    /// member both forms state ([`Declared`]); a case of a name the fields listing lacks is
    /// compared with nothing.
    ///
    /// # Errors
    ///
    /// `inputs` returns the fault of [`Runner::cases`], the crash of [`Starts::run`] and the
    /// fault of [`printed`], a read that found no room among them, and `quint-check cases
    /// printed no list of cases: <reason>` for a case with no text `name`, for one whose
    /// `inputs` are no object of names that are texts, and for one that differs from each
    /// entry of its name in the fields listing.
    pub(super) fn inputs(
        &self,
        named: &[&str],
    ) -> Result<Result<HashMap<String, Vec<String>>, String>, Fault> {
        let mut kept = self.inputs.borrow_mut();
        let mut words = vec![OsString::from(COMMAND)];
        let mut asked = HashSet::new();
        for name in named {
            if !kept.contains_key(*name) && asked.insert(*name) {
                words.extend([OsString::from(CASE), OsString::from(*name)]);
            }
        }
        let read = |listed: Value| {
            let Value::Object(case) = listed else {
                return Err(unlisted("a case is no object"));
            };
            let Value::Object(inputs) = held(&case, "inputs")? else {
                return Err(unlisted("a case's inputs are no object"));
            };
            let names = inputs
                .iter()
                .map(|(name, _)| name.to_str().map(str::to_owned));
            let names: Option<Vec<String>> = names.collect();
            let unnamed = || unlisted("a case's inputs hold a name that is no text");
            let (name, names) = (word(&case, "name")?, names.ok_or_else(unnamed)?);
            Ok((name, names, Declared::of(case)))
        };
        if !asked.is_empty() {
            let fields = self.cases()?;
            let ended = self.starts.run(TOOL, &words, LISTING, &[])?;
            if let Some(said) = refusal(&ended) {
                return Ok(Err(said));
            }
            for case in printed(ended, &words)? {
                let (name, names, declared) = read(case)?;
                let mut listed = fields.iter().filter(|entry| entry.name == name).peekable();
                if listed.peek().is_some() && listed.all(|entry| entry.declared != declared) {
                    return Err(unlisted("its cases differ from the cases named"));
                }
                kept.insert(name, names);
            }
        }
        let held = |name: &&str| Some(((*name).to_owned(), kept.get(*name)?.clone()));
        Ok(Ok(named.iter().filter_map(held).collect()))
    }

    /// `outcomes` maps each case's name to `<expected> <property>`, with `None` for a case that
    /// names no property. A name the runner lists more than once keeps its last case.
    ///
    /// # Errors
    ///
    /// `outcomes` returns the fault of [`Runner::cases`].
    pub(super) fn outcomes(&self) -> Result<HashMap<String, String>, Fault> {
        let outcome = |case: &Listed| {
            let property = case.property.as_deref().unwrap_or("None");
            (case.name.clone(), format!("{} {property}", case.expected))
        };
        Ok(self.cases()?.iter().map(outcome).collect())
    }
}
