//! Family lookup follows name order. Case generation follows module order and trusts the caller's source directory.
//! A reservation that is refused leaves a note on its thread through [`no_room`]: the buffer of a
//! read of a model's text through [`read_opened`] or [`read_sized`], the buffer of a read of a
//! replay's model or trace through the trace binder's reader, the JSON parse of a replay's trace
//! (`check` of `traces.rs`), and the standbys reducer's line table and blanked copy of a model's
//! text. The listing takes the note through [`unreserved`].

use std::cell::Cell;
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Read};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::Path;

use super::case::property_repr;
use super::traces::{LIMIT, Traces, unaltered, verify_fixtures};
use super::{Case, Command, Refusal, Settings, forms, join, suffix};
use crate::json::{Object, Value};
use crate::text::newlines;

#[cfg(test)]
#[path = "dispatch_tests.rs"]
mod tests;

pub(super) const ORDER: &[&[&str]] = &[
    &["session"],
    &["detect", "route"],
    &["tenure"],
    &["prefix"],
    &["coverage"],
    &["capture"],
    &["preserve"],
    &["suffix"],
    &["fill"],
    &["watchdog"],
    &["put"],
    &["identity"],
    &["board"],
    &["read"],
    &["burst"],
    &["escrow"],
    &["mempool"],
    &["custody"],
    &["settle"],
    &["episode"],
    &["claims"],
    &["pool"],
    &["gate"],
    &["grace"],
    &["window"],
    &["visit"],
    &["reclaim"],
    &["extent"],
    &["watermark"],
    &["loss"],
    &["lookup"],
    &["allowance"],
    &["report"],
    &["creation"],
    &["endbind"],
    &["standbys"],
    &["parked"],
    &["register"],
    &["marklog"],
    &["mint"],
    &["saturation"],
    &["keyops"],
    &["join"],
    &["binder"],
    &["overlap"],
    &["starting"],
    &["siblings"],
    &["reopen"],
    &["payload"],
    &["rewrite"],
    &["tail"],
    &["displaced"],
    &["shell"],
    &["following"],
    &["tails"],
];

pub(super) fn family_names() -> impl Iterator<Item = &'static str> {
    ORDER.iter().flat_map(|group| group.iter().copied())
}

/// Input filenames and contents in write order.
pub type InputTexts = Vec<(String, String)>;
type Argv = fn(&Case, &OsStr, &Path, Option<u16>, Option<&str>) -> Result<Vec<OsString>, Refusal>;

pub(super) const DETECT_WITNESS_REPLAY: &str = "detect-witness-replay";

/// Co-registered members of a group share one static module and its interleaved generator.
pub(super) struct Module {
    /// With `Some(model)` the generator receives that model's text, and with `None` it receives `None`.
    pub(super) witness_model: Option<WitnessModel>,
    /// The join generator supplies projections; dispatch prepends the join typecheck.
    pub(super) cases: fn(Option<&str>) -> Result<Vec<Case>, Refusal>,
}

/// A named load uses `bare_names` to select candidate files for unresolved bare names.
#[derive(Clone, Copy)]
pub(super) struct WitnessModel {
    /// The loader resolves `file` relative to `source` and passes its text to the generator.
    pub(super) file: &'static str,
    /// A case name is prefixed when it starts with a registered family name followed by `-`.
    /// Every other case name is bare.
    /// `bare_names` is `true` when the generator lists a bare name.
    /// A named load reads a model whose `bare_names` is `true` when a chosen bare name remains unresolved.
    pub(super) bare_names: bool,
}

/// A case's owner supplies its input texts and argv, even when another module generated the case.
pub struct Family {
    pub(super) constants: &'static [(&'static str, &'static str)],
    pub(super) module: &'static Module,
    pub(super) inputs: fn(&Case, &Path) -> Result<InputTexts, Refusal>,
    pub(super) argv: Argv,
    pub(super) binds_traces: Traces,
}

/// Registration names must be unique and strictly ascending for binary lookup.
pub struct Dispatch(pub(super) &'static [(&'static str, &'static Family)]);

pub const DISPATCH: Dispatch = Dispatch(&[
    ("allowance", &super::allowance::FAMILY),
    ("binder", &super::binder::FAMILY),
    ("board", &super::board::FAMILY),
    ("burst", &super::burst::FAMILY),
    ("capture", &super::capture::FAMILY),
    ("claims", &super::claims::FAMILY),
    ("coverage", &super::coverage::FAMILY),
    ("creation", &super::creation::FAMILY),
    ("custody", &super::custody::FAMILY),
    ("detect", &super::detect_route::FAMILY),
    ("displaced", &super::displaced::FAMILY),
    ("endbind", &super::endbind::FAMILY),
    ("episode", &super::episode::FAMILY),
    ("escrow", &super::escrow::FAMILY),
    ("extent", &super::extent::FAMILY),
    ("fill", &super::fill::FAMILY),
    ("following", &super::following::FAMILY),
    ("gate", &super::gate::FAMILY),
    ("grace", &super::grace::FAMILY),
    ("identity", &super::identity::FAMILY),
    ("join", &super::join::FAMILY),
    ("keyops", &super::keyops::FAMILY),
    ("lookup", &super::lookup::FAMILY),
    ("loss", &super::loss::LOSS),
    ("marklog", &super::marklog::FAMILY),
    ("mempool", &super::mempool::FAMILY),
    ("mint", &super::mint::FAMILY),
    ("overlap", &super::overlap::FAMILY),
    ("parked", &super::parked::FAMILY),
    ("payload", &super::payload::FAMILY),
    ("pool", &super::pool::FAMILY),
    ("prefix", &super::prefix::FAMILY),
    ("preserve", &super::preserve::FAMILY),
    ("put", &super::put::FAMILY),
    ("read", &super::read::READ),
    ("reclaim", &super::reclaim::FAMILY),
    ("register", &super::register::FAMILY),
    ("reopen", &super::overlap::REOPEN),
    ("report", &super::report::FAMILY),
    ("rewrite", &super::rewrite::FAMILY),
    ("route", &super::detect_route::FAMILY),
    ("saturation", &super::saturation::FAMILY),
    ("session", &super::session::FAMILY),
    ("settle", &super::settle::FAMILY),
    ("shell", &super::shell::FAMILY),
    ("siblings", &super::siblings::FAMILY),
    ("standbys", &super::standbys::FAMILY),
    ("starting", &super::starting::FAMILY),
    ("suffix", &suffix::SUFFIX),
    ("tail", &super::tail::FAMILY),
    ("tails", &super::tails::FAMILY),
    ("tenure", &super::tenure::FAMILY),
    ("visit", &super::visit::FAMILY),
    ("watchdog", &super::watchdog::FAMILY),
    ("watermark", &super::watermark::FAMILY),
    ("window", &super::window::FAMILY),
]);

/// Ordered cases and the normalized witness texts from their load.
pub struct LoadedCases<'d> {
    dispatch: &'d Dispatch,
    cases: Vec<Case>,
    models: Vec<(&'static [&'static str], String)>,
}

impl LoadedCases<'_> {
    pub fn cases(&self) -> &[Case] {
        &self.cases
    }

    #[cfg(target_os = "linux")]
    pub(super) fn dispatch(&self) -> &Dispatch {
        self.dispatch
    }

    /// `model` returns the normalized witness text this load read for the group that holds `family`.
    /// `model` returns `None` for a `family` outside the groups whose witness model this load read.
    pub fn model(&self, family: &str) -> Option<&str> {
        self.models
            .iter()
            .find(|(group, _)| group.contains(&family))
            .map(|(_, text)| text.as_str())
    }

    /// Uses the case owner's witness text from this load, even if the source has since changed.
    pub fn command(
        &self,
        case: &Case,
        quint: &OsStr,
        directory: &Path,
        port: Option<u16>,
    ) -> Result<Vec<OsString>, Refusal> {
        self.dispatch.command(
            case,
            quint,
            directory,
            port,
            self.model(&case.fields().family),
        )
    }
}

impl Dispatch {
    pub(super) fn registered(&self, name: &str) -> Option<&Family> {
        self.0
            .binary_search_by_key(&name, |(key, _)| key)
            .ok()
            .map(|i| self.0[i].1)
    }

    pub fn family_checks(&self, case: &Case) -> Result<&Family, Refusal> {
        let f = case.fields();
        self.registered(&f.family).ok_or_else(|| {
            let reason = if family_names().any(|name| name == f.family) {
                format!("family {} is not registered", f.family)
            } else {
                format!("unknown family {}", f.family)
            };
            Refusal(format!("{}: {reason}", f.name))
        })
    }

    pub fn constants(&self, case: &Case) -> Result<Settings, Refusal> {
        let constants = self.family_checks(case)?.constants;
        Ok(Settings::overlaid(constants, &case.fields().settings))
    }

    /// The member of a case's result and of its receipt that states what the case ran under, with its name:
    /// `constants`, the case's [`Dispatch::stated_constants`]. The suffix replay, the saturation replay and a replay of
    /// the joins report each trace's bounds in `trace_bounds`. The fixture declaration supplies those bounds.
    ///
    /// # Errors
    ///
    /// `stated` propagates refusals from [`Dispatch::constants`], [`Dispatch::replay_traces`] and
    /// [`Dispatch::replay_steps`].
    pub fn stated(&self, case: &Case) -> Result<(&'static str, Object), Refusal> {
        if case.fields().family == suffix::FAMILY
            && let (Some(declared), Some(driven)) =
                (self.replay_traces(case)?, self.replay_steps(case)?)
        {
            return Ok(("trace_bounds", suffix::trace_bounds(&declared, &driven)));
        }
        if ["join", "saturation"].contains(&case.fields().family.as_str())
            && let Some(declared) = self.replay_traces(case)?
        {
            return Ok(("trace_bounds", join::trace_bounds(&declared)));
        }
        Ok(("constants", self.stated_constants(case)?))
    }

    /// The case's [`Dispatch::constants`] as the object its result and its receipt state: each setting's value as a
    /// text under the setting's name.
    ///
    /// # Errors
    ///
    /// `stated_constants` propagates refusals from [`Dispatch::constants`].
    pub fn stated_constants(&self, case: &Case) -> Result<Object, Refusal> {
        let mut constants = Object::new();
        for (name, value) in self.constants(case)?.entries() {
            constants.insert(name.as_str(), Value::String(value.as_str().into()));
        }
        Ok(constants)
    }

    /// Unknown settings take precedence over inapplicable settings, then trace binding, then file reads.
    /// When `replay_traces` returns `Ok(Some(declared))`, `inputs` verifies `declared.directory()`, joined
    /// to the lexical parent of `source` and normalized by `paths::pure_bytes`, against the models under
    /// `source`, before the family reads its input texts.
    pub fn inputs(&self, case: &Case, source: &Path) -> Result<InputTexts, Refusal> {
        let family = self.family_checks(case)?;
        let f = case.fields();
        let settings = f.settings.entries();
        let mut unknown: Vec<_> = settings
            .iter()
            .map(|(k, _)| k)
            .filter(|k| !family.constants.iter().any(|(key, _)| key == k))
            .collect();
        if !unknown.is_empty() {
            unknown.sort_unstable();
            let names = unknown
                .into_iter()
                .map(|k| property_repr(k))
                .collect::<Vec<_>>()
                .join(", ");
            return Err(Refusal(format!(
                "{}: settings [{names}] name no {} constant",
                f.name, f.family
            )));
        }
        if !settings.is_empty() && matches!(f.command, Command::Typecheck | Command::Replay) {
            let kind = f.command.name();
            return Err(Refusal(format!("{}: a {kind} applies no settings", f.name)));
        }
        if let Some(declared) = self.replay_traces(case)? {
            let top = OsString::from_vec(crate::paths::parent_os(source.as_os_str().as_bytes()));
            verify_fixtures(
                &super::forms::pure_joined(Path::new(&top), declared.directory()),
                source,
                declared.key(),
                declared.traces(),
            )?;
        }
        (family.inputs)(case, source)
    }

    /// Pass the normalized witness text used for generation. TLC step and recipe checks compare
    /// only the argument following the first `--step`.
    ///
    /// # Errors
    ///
    /// `command` propagates the refusals of `family_checks` and of the family's `argv`, and refuses a `tlc` argv that
    /// drops the case's step or recipe. `command` refuses a replay that binds committed traces when the replay carries
    /// a setting, a mutation, a recipe or extra text, declares a violation, a depth or a lasso, or names an invariant,
    /// a temporal property or a step, unless the replay is the control of a regeneration.
    pub fn command(
        &self,
        case: &Case,
        quint: &OsStr,
        directory: &Path,
        port: Option<u16>,
        model: Option<&str>,
    ) -> Result<Vec<OsString>, Refusal> {
        let family = self.family_checks(case)?;
        if case.fields().command == Command::Replay
            && matches!(self.binding(family, case), Traces::Bound(_))
        {
            unaltered(case)?;
        }
        let argv = (family.argv)(case, quint, directory, port, model)?;
        checked_argv(case, argv)
    }

    /// A replay's command depends on its case alone, so `replay_test` passes empty tool arguments.
    /// `replay_test` returns the refusal of [`Self::command`] for a replay whose command is refused.
    pub(super) fn replay_test(&self, case: &Case) -> Result<Option<String>, Refusal> {
        self.operand(case, Command::Replay, "--exact")
    }

    pub(super) fn main_module(&self, case: &Case) -> Option<String> {
        self.operand(case, Command::Tlc, "--main").ok()?
    }

    fn operand(
        &self,
        case: &Case,
        command: Command,
        option: &str,
    ) -> Result<Option<String>, Refusal> {
        if case.fields().command != command {
            return Ok(None);
        }
        let argv = self.command(case, OsStr::new(""), Path::new(""), None, None)?;
        let named = argv.iter().position(|argument| argument == option);
        Ok(named.and_then(|named| argv.get(named + 1)?.to_str().map(str::to_owned)))
    }

    /// Lists the named family's cases from its own module using caller-supplied normalized text,
    /// or `None` for a model-free generator. The bulk listing also includes cases from other modules.
    pub fn family_cases(&self, case: &Case, model: Option<&str>) -> Result<Vec<Case>, Refusal> {
        let family = self.family_checks(case)?;
        let name = &case.fields().family;
        Ok(module_cases(name, family, model)?
            .into_iter()
            .filter(|c| &c.fields().family == name)
            .collect())
    }

    /// List-only entry. Use [`Self::load_cases`] to build commands with the same witness texts.
    /// Undeclared owners remain visible for selection and are refused on family lookup.
    pub fn cases(&self, source: &Path) -> Result<Vec<Case>, Refusal> {
        Ok(self.load_cases(source)?.cases)
    }

    /// All witness reads and closes precede generation. Keep the listing to build commands from those texts.
    pub fn load_cases(&self, source: &Path) -> Result<LoadedCases<'_>, Refusal> {
        self.load_chosen(source, &[] as &[&OsStr])
    }

    /// `load_chosen` lists the cases of every module it generates, in module order.
    /// For an empty `chosen`, it reads every witness model, and every read and close precedes generation.
    /// For a nonempty `chosen`, modules with `witness_model == None` generate before any witness read.
    /// Each further round reads the witness models for the slot indices [`wanted`] returns.
    /// An empty result ends the load.
    /// The loader reads and closes every witness file in a round before generating that round's cases.
    pub fn load_chosen(
        &self,
        source: &Path,
        chosen: &[impl AsRef<OsStr>],
    ) -> Result<LoadedCases<'_>, Refusal> {
        self.load_closing(source, chosen, crate::fixtures::close)
    }

    fn load_closing(
        &self,
        source: &Path,
        chosen: &[impl AsRef<OsStr>],
        mut close: impl FnMut(File) -> io::Result<()>,
    ) -> Result<LoadedCases<'_>, Refusal> {
        let slots: Vec<Slot<'_>> = ORDER
            .iter()
            .filter_map(|&group| {
                let registered = |&name| Some((name, self.registered(name)?));
                let (name, family) = group.iter().find_map(registered)?;
                Some((group, name, family))
            })
            .collect();
        let witness = |at: usize| slots[at].2.module.witness_model;
        let mut texts: Vec<Option<String>> = slots.iter().map(|_| None).collect();
        let mut listed: Vec<Option<Vec<Case>>> = slots.iter().map(|_| None).collect();
        let mut round: Vec<usize> = if chosen.is_empty() {
            (0..slots.len())
                .filter(|&at| witness(at).is_some())
                .collect()
        } else {
            Vec::new()
        };
        loop {
            for &at in &round {
                let Some(model) = witness(at) else { continue };
                let path = super::forms::pure_joined(source, model.file);
                let failed = |e| Refusal(format!("{}: {e}", path.display()));
                texts[at] = Some(read_model_closing(&path, &mut close).map_err(failed)?);
            }
            for &at in &round {
                if let ("session", Some(text)) = (slots[at].1, &texts[at]) {
                    super::judge::step_block(text)?;
                }
            }
            for (at, &(_, name, family)) in slots.iter().enumerate() {
                if listed[at].is_some() || (witness(at).is_some() && texts[at].is_none()) {
                    continue;
                }
                let mut cases = module_cases(name, family, texts[at].as_deref())?;
                cases.retain(|case| {
                    let owner = case.fields().family.as_str();
                    self.registered(owner).is_some() || !family_names().any(|f| f == owner)
                });
                listed[at] = Some(cases);
            }
            let registered = |family: &str| self.registered(family).is_some();
            round = wanted(&slots, &listed, chosen, registered);
            if round.is_empty() {
                break;
            }
        }
        let mut cases = Vec::new();
        let mut models = Vec::new();
        for (((group, _, _), text), listed) in slots.into_iter().zip(texts).zip(listed) {
            cases.extend(listed.into_iter().flatten());
            if let Some(text) = text {
                models.push((group, text));
            }
        }
        Ok(LoadedCases {
            dispatch: self,
            cases,
            models,
        })
    }
}

/// A registered group of [`ORDER`], its first registered family name and that family.
type Slot<'d> = (&'static [&'static str], &'static str, &'d Family);

pub(super) fn named(case: &Case, name: &OsStr) -> bool {
    OsStr::new(&case.fields().name) == name
}

/// `wanted` returns unread slot indices in module order for the next witness-read round.
/// `wanted` selects an unread slot when its group contains the owner family of a listed case named by `chosen`.
/// A name matching only unregistered `family-` prefixes is bare.
/// For an unresolved chosen name with a registered `family-` prefix, listing the last matching slot completes the prefix search.
/// The search for an unresolved bare name ends once every slot whose model declares `bare_names` is listed.
/// The prefix search relies on each module alone generating the case names that start with one of its registered `family-` prefixes.
/// The bare-name search relies on each witness module that generates a bare name declaring `bare_names`.
fn wanted(
    slots: &[Slot<'_>],
    listed: &[Option<Vec<Case>>],
    chosen: &[impl AsRef<OsStr>],
    registered: impl Fn(&str) -> bool,
) -> Vec<usize> {
    let cases = || listed.iter().flatten().flatten();
    let chosen = || chosen.iter().map(AsRef::as_ref);
    let starts = |family: &str, name: &OsStr| {
        let rest = name.as_encoded_bytes().strip_prefix(family.as_bytes());
        rest.is_some_and(|rest| rest.starts_with(b"-"))
    };
    let prefixes = |at: usize, name: &OsStr| {
        let starts = |&family: &&str| registered(family) && starts(family, name);
        slots[at].0.iter().any(starts)
    };
    let open: Vec<&OsStr> = chosen()
        .filter(|&name| !cases().any(|case| named(case, name)))
        .collect();
    let owns = |at: usize| {
        let picked = |case: &&Case| chosen().any(|name| named(case, name));
        let owned = |case: &Case| slots[at].0.contains(&case.fields().family.as_str());
        cases().filter(picked).any(owned)
    };
    let unread = || (0..slots.len()).filter(|&at| listed[at].is_none());
    let round: Vec<usize> = unread()
        .filter(|&at| owns(at) || open.iter().any(|name| prefixes(at, name)))
        .collect();
    let bare = |name: &&OsStr| !(0..slots.len()).any(|at| prefixes(at, name));
    if round.is_empty() && open.iter().any(bare) {
        let lists_bare = |model: WitnessModel| model.bare_names;
        let declared = |at: &usize| slots[*at].2.module.witness_model.is_some_and(lists_bare);
        return unread().filter(declared).take(1).collect();
    }
    round
}

/// Returns the file at `path` as strict UTF-8 text with each CRLF and each lone CR read as LF. A
/// failed open, read, close or decoding is the refusal `<path>: <error>`.
pub(crate) fn read_model(path: &Path) -> Result<String, Refusal> {
    read_model_closing(path, crate::fixtures::close)
        .map_err(|error| Refusal(format!("{}: {error}", path.display())))
}

pub(super) fn read_model_closing(
    path: &Path,
    close: impl FnOnce(File) -> io::Result<()>,
) -> io::Result<String> {
    read_opened(File::open(path)?, close)
}

/// Reads `file` to its end, then closes it through `close`, which takes the file whatever the read
/// returned; a failed close is returned ahead of a failed read. The bytes decode as strict UTF-8,
/// with `InvalidData` for any other bytes, and each CRLF and each lone CR becomes LF.
///
/// A packet-mode pipe discards the unread tail of a packet.
/// On a pipe containing only packet-mode writes, a 64 KiB read request can hold any single packet.
/// `read_opened` returns `FileTooLarge` when the total bytes read exceed [`LIMIT`].
pub(super) fn read_opened(
    file: File,
    close: impl FnOnce(File) -> io::Result<()>,
) -> io::Result<String> {
    read_between(file, 0, LIMIT, close)
}

/// [`read_opened`] on a file of `size` bytes: a read that takes the bytes read past `size` ends the
/// read with `FileTooLarge`, and an end of the file short of `size` ends it with `UnexpectedEof`.
pub(super) fn read_sized(
    file: File,
    size: u64,
    close: impl FnOnce(File) -> io::Result<()>,
) -> io::Result<String> {
    read_between(file, size, size, close)
}

thread_local! {
    /// Whether a reservation on this thread was refused since the note was last taken.
    /// [`no_room`] sets the note on the calling thread: for [`read_between`], which reads a
    /// model's text for [`read_opened`] and [`read_sized`], for the reader of a replay's
    /// fixtures in `traces.rs`, which reads a replay's models and traces into a buffer of its
    /// own, for the JSON parse of a trace in `check` of `traces.rs`, and for the standbys
    /// reducer's line table and blanked copy of a model's text.
    /// Each of the two readers leaves the note only where it returns that refused
    /// reservation, behind a close that succeeded. The listing takes it through
    /// [`unreserved`] where it starts to gather its cases and where it turns a [`Refusal`]
    /// into its own error, so the note is read on the thread that made the read, inside the
    /// same listing. The kind does not travel in the `Refusal`: that is one sentence, which
    /// each family's own reader words from the read's error.
    static UNRESERVED: Cell<bool> = const { Cell::new(false) };
}

/// `unreserved` takes the thread's note: whether a reservation on this thread was refused
/// since the last call. The call clears the note.
#[cfg(target_os = "linux")]
pub(super) fn unreserved() -> bool {
    UNRESERVED.replace(false)
}

/// `no_room` records a failed reservation on the calling thread until [`unreserved`] clears the flag.
pub(in crate::quint_check) fn no_room() {
    UNRESERVED.set(true);
}

fn read_between(
    mut file: File,
    least: u64,
    most: u64,
    close: impl FnOnce(File) -> io::Result<()>,
) -> io::Result<String> {
    let mut bytes = Vec::new();
    let mut chunk = [0; 1 << 16];
    let mut lacked = false;
    let past = |held: usize, n: usize| {
        let read = held
            .checked_add(n)
            .and_then(|read| u64::try_from(read).ok());
        read.is_none_or(|read| read > most)
    };
    let read = loop {
        match file.read(&mut chunk) {
            Ok(0) if u64::try_from(bytes.len()).is_ok_and(|read| read < least) => {
                let shrunk = "the file ended short of its size";
                break Err(io::Error::new(io::ErrorKind::UnexpectedEof, shrunk));
            }
            Ok(0) => break Ok(()),
            Ok(n) if past(bytes.len(), n) => {
                let grown = "the file holds more bytes than its bound";
                break Err(io::Error::new(io::ErrorKind::FileTooLarge, grown));
            }
            Ok(n) if bytes.try_reserve(n).is_err() => {
                lacked = true;
                break Err(io::ErrorKind::OutOfMemory.into());
            }
            Ok(n) => bytes.extend_from_slice(&chunk[..n]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => break Err(e),
        }
    };
    close(file)?;
    if lacked {
        no_room();
    }
    read?;
    let undecodable = |_| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "stream did not contain valid UTF-8",
        )
    };
    String::from_utf8(bytes).map(newlines).map_err(undecodable)
}

fn module_cases(name: &str, family: &Family, model: Option<&str>) -> Result<Vec<Case>, Refusal> {
    if name != "join" {
        return (family.module.cases)(model);
    }
    let mut cases = vec![forms::typecheck(name)?];
    cases.extend((family.module.cases)(model)?);
    Ok(cases)
}

fn checked_argv(case: &Case, argv: Vec<OsString>) -> Result<Vec<OsString>, Refusal> {
    let f = case.fields();
    if f.command == Command::Tlc {
        let step = argv
            .windows(2)
            .find(|pair| pair[0] == "--step")
            .map(|pair| pair[1].as_os_str());
        if let Some(wanted) = f.step.as_deref().filter(|s| !s.is_empty())
            && step != Some(OsStr::new(wanted))
        {
            return Err(Refusal(format!(
                "{}: the {} command drops the case's step {wanted}",
                f.name, f.family
            )));
        }
        if !f.recipe.is_empty() && step != Some(OsStr::new("recipe")) {
            return Err(Refusal(format!(
                "{}: the {} command drops the case's recipe",
                f.name, f.family
            )));
        }
    }
    Ok(argv)
}
