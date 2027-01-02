//! Whether the workspace lane's test build compiles a test or a module on each of its two
//! architectures, read from a crate root's text and its module files, and the witnesses and
//! ignores that build lists. Every answer holds for the one architecture asked, and a `cfg`
//! refuses the answer where the options with a value leave its predicate undecided.
//!
//! A [`Fault`] of this module carries one of three kinds by its class: [`unweighed`] holds for a
//! `cfg` the reader cannot weigh, [`no_scope`] for a module path or a name that leads to no
//! scope, and every other class is a file the walk failed to read or a comment that never closes.

use std::cell::{OnceCell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::LazyLock;

use regex::Regex;

use super::fault::Fault;
use super::items::{ATTRIBUTE, Item, Items, Kind, NAME_CHARACTER, unbuilt};
use super::shared::spelled;
use super::views::rust_views;
use crate::classes::{SPACE, captures_bounded, compiled, is_word};
use crate::control_text::{
    Declared, Formula, Input, Refusal, Root, Siblings, attributed, body_opens_inner, cfg_formula,
    cfg_truth, cfg_weigh, gated_listing_walk, listed_name, nested, outermost, starts_item,
};
use crate::json::Value;
use crate::python;
use crate::rust_text::Lexeme;
use crate::text::{Text, is_space, text, words};

/// An architecture of the hosts that run the workspace lane.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Arch {
    X86_64,
    Aarch64,
}

impl Arch {
    /// Both architectures, in the lane's order.
    pub const LANE: [Self; 2] = [Self::X86_64, Self::Aarch64];

    /// The value of `target_arch` on a host of this architecture.
    pub fn name(self) -> &'static str {
        match self {
            Self::X86_64 => "x86_64",
            Self::Aarch64 => "aarch64",
        }
    }
}

/// The options the lane's test build sets or leaves unset: the dev profile with its debug
/// assertions, outside Miri and loom, on a target of the Unix family.
pub(super) const LANE_OPTIONS: [(&str, bool); 8] = [
    ("test", true),
    ("debug_assertions", true),
    ("miri", false),
    ("loom", false),
    ("unix", true),
    ("windows", false),
    ("kestrike_asan", false),
    ("spdk_sys_asan", false),
];

/// The values of each key-value option on a 64-bit Linux host of either architecture, whose
/// target is `<arch>-unknown-linux-gnu`. The tables hold `target_arch` apart, as the
/// architecture's own name.
pub(super) const LANE_VALUES: [(&str, &[&str]); 7] = [
    ("target_os", &["linux"]),
    ("target_family", &["unix"]),
    ("target_env", &["gnu"]),
    ("target_vendor", &["unknown"]),
    ("target_endian", &["little"]),
    ("target_pointer_width", &["64"]),
    ("target_has_atomic", &["8", "16", "32", "64", "ptr"]),
];

/// The values an `aarch64` host holds beside [`LANE_VALUES`]: its atomics reach 128 bits.
const AARCH64_VALUES: [(&str, &str); 1] = [("target_has_atomic", "128")];

/// The values a 64-bit Linux host of `arch` holds for the key-value option `name`.
pub(super) fn lane_values(name: &str, arch: Arch) -> Option<Vec<&'static str>> {
    let (_, shared) = LANE_VALUES.iter().find(|(key, _)| *key == name)?;
    let mut values = shared.to_vec();
    if arch == Arch::Aarch64 {
        let further = AARCH64_VALUES.iter().filter(|(key, _)| *key == name);
        values.extend(further.map(|&(_, value)| value));
    }
    Some(values)
}

const UNWEIGHED: &str = "ValueError";
const UNPARSED: &str = "Unparsed";
const NO_SCOPE: &str = "LookupError";

/// Whether `fault` is a `cfg` this module cannot weigh: a predicate outside the grammar, a name
/// the lane's tables hold no value for, or an attribute other than `cfg` that applies one.
pub fn unweighed(fault: &Fault) -> bool {
    matches!(fault.class(), UNWEIGHED | UNPARSED)
}

/// Whether `fault` is a module path that leads to no single scope, or a name its scope does not
/// declare.
pub fn no_scope(fault: &Fault) -> bool {
    fault.class() == NO_SCOPE
}

/// `fault`, the refusal of a gate, with the path of `file`, which holds the gate's
/// declaration, ahead of its reason.
fn filed(fault: &Fault, file: &Path) -> Fault {
    Fault::new(fault.class(), text!(spelled(file), ": ", *fault.reason()))
}

/// The formula of `predicate`, or the formula reader's refusal as a fault: class `Unparsed` for
/// a predicate outside the grammar and `ValueError` for one that nests too deep.
pub(super) fn weighed(predicate: &str) -> Result<Formula, Fault> {
    cfg_formula(predicate).map_err(|refusal| {
        let class = match refusal {
            Refusal::Unparsed(_) => UNPARSED,
            Refusal::Depth(_) => UNWEIGHED,
        };
        Fault::new(class, refusal.to_string())
    })
}

/// The workspace lane's test build disables these features, each named with the directory of the
/// package that declares it. [`cfg_holds`] reads `feature = "<name>"` as false in a predicate of
/// that package.
pub(super) const LANE_FEATURES_OFF: [(&str, &str); 1] = [("kestrike", "measure")];

/// Returns whether `predicate`, the text between the parentheses of a `cfg` attribute of the
/// package whose directory is `krate`, holds in
/// the lane's test build on a host of `arch`. A predicate holds or fails where its parts
/// decide it, whatever an option the tables hold no value for would add: `any(test, kani)`
/// holds, and `all(miri, feature = "wide")` does not.
///
/// # Errors
///
/// An [`unweighed`] fault with the formula reader's sentence for a predicate it refuses, and with
/// `cfg(<predicate>) names <name>, which the workspace lane's build declares no value for` for
/// the first option outside [`LANE_OPTIONS`] or key outside [`LANE_VALUES`], `target_arch` and
/// `feature` when [`LANE_FEATURES_OFF`] holds its value for `krate`, of a predicate that the
/// options with a value leave undecided.
pub fn cfg_holds(krate: &str, predicate: &str, arch: Arch) -> Result<bool, Fault> {
    let formula = weighed(predicate)?;
    let known = move |name: &str, value: Option<&str>| match value {
        None => LANE_OPTIONS
            .iter()
            .find(|(option, _)| *option == name)
            .map(|&(_, held)| held),
        Some(value) if name == "target_arch" => Some(value == arch.name()),
        Some(value) if name == "feature" && LANE_FEATURES_OFF.contains(&(krate, value)) => {
            Some(false)
        }
        Some(value) => lane_values(name, arch).map(|values| values.contains(&value)),
    };
    if let Some(held) = cfg_weigh(&formula, known) {
        return Ok(held);
    }
    cfg_truth(&formula, |name, value| {
        known(name, value).ok_or_else(|| {
            Fault::new(
                UNWEIGHED,
                format!(
                    "cfg({predicate}) names {name}, which the workspace lane's build declares no value for"
                ),
            )
        })
    })
}

/// `CFG_ATTRIBUTE` matches direct inner and outer `cfg` attributes in masked code through the
/// predicate's opening `(`.
static CFG_ATTRIBUTE: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"#{SPACE}*!?{SPACE}*\[{SPACE}*cfg{SPACE}*\(")));

/// `cfg` and its `(`; the search holds the match to a word edge ahead of `cfg`.
static APPLIED_CFG: LazyLock<Regex> = LazyLock::new(|| compiled(&format!(r"cfg{SPACE}*\(")));

/// One attribute of a run in masked code, inner or outer, with blanks around the `!`.
static GATE_ATTRIBUTE: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"#{SPACE}*!?{SPACE}*{}", &ATTRIBUTE[1..])));

/// The first word of the path of `attribute`, one match of [`GATE_ATTRIBUTE`]: `doc` for
/// `#[doc = ""]`, and `cfg_attr` for an inner `#![cfg_attr(unix, path = "")]`.
fn head(attribute: &str) -> &str {
    let opened = |c: char| matches!(c, '#' | '!' | '[' | ':') || is_space(u32::from(c));
    let path = attribute.trim_start_matches(opened);
    path.split(|c: char| !is_word(c)).next().unwrap_or_default()
}

/// U+200E and U+200F, which the Rust lexer reads as white space between tokens and the
/// patterns of this module do not: a run of attributes that holds one in its code is read
/// by neither gate.
const MARKS: [char; 2] = ['\u{200e}', '\u{200f}'];

/// `text` with each comment blank and each literal as written: the text a build weighs. A
/// byte offset of the answer is the same offset of `text`.
fn commentless(text: &str) -> String {
    let mut live = text.to_owned();
    for (kind, start, end) in crate::rust_text::lexemes(text) {
        if matches!(kind, Lexeme::Comment | Lexeme::Unclosed) {
            live.replace_range(start..end, &crate::rust_text::blank(&text[start..end]));
        }
    }
    live
}

/// Returns whether every `cfg` attribute in `attributes`, a run of the package whose directory
/// is `krate`, holds on a host of `arch`. A direct
/// `cfg` attribute is found on the masked code of `attributes`, where each comment and each
/// literal is blank: its `#`, an inner attribute's `!`, its `[`, the word and the parenthesis
/// that opens its predicate, with blanks between them. The text of an attribute inside a
/// literal or a comment so opens no predicate. The predicate runs to its closing parenthesis
/// in masked code, so a parenthesis inside a quoted value closes nothing, and it goes to
/// [`cfg_holds`] as the source writes it, with each comment blank and each value kept.
///
/// # Errors
///
/// The first fault of [`cfg_holds`]. Then an [`unweighed`] fault where the text outside those
/// attributes holds `target_arch` (`an attribute that is no cfg names target_arch: <text>`) or
/// applies a `cfg(` (`an attribute that is no cfg applies one: <text>`), with `<text>` the words
/// of `attributes` joined by one space. That search reads each comment as blank, and each
/// literal of a direct attribute that is neither a `cfg` nor a `cfg_attr` as blank too: the
/// text of a `doc` and the file of a `path` name no option and apply nothing, so such a
/// run holds as its direct `cfg` attributes do. A `cfg_attr` is searched as the source
/// writes it, its literals among it, since the reader expands none. Ahead of both, an
/// [`unweighed`] fault (`an attribute holds U+200E or U+200F between its tokens: <text>`)
/// for a run that names `cfg` and holds one of those marks in its masked code: the lexer
/// reads each as white space, so one can stand between the tokens of a `cfg` that the
/// patterns then do not find. A mark inside a literal or a comment is no code.
pub fn attributes_hold(krate: &str, attributes: &str, arch: Arch) -> Result<bool, Fault> {
    let named = attributes.contains("cfg");
    if !named && !attributes.contains("target_arch") {
        return Ok(true);
    }
    let mut held = true;
    let mut rest = String::new();
    let mut at = 0;
    // A blanked span keeps its length in bytes, so an offset of `attributes` is the same
    // offset of `masked`, of `live` and of `searched`.
    let masked = crate::rust_text::code(attributes);
    let joined = || words(attributes).collect::<Vec<_>>().join(" ");
    if named && masked.contains(MARKS) {
        let marked = "an attribute holds U+200E or U+200F between its tokens: ";
        return Err(Fault::new(UNWEIGHED, format!("{marked}{}", joined())));
    }
    let live = commentless(attributes);
    // A literal gates nothing outside a `cfg` and a `cfg_attr`: each other direct attribute
    // is searched as masked code, where its literals are blank.
    let mut searched = live.clone();
    for direct in GATE_ATTRIBUTE.find_iter(&masked) {
        if !matches!(head(direct.as_str()), "cfg" | "cfg_attr") {
            searched.replace_range(direct.range(), &masked[direct.range()]);
        }
    }
    let groups = nested(&masked);
    let found = named.then(|| CFG_ATTRIBUTE.find_iter(&masked));
    for opened in found.into_iter().flatten() {
        // Only outermost `cfg` attributes in the run contribute predicates.
        if opened.start() < at || !outermost(&groups, opened.start()) {
            continue;
        }
        let mut depth = 1_usize;
        let (mut last, mut end) = (opened.end(), opened.end());
        for (offset, c) in masked[opened.end()..].char_indices() {
            if depth == 0 {
                break;
            }
            match c {
                '(' => depth += 1,
                ')' => depth -= 1,
                _ => {}
            }
            last = opened.end() + offset;
            end = last + c.len_utf8();
        }
        // The predicate ends ahead of the last character read: its closing parenthesis, or the
        // text's last character where the parenthesis never closes.
        rest.push_str(&searched[at..opened.start()]);
        at = end;
        held = cfg_holds(krate, &live[opened.end()..last], arch)?;
        if !held {
            // The build drops the item at its first `cfg` that fails, so the read ends there.
            at = searched.len();
            break;
        }
    }
    rest.push_str(&searched[at..]);
    if rest.contains("target_arch") {
        return Err(Fault::new(
            UNWEIGHED,
            format!(
                "an attribute that is no cfg names target_arch: {}",
                joined()
            ),
        ));
    }
    if named && captures_bounded(&APPLIED_CFG, &rest, 0).is_some() {
        return Err(Fault::new(
            UNWEIGHED,
            format!("an attribute that is no cfg applies one: {}", joined()),
        ));
    }
    Ok(held)
}

/// One attribute of an item's attribute lines in masked code.
static DIRECT_ATTRIBUTE: LazyLock<Regex> = LazyLock::new(|| compiled(ATTRIBUTE));

/// A `fn` or `mod` keyword and the name behind it in masked code: group 1 captures the
/// keyword and group 2 the name as written.
static HEADER_WORDS: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"(fn|mod){SPACE}+((?:r#)?{NAME_CHARACTER}+)")));

/// Whether one direct attribute of `masked`, an item's attribute lines in masked code, is the
/// whole `#[test]`. The same text inside another attribute's brackets or in a literal is no
/// attribute of the item.
fn marked(masked: &str) -> bool {
    let mut direct = DIRECT_ATTRIBUTE.find_iter(masked);
    direct.any(|attribute| attribute.as_str() == "#[test]")
}

/// Each module scope pairs its code with items identified from its masked code.
pub struct ScopeViews {
    code: String,
    items: Items,
    groups: Vec<Range<usize>>,
    /// Each kind and listed name that [`ScopeViews::unread`] finds, computed on first use.
    unread: OnceCell<Vec<(Kind, String, Unowned)>>,
    /// The file that holds the scope's text: the module's own file, and for an inline
    /// module the file its header stands in.
    file: PathBuf,
}

/// Why the listing reader takes no answer from one declaration: the forms that the
/// control-text reader refuses for a function's test status.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Unowned {
    /// An attribute stands directly ahead of the declaration's attribute lines, on a line
    /// that is none of them: behind code on its line, or with a blank behind its `#`.
    Run,
    /// The function's body opens with an inner attribute.
    Body,
    /// The keyword stands at the scope's outer depth behind a qualifier or other code on its
    /// line, where the item pattern reads a header behind its attributes and visibility.
    Form,
    /// The keyword and the name stand in the input of a macro at the scope's outer depth.
    Macro,
}

impl Unowned {
    fn clause(self) -> &'static str {
        match self {
            Self::Run => {
                "behind an attribute on a line that is no line of its run of attributes: one \
                 item owns one whole run, and the reader takes no part of it for the whole"
            }
            Self::Body => {
                "with a body that opens with an inner attribute, which the reader weighs for \
                 no function"
            }
            Self::Form => {
                "behind a qualifier or other code, a form the reader takes no header from"
            }
            Self::Macro => "in the input of a macro, which the reader expands for no declaration",
        }
    }
}

impl ScopeViews {
    fn new(code: &str, masked: &str, file: &Path) -> Self {
        Self {
            code: code.to_owned(),
            items: Items::new(masked),
            groups: nested(masked),
            unread: OnceCell::new(),
            file: file.to_owned(),
        }
    }

    pub fn code(&self) -> &str {
        &self.code
    }

    pub fn items(&self) -> &Items {
        &self.items
    }

    pub fn outside_groups(&self, at: usize) -> bool {
        outermost(&self.groups, at)
    }

    /// Whether the outermost delimiter group that holds `at` is a macro's input: `!` stands
    /// ahead of its opening delimiter, with the name of a `macro_rules!` definition between
    /// the two where the group holds that definition's rules.
    /// The bracket behind `#!` belongs to an inner attribute.
    fn macro_input(&self, at: usize) -> bool {
        let masked = self.items.masked();
        let blank = |c: char| is_space(u32::from(c));
        let held = self.groups.partition_point(|group| group.end <= at);
        let Some(group) = self.groups.get(held) else {
            return false;
        };
        let ahead = masked[..group.start - 1].trim_end_matches(blank);
        let called = |ahead: &str, name: fn(&str) -> bool| {
            let head = ahead.strip_suffix('!');
            head.is_some_and(|head| name(head.trim_end_matches(blank)))
        };
        if called(ahead, |head| head.ends_with(is_word)) {
            return true;
        }
        let ruled = ahead.trim_end_matches(is_word).trim_end_matches(blank);
        ruled.len() < ahead.len() && called(ruled, |head| head.ends_with("macro_rules"))
    }

    /// Each kind and listed name of a `fn` or `mod` header that the scope's build can compile
    /// and that [`Items`] holds no item for, with the form it stands in: [`Unowned::Form`]
    /// for a keyword at the scope's outer depth, and [`Unowned::Macro`] for a keyword inside
    /// a macro's input. A header inside any other delimiter group belongs to that group's
    /// item.
    fn unread(&self) -> &[(Kind, String, Unowned)] {
        self.unread.get_or_init(|| {
            let masked = self.items.masked();
            let items = self.items.index().flat_map(|(_, _, items)| items);
            let read: HashSet<usize> = items.map(|item| item.name().start).collect();
            let mut found = Vec::new();
            for header in HEADER_WORDS.captures_iter(masked) {
                let word = header.get(1).expect("the keyword always takes part");
                let name = header.get(2).expect("the name always takes part");
                let ahead = &masked[..word.start()];
                if ahead.ends_with("r#") || ahead.ends_with(is_word) {
                    continue;
                }
                let form = if self.outside_groups(word.start()) {
                    if read.contains(&name.start()) {
                        continue;
                    }
                    Unowned::Form
                } else if self.macro_input(word.start()) {
                    Unowned::Macro
                } else {
                    continue;
                };
                let kind = if word.as_str() == "fn" {
                    Kind::Fn
                } else {
                    Kind::Mod
                };
                if let Some(listed) = listed_name(name.as_str()) {
                    found.push((kind, listed, form));
                }
            }
            found
        })
    }

    /// The attribute lines of each `kind` item that libtest lists as `name` and that the scope
    /// declares directly and outside every brace block, with the offset they start at and
    /// whether one of its direct
    /// attributes is the whole `#[test]`. The name is compared with the one spelling libtest
    /// prints for the declaration: `probe` finds `fn r#probe`, and `r#probe` finds none.
    ///
    /// One item owns one whole run of attributes. `Err` where a declaration of the name
    /// stands in a form the reader takes no answer from, as the control-text reader refuses
    /// it: an attribute directly ahead of its attribute lines, on a line that is none of
    /// them, and a function's body that opens with an inner attribute. `Err` as well for a
    /// header of the name that [`ScopeViews::unread`] finds. No other declaration
    /// of the name answers in its place.
    fn declared(&self, kind: Kind, name: &str) -> Result<Vec<(usize, &str, bool, bool)>, Unowned> {
        let mut unread = self.unread().iter();
        if let Some((_, _, form)) = unread.find(|(held, listed, _)| *held == kind && listed == name)
        {
            return Err(*form);
        }
        let masked = self.items.masked();
        let whole = 0..masked.len();
        let mut found = Vec::new();
        let mut items = self.items.listed_matches(&whole, kind, name, false);
        items.extend(self.items.listed_matches(&whole, kind, name, true));
        items.sort_by_key(|item| item.span().start);
        for item in items {
            if !self.outside_groups(item.span().start) {
                continue;
            }
            let lines = item.attributes();
            let unbuilt = item.unbuilt();
            if !unbuilt && attributed(&masked[..lines.start]) {
                return Err(Unowned::Run);
            }
            if !unbuilt && !starts_item(&masked[..lines.start]) {
                return Err(Unowned::Form);
            }
            if !unbuilt && kind == Kind::Fn && body_opens_inner(masked, item.name().end) {
                return Err(Unowned::Body);
            }
            let test = marked(&masked[lines.clone()]);
            found.push((lines.start, &self.code[lines], test, unbuilt));
        }
        Ok(found)
    }
}

/// [`LaneRoot::lane_witness`] enqueues at most `WITNESS_SCOPES` module paths, counting the
/// starting module: it attempts at most that many scope lookups, and its frontier never holds
/// more paths than that.
pub const WITNESS_SCOPES: usize = 1 << 16;

/// [`LaneRoot::lane_witness`] holds at most `WITNESS_BYTES` bytes in one search: the bytes
/// of each module path it enqueues and of the code of each scope view it keeps, which is
/// eight times the bound of one root's text.
pub const WITNESS_BYTES: usize = 64 << 20;

type Read = Result<Option<Rc<ScopeViews>>, Fault>;

/// One build a placed read of the admission asks: the test build on a host of `arch` that the
/// citing lane runs, as `mode` names it.
#[cfg(target_os = "linux")]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct Build {
    pub arch: Arch,
    pub mode: Mode,
}

/// The kind of build a lane's command compiles its tests in. Each sets the options of
/// [`LANE_OPTIONS`] as the workspace lane has them, but for the options it is named for.
#[cfg(target_os = "linux")]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Mode {
    /// The workspace lane's test build, which the lanes that name no build of their own run.
    Plain,
    /// The test build under Miri, as the lanes `miri` and `sweep` run it: `miri` is set.
    Miri,
    /// The test build of the `loom` lane: `loom` is set, and `debug_assertions` is not, since
    /// the lane builds its tests with `--release` and the release profile leaves them off.
    Loom,
    /// The build of the `kani` lane's harnesses: `kani` is set and `test` is not, since the
    /// lane compiles the package's library and no test target.
    Kani,
    /// The test build of the `asan` lane, under address sanitizer: the build script of a
    /// package of [`SANITIZED`] sets that package's flag for such a build.
    Asan,
}

/// The head of a direct `cfg` attribute in masked code, through the parenthesis that opens its
/// predicate.
#[cfg(target_os = "linux")]
static GATE_CFG: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"\A#{SPACE}*!?{SPACE}*\[{SPACE}*cfg{SPACE}*\(")));

/// The tail of a direct `cfg` attribute behind its predicate.
#[cfg(target_os = "linux")]
static GATE_CLOSE: LazyLock<Regex> = LazyLock::new(|| compiled(&format!(r"\A\){SPACE}*\]\z")));

/// The crate whose attributes keep or remove an item by the version of the compiler: the
/// first word of the path of each, as `#[rustversion::nightly]` writes it.
#[cfg(target_os = "linux")]
const VERSIONED: &str = "rustversion";

/// The `cfg` that the build script of a package sets for a build under address sanitizer,
/// by the package's directory: each flag is its own package's, and the build of another
/// package declares none of it.
#[cfg(target_os = "linux")]
pub(super) const SANITIZED: [(&str, &str); 2] =
    [("kestrike", "kestrike_asan"), ("spdk-sys", "spdk_sys_asan")];

#[cfg(target_os = "linux")]
impl Build {
    /// The name a reader keeps this build's scopes under.
    pub(super) fn name(self) -> &'static str {
        match (self.arch, self.mode) {
            (Arch::X86_64, Mode::Plain) => "x86_64",
            (Arch::Aarch64, Mode::Plain) => "aarch64",
            (Arch::X86_64, Mode::Miri) => "x86_64 under miri",
            (Arch::Aarch64, Mode::Miri) => "aarch64 under miri",
            (Arch::X86_64, Mode::Loom) => "x86_64 under loom",
            (Arch::Aarch64, Mode::Loom) => "aarch64 under loom",
            (Arch::X86_64, Mode::Kani) => "x86_64 under kani",
            (Arch::Aarch64, Mode::Kani) => "aarch64 under kani",
            (Arch::X86_64, Mode::Asan) => "x86_64 under asan",
            (Arch::Aarch64, Mode::Asan) => "aarch64 under asan",
        }
    }

    /// What this build of the package `krate` holds for one option, derived from the build's
    /// target, its package and its mode: the lane's tables for the target, with `miri`,
    /// `loom`, `kani`, `test` and `debug_assertions` as the build's mode has them and the
    /// package's sanitizer flag of [`SANITIZED`] set under address sanitizer and unset in
    /// every other build of the package. `None` for an option the tables declare no value
    /// for, which stays undecided: a feature, a flag a command line passes, and a sanitizer
    /// flag of another package, which no build of `krate` declares. `profiled` says that a
    /// profile of the checkout's root manifest writes `debug-assertions`: the reader models
    /// no profile, so `debug_assertions` is then undecided in every build.
    fn held(self, krate: &str, name: &str, value: Option<&str>, profiled: bool) -> Option<bool> {
        let sanitized = || {
            let own = SANITIZED.iter().find(|(_, flag)| *flag == name)?;
            (own.0 == krate).then_some(self.mode == Mode::Asan)
        };
        match value {
            None if name == "miri" => Some(self.mode == Mode::Miri),
            None if name == "loom" => Some(self.mode == Mode::Loom),
            None if name == "kani" => Some(self.mode == Mode::Kani),
            None if SANITIZED.iter().any(|(_, flag)| *flag == name) => sanitized(),
            None if name == "test" => Some(self.mode != Mode::Kani),
            None if name == "debug_assertions" && profiled => None,
            None if name == "debug_assertions" => Some(self.mode != Mode::Loom),
            None => {
                let found = LANE_OPTIONS.iter().find(|(option, _)| *option == name);
                found.map(|&(_, held)| held)
            }
            Some(value) if name == "target_arch" => Some(value == self.arch.name()),
            Some(value) => lane_values(name, self.arch).map(|values| values.contains(&value)),
        }
    }

    /// Whether this build of the package `krate` compiles what stands below `attributes`, a
    /// run of outer attributes
    /// or the inner attributes of a scope as the source writes them, or `None` where the run
    /// holds a condition the build's tables give no answer for. Each direct attribute is
    /// weighed alone. A direct `cfg` attribute holds where its predicate does: the predicate
    /// is read as the source writes it, with each comment blank and each value kept, and an
    /// option the
    /// tables hold no value for leaves the predicate undecided unless the rest decides it, as
    /// `any(miri, feature = "wide")` holds under Miri. An attribute that is no `cfg` and holds the tokens
    /// of one, as a `cfg_attr` that applies a `cfg`, is undecided, since the reader expands
    /// none. Every other attribute gates nothing. A run with one attribute that does not hold
    /// is not compiled, whatever else it holds; otherwise one undecided attribute leaves the
    /// run undecided, which is no answer of `true`. A direct attribute whose path opens with
    /// [`VERSIONED`] is undecided too: it keeps or removes its item by the compiler's
    /// version, which no table holds. A run that names `cfg` and holds U+200E
    /// or U+200F in its masked code is undecided whole: the lexer reads each as white space,
    /// and one between the tokens of a `cfg` hides it from the patterns. `profiled` is what
    /// [`super::rooting::assertions_written`] says of the checkout: where it holds, a
    /// predicate that `debug_assertions` decides is undecided.
    pub(super) fn compiles(self, krate: &str, attributes: &str, profiled: bool) -> Option<bool> {
        if !attributes.contains("cfg") && !attributes.contains(VERSIONED) {
            return Some(true);
        }
        let masked = crate::rust_text::code(attributes);
        // A mark the lexer reads as white space can stand between the tokens of a `cfg`.
        if masked.contains(MARKS) {
            return None;
        }
        let live = commentless(attributes);
        let mut undecided = false;
        let mut at = 0;
        let mut outside = String::new();
        for direct in GATE_ATTRIBUTE.find_iter(&masked) {
            outside.push_str(&masked[at..direct.start()]);
            at = direct.end();
            let Some(opened) = GATE_CFG.find(direct.as_str()) else {
                undecided |= head(direct.as_str()) == VERSIONED
                    || captures_bounded(&APPLIED_CFG, direct.as_str(), 0).is_some();
                continue;
            };
            let inside = &direct.as_str()[opened.end()..];
            let mut depth = 1_usize;
            let closed = inside.bytes().position(|byte| {
                depth += usize::from(byte == b'(');
                depth -= usize::from(byte == b')');
                depth == 0
            });
            let whole = closed.filter(|&close| GATE_CLOSE.is_match(&inside[close..]));
            let predicate = whole.map(|close| {
                let start = direct.start() + opened.end();
                &live[start..start + close]
            });
            match predicate.and_then(|predicate| self.weighs(krate, predicate, profiled)) {
                Some(true) => {}
                Some(false) => return Some(false),
                None => undecided = true,
            }
        }
        outside.push_str(&masked[at..]);
        undecided |= captures_bounded(&APPLIED_CFG, &outside, 0).is_some();
        (!undecided).then_some(true)
    }

    /// Whether `predicate`, a `cfg` predicate as the source writes it with each comment
    /// blank, holds in this build of the package `krate`: the first argument of a
    /// `cfg_attr`, weighed as [`Self::compiles`] weighs the predicate of a direct `cfg`,
    /// with `profiled` as it takes it. `None` where the formula's reader refuses the
    /// predicate and where the build's tables leave it undecided.
    pub(super) fn weighs(self, krate: &str, predicate: &str, profiled: bool) -> Option<bool> {
        let formula = cfg_formula(predicate).ok()?;
        cfg_weigh(&formula, |name, value| {
            self.held(krate, name, value, profiled)
        })
    }
}

/// The crate root caches resolved scopes and [`no_scope`] faults by module path and
/// architecture. A later lookup retries the walk after any other fault. The cached results hold
/// while the module files under the directory stay as they are.
pub struct LaneRoot<'a> {
    text: &'a str,
    /// Each span of `text` that holds the text of a sibling file the root includes, with
    /// that file's path.
    inserted: &'a [(Range<usize>, PathBuf)],
    /// The sibling files of the root, from which a walk splices the includes of an inline
    /// module it selects.
    siblings: Option<&'a Siblings>,
    /// The top of the checkout the root was read in, to which each walk holds the module
    /// files it opens; `None` for a root that its reader places in none.
    within: Option<&'a Path>,
    directory: &'a Path,
    source: &'a Path,
    krate: &'a str,
    scopes: RefCell<HashMap<(Vec<String>, Arch), Read>>,
    declared: RefCell<Declared>,
}

impl<'a> LaneRoot<'a> {
    /// `text` is the root's text, `directory` the directory its modules resolve under, and
    /// `source` the root file, which names the root in a fault. A walk reads the text as
    /// [`crate::control_text::lexed`] gives it; a byte order mark and a carriage return with no line
    /// feed behind it are the caller's to read.
    pub fn new(text: &'a str, directory: &'a Path, source: &'a Path) -> Self {
        Self {
            text,
            inserted: &[],
            siblings: None,
            within: None,
            directory,
            source,
            krate: "",
            scopes: RefCell::new(HashMap::new()),
            declared: RefCell::new(Declared::default()),
        }
    }

    /// The root uses `krate` as the package directory name for lookups in
    /// [`LANE_FEATURES_OFF`].
    pub(super) fn of_package(mut self, krate: &'a str) -> Self {
        self.krate = krate;
        self
    }

    /// This root as `root` holds it beside its text: each span of the text that holds the
    /// text of a sibling file it includes, with that file's path, so that a fault of a
    /// declaration inside such a span names the sibling file; the root's sibling files,
    /// from which each walk splices the includes of an inline module it selects; and the
    /// top of the checkout that `root` was read in, to which each walk holds the module
    /// files it opens.
    pub(super) fn with_siblings(mut self, root: &'a Root) -> Self {
        self.inserted = &root.inserted;
        self.siblings = root.siblings.as_ref();
        self.within = root.within.as_deref();
        self
    }

    /// The one scope the module path `names` leads to from the root in the lane's build on a
    /// host of `arch`. The walk weighs the attributes of each module declaration on the way
    /// with [`attributes_hold`], ahead of opening the declaration's file, and follows the
    /// declarations that build compiles alone: a file that only the other architecture's
    /// build reads is not opened, and two declarations of one name that the two builds divide
    /// lead to one scope each. The walker evaluates each scope's inner attributes before
    /// splicing sibling includes.
    ///
    /// # Errors
    ///
    /// A [`no_scope`] fault with `the module path '<path>' resolves to <n> module scopes` where
    /// the walk reaches no scope or more than one: the scopes are counted as the walk reaches
    /// them behind its gates, so two declarations of a module that one build compiles are
    /// two scopes, with one text or with two. The fault of [`attributes_hold`] for a
    /// declaration on the way whose attributes it cannot weigh, with the path of the file
    /// that holds the declaration ahead of its reason: the root, a module file, or the
    /// sibling file whose text stands in the place of its include at the root's own scope.
    /// A declaration inside the text of a sibling that an inline module includes carries
    /// the file that holds the module's header, since the walk keeps the spans of the
    /// root's own splice alone. The walk's fault for a module
    /// file it
    /// fails to read and for a path of 128 names or more, and the views' fault for a block
    /// comment that never closes. If the walk finds a lone carriage return in a module file, it
    /// returns a fault with the file's path and the line containing the carriage return, and for a
    /// module file that [`crate::control_text::lexed`] refuses one with the file's path.
    pub fn scope_views(&self, names: &[&str], arch: Arch) -> Result<Option<Rc<ScopeViews>>, Fault> {
        let path: Vec<String> = names.iter().map(|&name| name.to_owned()).collect();
        let key = (path, arch);
        if let Some(read) = self.scopes.borrow().get(&key) {
            return read.clone();
        }
        let first = Input::Root(
            Root {
                text: crate::control_text::lexed(self.text.to_owned(), self.source)?,
                inserted: self.inserted.to_vec(),
                siblings: self.siblings.cloned(),
                within: self.within.map(Path::to_owned),
            },
            self.directory.to_owned(),
            self.source.to_owned(),
        );
        let mut refused = None;
        let mut gate = |attributes: &str| {
            // The predicates are weighed on the run's code, with each comment blank.
            let run = rust_views(attributes, &Text::default(), true).ok()?;
            if unbuilt(run.masked()) {
                return Some(false);
            }
            let held = attributes_hold(self.krate, run.code(), arch);
            held.map_err(|fault| refused = Some(fault)).ok()
        };
        let declared = &mut self.declared.borrow_mut();
        let walked = gated_listing_walk(first, names, declared, &mut gate);
        if let Some(fault) = refused {
            // The walk names the file that holds the declaration its gate refused.
            let Err(error) = &walked else {
                return Err(fault);
            };
            return Err(filed(&fault, error.path()));
        }
        let (texts, rejected) = walked?;
        let path = Text::from(names.join("::"));
        let mut scopes = Vec::with_capacity(texts.len());
        for (text, file) in &texts {
            scopes.push((rust_views(text, &path, false)?, file));
        }
        // One build holds one module of a name: each scope the walk reaches behind its gates
        // is one instance, and two instances of one text are still two.
        let read = match scopes.as_slice() {
            [(views, file)] => {
                let scope = ScopeViews::new(views.code(), views.masked(), file);
                Ok(Some(Rc::new(scope)))
            }
            [] if rejected > 0 => Ok(None),
            _ => Err(Fault::new(
                NO_SCOPE,
                format!(
                    "the module path {} resolves to {} module scopes",
                    python::repr_3_9(&Value::String(path)),
                    texts.len()
                ),
            )),
        };
        self.scopes.borrow_mut().insert(key, read.clone());
        read
    }

    /// Returns whether the lane's test build on a host of `arch` compiles the `fn` that the test
    /// id `test` names, or with `module` the module that the path names: every `cfg` on the way
    /// holds there. The way is the inner attributes of each scope from the root down and the
    /// attribute lines of one declaration of each name, so a name declared twice counts where
    /// either declaration's attributes hold. A declaration stands directly in its scope and
    /// outside every brace block. The function a test id names counts where one and the same
    /// declaration holds on `arch` and carries the attribute `#[test]`, whole and direct: a
    /// function with no such attribute is no test, and the attribute on another declaration
    /// of the name, one that does not hold on `arch`, marks none that does.
    ///
    /// # Errors
    ///
    /// The walk propagates the first fault from [`LaneRoot::scope_views`] or
    /// [`attributes_hold`]. The fault of [`attributes_hold`] for the attribute lines of a
    /// declaration carries the path of the file that holds the declaration ahead of its
    /// reason, as the walk's does: the file of the declaring scope, and for a declaration of
    /// the root inside the text of a sibling file the root includes, that sibling file.
    /// A [`no_scope`] fault with
    /// `<path, or "the crate root"> declares no <kind> <name> for <id>` for a name its scope does
    /// not declare. An [`unweighed`] fault with
    /// `<path, or "the crate root"> declares the <kind> <name> for <id> <clause>` for a
    /// declaration of the name that the reader does not own whole, by the four clauses of
    /// [`Unowned`]: one behind an attribute on a line that is no line of its run of
    /// attributes, a function whose body opens with an inner attribute, one behind a
    /// qualifier or other code, and one in the input of a macro. No other declaration of the
    /// name answers in its place.
    pub fn lane_compiles(&self, test: &str, arch: Arch, module: bool) -> Result<bool, Fault> {
        let names: Vec<&str> = test.split("::").collect();
        for depth in 0..names.len() + usize::from(module) {
            let Some(scope) = self.scope_views(&names[..depth], arch)? else {
                return Ok(false);
            };
            let Some(&name) = names.get(depth) else {
                break;
            };
            let (kind, word) = if module || depth + 1 < names.len() {
                (Kind::Mod, "mod")
            } else {
                (Kind::Fn, "fn")
            };
            let declared = scope.declared(kind, name).map_err(|unowned| {
                let path = names[..depth].join("::");
                let place = if path.is_empty() {
                    "the crate root"
                } else {
                    &path
                };
                let clause = unowned.clause();
                Fault::new(
                    UNWEIGHED,
                    format!("{place} declares the {word} {name} for {test} {clause}"),
                )
            })?;
            if declared.is_empty() {
                let path = names[..depth].join("::");
                let place = if path.is_empty() {
                    "the crate root"
                } else {
                    &path
                };
                return Err(Fault::new(
                    NO_SCOPE,
                    format!("{place} declares no {word} {name} for {test}"),
                ));
            }
            let mut any = false;
            for (at, attributes, test, unbuilt) in declared {
                let held = !unbuilt
                    && attributes_hold(self.krate, attributes, arch).map_err(|fault| {
                        // In the root, a sibling's text stands in the place of its include.
                        let sibling = Root::sibling(self.inserted, at).filter(|_| depth == 0);
                        filed(&fault, sibling.unwrap_or(&scope.file))
                    })?;
                any = held && (kind == Kind::Mod || test) || any;
            }
            if !any {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// The id of the first test the lane's test build on a host of `arch` compiles at or below
    /// `module`, or `None` if the search finds none. The search visits scopes breadth first from
    /// `module`: a scope's own tests are tried ahead of every module it declares, and the
    /// modules of one scope are read in the order it declares them, ahead of the modules
    /// that they declare. Within a scope the names are taken in the order of their first
    /// item in its source: a `mod` joins the scopes to read, and a `fn` is a candidate where one of its
    /// items, outside every delimiter group and under no unbuilt attribute, carries the whole
    /// `#[test]` as a direct attribute. The witness is the first candidate in that order that
    /// `lane_compiles` answers for: the search skips a candidate when `lane_compiles`
    /// returns an [`unweighed`] fault. It skips a path whose scope read returns a
    /// [`no_scope`] or an [`unweighed`] fault, and a path whose scope the build leaves out:
    /// such a path gives no candidate and no further path. The search examines function
    /// declarations in the unexpanded source.
    ///
    /// # Errors
    ///
    /// Every other fault of a scope read ends the search: a module file that the walk fails
    /// to read, a path of 128 names or more and a block comment that never closes. The search
    /// also returns a fault
    /// where a scope declares the module that would be path number [`WITNESS_SCOPES`] + 1 of
    /// the search, counting `module` first: a path is charged where it is enqueued, ahead of
    /// any test of the scope that declares it. It returns a fault as well where the bytes
    /// of the paths it has enqueued and of the code of the scope views it has kept pass
    /// [`WITNESS_BYTES`]: a path is charged ahead of its push and a view where the search
    /// takes it, ahead of every path and candidate of its scope, so a witness that stands
    /// in a scope inside the budget is given. The search
    /// propagates a [`no_scope`] fault when `lane_compiles` returns it for a candidate.
    pub fn lane_witness(&self, module: &str, arch: Arch) -> Result<Option<String>, Fault> {
        self.witness_within(module, arch, WITNESS_SCOPES)
    }

    /// How many scope lookups this root holds an answer for: the cases count them.
    #[cfg(test)]
    pub(super) fn lookups(&self) -> usize {
        self.scopes.borrow().len()
    }

    /// [`LaneRoot::lane_witness`] with `scopes` as its bound on the paths it enqueues.
    pub(super) fn witness_within(
        &self,
        module: &str,
        arch: Arch,
        scopes: usize,
    ) -> Result<Option<String>, Fault> {
        self.witness_bounded(module, arch, scopes, WITNESS_BYTES)
    }

    /// [`LaneRoot::lane_witness`] with `scopes` as its bound on the paths it enqueues and
    /// `bytes` as its budget for those paths and the scope views it keeps.
    pub(super) fn witness_bounded(
        &self,
        module: &str,
        arch: Arch,
        scopes: usize,
        bytes: usize,
    ) -> Result<Option<String>, Fault> {
        let over = || {
            Fault::new(
                "Crash",
                format!("the module {module} holds more than {scopes} module scopes"),
            )
        };
        if scopes == 0 {
            return Err(over());
        }
        // The bytes the search holds: each path it has enqueued and each view it has kept.
        let mut held = 0_usize;
        let mut charge = |more: usize| {
            held = held.saturating_add(more);
            if held <= bytes {
                return Ok(());
            }
            let words = format!(
                "the search below the module {module} holds more than {bytes} bytes of module \
                 paths and scope views"
            );
            Err(Fault::new("Crash", words))
        };
        charge(module.len())?;
        let mut pending = vec![module.to_owned()];
        let mut next = 0;
        while let Some(path) = pending.get(next).cloned() {
            next += 1;
            let names: Vec<&str> = path.split("::").collect();
            let scope = match self.scope_views(&names, arch) {
                Err(fault) if no_scope(&fault) || unweighed(&fault) => continue,
                read => read?,
            };
            let Some(scope) = scope else {
                continue;
            };
            // The view is charged where the search takes it, ahead of what its scope adds.
            charge(scope.code.len())?;
            for (kind, name, found) in scope.items.listed_index() {
                let test = format!("{path}::{name}");
                if kind == Kind::Mod {
                    let mut items = found.iter();
                    let child =
                        |item: &&Item| scope.outside_groups(item.span().start) && !item.unbuilt();
                    if !items.any(child) {
                        continue;
                    }
                    // The path is charged ahead of the push, so the frontier stays in the bound.
                    if pending.len() >= scopes {
                        return Err(over());
                    }
                    charge(test.len())?;
                    pending.push(test);
                    continue;
                }
                let candidate = found.iter().any(|item| {
                    scope.outside_groups(item.span().start)
                        && !item.unbuilt()
                        && marked(&scope.items.masked()[item.attributes()])
                });
                if !candidate {
                    continue;
                }
                match self.lane_compiles(&test, arch, false) {
                    Ok(true) => return Ok(Some(test)),
                    Ok(false) => {}
                    Err(fault) if unweighed(&fault) => {}
                    Err(fault) => return Err(fault),
                }
            }
        }
        Ok(None)
    }

    /// The lane lists these runnable names for `arch`: each test in `tests` that the build
    /// compiles, then each witness found for `modules`, then the witness of each module of
    /// `unbuilt`, the modules declared unbuilt for `arch`, that the build compiles all the same.
    /// Each name stands once, in that order.
    ///
    /// # Errors
    ///
    /// The faults of [`LaneRoot::lane_compiles`] and [`LaneRoot::lane_witness`], and an
    /// [`unweighed`] fault for a module of `unbuilt` that the build compiles and that the reader
    /// finds no runnable witness for.
    pub fn lane_listing(
        &self,
        tests: &[&str],
        modules: &[&str],
        unbuilt: &[&str],
        arch: Arch,
    ) -> Result<Vec<String>, Fault> {
        let mut names = self.lane_ignores(tests, arch)?;
        for module in modules {
            names.extend(self.lane_witness(module, arch)?);
        }
        for module in unbuilt {
            if !self.lane_compiles(module, arch, true)? {
                continue;
            }
            let witness = self.lane_witness(module, arch)?.ok_or_else(|| {
                Fault::new(
                    UNWEIGHED,
                    format!(
                        "the build for {} compiles the module {module}, declared unbuilt for it, and the reader finds no test under it: gate the module, since a test a macro declares is not read",
                        arch.name()
                    ),
                )
            })?;
            names.push(witness);
        }
        let mut seen = HashSet::new();
        names.retain(|name| seen.insert(name.clone()));
        Ok(names)
    }

    /// The tests of `ignored` that the lane's test build on a host of `arch` compiles, in their
    /// order.
    ///
    /// # Errors
    ///
    /// The faults of [`LaneRoot::lane_compiles`].
    pub fn lane_ignores(&self, ignored: &[&str], arch: Arch) -> Result<Vec<String>, Fault> {
        let mut names = Vec::new();
        for &name in ignored {
            if self.lane_compiles(name, arch, false)? {
                names.push(name.to_owned());
            }
        }
        Ok(names)
    }
}
