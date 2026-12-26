//! Each command that a failover runbook names stands in its program's source.
//!
//! A runbook under `docs/runbooks/failover/` names a command where a code span, or a line of a fenced block,
//! starts with the name of a program of this repository and a text in a command word's place: any second
//! text that is no option, no parameter in braces or angle brackets, no variable and no path with a slash or
//! a dot. A command word is a word of lower-case letters, digits and hyphens that opens with a letter, so a
//! misspelled word is a command no program lists. The rule reads the text alone: a first argument that is a
//! bare name, as a relative path of one such component, reads as a command word, so a runbook writes such a
//! path with `./`.
//! A program is a binary root of a crate under `crates/`: `src/bin/NAME.rs`, `src/bin/NAME/main.rs`, or
//! `src/main.rs` under each name its manifest builds it by. The rule reads a manifest as Cargo reads one of
//! edition 2018 or later, where a `[[bin]]` table turns no discovery of the roots under `src/` off: the
//! checkout case refuses, by its path, a manifest under `crates/` that names an earlier edition or none. The words a program's source lists are the texts
//! of the arms on `Some(..)` of that root file, the form in which a program matches on its first argument: a
//! match arm whose pattern is `Some` of one text or of several joined by `|`, bound to a name or not, in any
//! match of the file, one nested in an arm's body among them. A
//! program that takes its words elsewhere lists none, so a runbook that names one of them is refused until
//! the root lists it or [`ELSEWHERE`] names the functions of the crate's library that take them; the refusal
//! names each file it read. The words of a program that [`ELSEWHERE`] names are the texts of those functions'
//! match arms on a text: an arm whose pattern is one text, several joined by `|`, or a tuple that opens
//! with a text, outside every closure. For a function that gives a value's word they are the texts its arms give.
//!
//! [`read`] returns the commands of one runbook and one line for each whose word its program does not
//! list, named by the runbook, its step and its line. One case applies it to the checkout's runbooks, and
//! the control applies it to a fixture runbook that names an absent word.

#![cfg(target_os = "linux")]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::ErrorKind;
use std::ops::Range;
use std::path::{Path, PathBuf};

use kestrike_tools::readiness::{Block, RUNBOOKS, blocked, spans};
use syn::visit::{self, Visit};
use syn::{Arm, Expr, ExprClosure, ExprLit, ImplItemFn, ItemFn, ItemImpl, Lit, Pat, Type};
use toml::de::{DeTable, DeValue};

fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The names of the entries of `dir`, in order; none where no directory stands at `dir`. A directory that
/// stands and cannot be listed fails the case by its path, so no program of it goes unread.
fn entries(dir: &Path) -> Vec<String> {
    let listed = match fs::read_dir(dir) {
        Ok(listed) => listed,
        Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            return Vec::new();
        }
        Err(error) => panic!("{} is listed: {error}", dir.display()),
    };
    let mut names: Vec<String> = listed
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

fn is_word(text: &str) -> bool {
    text.starts_with(|first: char| first.is_ascii_lowercase())
        && text
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// The names under which Cargo builds the `src/main.rs` of the crate with `manifest`: the `name` of each
/// `[[bin]]` table whose `path` is `src/main.rs`, or that gives no `path` and bears the package's name; and
/// the package's name, unless the package sets `autobins` false or a `[[bin]]` table takes that name or that
/// path. A `[[bin]]` table of another name with no `path` names a root under `src/bin/`.
fn main_names(manifest: &str) -> Vec<String> {
    fn member<'a>(table: &DeValue<'a>, key: &str) -> Option<DeValue<'a>> {
        match table {
            DeValue::Table(table) => table.get(key).map(|value| value.get_ref().clone()),
            _ => None,
        }
    }
    fn text(table: &DeValue, key: &str) -> Option<String> {
        match member(table, key) {
            Some(DeValue::String(text)) => Some(text.to_string()),
            _ => None,
        }
    }
    let document = DeTable::parse(manifest).expect("the manifest parses");
    let top = DeValue::Table(document.get_ref().clone());
    let package = member(&top, "package");
    let name = package.as_ref().and_then(|package| text(package, "name"));
    let bins: Vec<(Option<String>, Option<String>)> = match member(&top, "bin") {
        Some(DeValue::Array(bins)) => bins
            .iter()
            .map(|bin| (text(bin.get_ref(), "name"), text(bin.get_ref(), "path")))
            .collect(),
        _ => Vec::new(),
    };
    let main = |path: &Option<String>| path.as_deref() == Some("src/main.rs");
    let named = |(bin, path): &(Option<String>, Option<String>)| {
        bin.clone()
            .filter(|bin| main(path) || (path.is_none() && Some(bin) == name.as_ref()))
    };
    let mut names: Vec<String> = bins.iter().filter_map(named).collect();
    let automatic = !matches!(
        package
            .as_ref()
            .and_then(|package| member(package, "autobins")),
        Some(DeValue::Boolean(false))
    );
    let taken = bins.iter().any(|(bin, path)| *bin == name || main(path));
    if automatic && !taken {
        names.extend(name);
    }
    names
}

/// The edition that the package of `manifest` names by a text of its own, or none: a manifest that takes its
/// edition from the workspace names none here.
fn edition(manifest: &str) -> Option<String> {
    let document = DeTable::parse(manifest).expect("the manifest parses");
    let DeValue::Table(package) = document.get_ref().get("package")?.get_ref() else {
        return None;
    };
    match package.get("edition")?.get_ref() {
        DeValue::String(text) => Some(text.to_string()),
        _ => None,
    }
}

/// Why the rule does not read `manifest`, or none where it does: [`main_names`] and the roots under `src/bin/`
/// are read as Cargo reads a manifest of edition 2018 or later. Under edition 2015, which is also the edition
/// of a manifest that names none, a `[[bin]]` table turns the discovery of those roots off.
fn unread_edition(manifest: &str) -> Option<String> {
    let named = edition(manifest);
    let year = named.as_deref().and_then(|text| text.parse::<u32>().ok());
    match (named, year) {
        (_, Some(year)) if year >= 2018 => None,
        (Some(named), _) => Some(format!(
            "names edition {named:?}, and the rule reads a manifest of edition 2018 or later"
        )),
        (None, _) => Some(
            "names no edition, and the rule reads a manifest of edition 2018 or later".to_owned(),
        ),
    }
}

/// A program of the tree: each source that lists its command words, by its path from the top, with the form
/// of arm that lists a word there, as a refusal names both, and the words those sources list.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Program {
    places: Vec<(String, String)>,
    words: BTreeSet<String>,
}

/// The form of arm that lists a word in a root source.
const ON_SOME: &str = "arm on `Some(..)`";

/// The side of a match arm that holds a word.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    /// The arm's pattern, in a function that takes a word.
    Pattern,
    /// The arm's value, in a function that gives the word of a value.
    Value,
}

/// A function that lists command words: the path of its source file from the top, its name, with the type
/// ahead of it for a method, and the side of its arms that holds them.
type Place = (&'static str, &'static str, Side);

/// The programs whose root source hands the command line to the crate's library: the program's name and each
/// function there that lists its command words. [`programs`] refuses an entry by its name where a file is not
/// read or a function of that name lists no command word there, so a function that is renamed or gone fails
/// the checkout case. The parser of `kestrike-client` holds its first word to the word of each `Kind`, then to
/// the words `Ask::known` takes, then to its own arms.
const ELSEWHERE: &[(&str, &[Place])] = &[(
    "kestrike-client",
    &[
        (
            "crates/kestrike/src/native/hosted.rs",
            "parse",
            Side::Pattern,
        ),
        (
            "crates/kestrike/src/native/hosted.rs",
            "Kind::word",
            Side::Value,
        ),
        (
            "crates/kestrike/src/native/hosted/words.rs",
            "Ask::known",
            Side::Pattern,
        ),
    ],
)];

/// The command words of the match arms a source file holds.
#[derive(Default)]
struct Arms(BTreeSet<String>);

impl Arms {
    /// Takes each command word `pattern` holds as a text: the text itself, the pattern a name is bound to,
    /// the pattern inside parentheses and each side of a `|`. A pattern of another form holds none.
    fn texts(&mut self, pattern: &Pat) {
        match pattern {
            Pat::Lit(ExprLit {
                lit: Lit::Str(text),
                ..
            }) => self
                .0
                .extend(Some(text.value()).filter(|text| is_word(text))),
            Pat::Ident(bound) => {
                if let Some((_, inner)) = &bound.subpat {
                    self.texts(inner);
                }
            }
            Pat::Paren(inner) => self.texts(&inner.pat),
            Pat::Or(sides) => sides.cases.iter().for_each(|side| self.texts(side)),
            _ => {}
        }
    }
}

impl<'ast> Visit<'ast> for Arms {
    /// Takes the texts of an arm on `Some(..)`, and of each side of an arm that joins several by `|`.
    fn visit_arm(&mut self, arm: &'ast Arm) {
        let sides = match &arm.pat {
            Pat::Or(sides) => sides.cases.iter().collect(),
            one => vec![one],
        };
        for side in sides {
            if let Pat::TupleStruct(some) = side
                && some.path.is_ident("Some")
            {
                some.elems.iter().for_each(|inner| self.texts(inner));
            }
        }
        visit::visit_arm(self, arm);
    }
}

/// The command words `source` lists: each text that is a command word in the pattern of a match arm on
/// `Some(..)`, with a guard or without. A `Some` of an expression, of a comment or of a macro's tokens lists
/// none, and neither does a text inside a further pattern, as one `Some` inside another. The error is the
/// parser's, for a text that is no Rust source file.
fn listed(source: &str) -> syn::Result<BTreeSet<String>> {
    let mut arms = Arms::default();
    arms.visit_file(&syn::parse_file(source)?);
    Ok(arms.0)
}

/// The command words on one side of the match arms in the functions named `function` of a source file: a free
/// function by its name alone, and a method by its type, `::` and its name.
struct Texts<'a> {
    function: &'a str,
    side: Side,
    /// The type of the `impl` block the visit stands in, where that type is one name.
    owner: Option<String>,
    /// Whether the visit stands inside such a function.
    inside: bool,
    words: BTreeSet<String>,
}

impl<'ast> Visit<'ast> for Texts<'_> {
    fn visit_item_fn(&mut self, item: &'ast ItemFn) {
        let outer = self.inside;
        self.inside = item.sig.ident == self.function;
        visit::visit_item_fn(self, item);
        self.inside = outer;
    }

    fn visit_item_impl(&mut self, item: &'ast ItemImpl) {
        let named = match &*item.self_ty {
            Type::Path(path) => path.path.get_ident().map(ToString::to_string),
            _ => None,
        };
        let outer = std::mem::replace(&mut self.owner, named);
        visit::visit_item_impl(self, item);
        self.owner = outer;
    }

    fn visit_impl_item_fn(&mut self, item: &'ast ImplItemFn) {
        let owner = self.owner.as_ref();
        let named = owner.map(|owner| format!("{owner}::{}", item.sig.ident));
        let outer = std::mem::replace(&mut self.inside, named.as_deref() == Some(self.function));
        visit::visit_impl_item_fn(self, item);
        self.inside = outer;
    }

    /// A closure's match is on a value of the closure's own, so its arms list no word.
    fn visit_expr_closure(&mut self, _: &'ast ExprClosure) {}

    /// Takes the text of an arm on a text and of an arm on a tuple that opens with one, and of each side of
    /// an arm that joins several by `|`. On the side of the values it takes the text that is an arm's whole
    /// value.
    fn visit_arm(&mut self, arm: &'ast Arm) {
        let sides = match &arm.pat {
            _ if self.side == Side::Value => Vec::new(),
            Pat::Or(sides) => sides.cases.iter().collect(),
            one => vec![one],
        };
        if let Expr::Lit(ExprLit {
            lit: Lit::Str(text),
            ..
        }) = &*arm.body
            && self.inside
            && self.side == Side::Value
        {
            self.words
                .extend(Some(text.value()).filter(|text| is_word(text)));
        }
        for side in sides {
            let first = match side {
                Pat::Tuple(tuple) => tuple.elems.first(),
                one => Some(one),
            };
            if let Some(Pat::Lit(ExprLit {
                lit: Lit::Str(text),
                ..
            })) = first
                && self.inside
            {
                self.words
                    .extend(Some(text.value()).filter(|text| is_word(text)));
            }
        }
        visit::visit_arm(self, arm);
    }
}

/// The command words that the functions named `function` of `source` list: each text that is a command
/// word and is the pattern of a match arm, a side of one that joins several by `|`, or the first member of an
/// arm's tuple, in a function of that name and outside every closure; under [`Side::Value`], each such text
/// that is an arm's whole value. A name alone is a free function's, and a method of that name lists none; a
/// method's name stands behind its type and `::`.
/// The error is the parser's, for a text that is no Rust source file.
fn listed_in(source: &str, function: &str, side: Side) -> syn::Result<BTreeSet<String>> {
    let mut texts = Texts {
        function,
        side,
        owner: None,
        inside: false,
        words: BTreeSet::new(),
    };
    texts.visit_file(&syn::parse_file(source)?);
    Ok(texts.words)
}

/// The form of arm that lists a word in `function`, as a refusal names it.
fn arms(function: &str, side: Side) -> String {
    match side {
        Side::Pattern => format!("arm on a text in `fn {function}`"),
        Side::Value => format!("arm that gives a text in `fn {function}`"),
    }
}

/// What a refusal says behind "names a word that": each place of `places` with the form of arm that would list
/// `word` there.
fn unlisted_in(places: &[(String, String)], word: &str) -> String {
    let clause = |(source, arms): &(String, String)| {
        format!("{source} does not list: no {arms} of that file holds \"{word}\"")
    };
    let clauses: Vec<String> = places.iter().map(clause).collect();
    clauses.join("; that ")
}

/// The programs of the tree under `top`, by name. A manifest of a crate under `crates/` that
/// [`unread_edition`] refuses fails the caller by its path.
fn programs(top: &Path) -> BTreeMap<String, Program> {
    let mut roots = BTreeMap::new();
    for krate in entries(&top.join("crates")) {
        let dir = format!("crates/{krate}");
        if let Ok(manifest) = fs::read_to_string(top.join(&dir).join("Cargo.toml"))
            && let Some(refusal) = unread_edition(&manifest)
        {
            panic!("{dir}/Cargo.toml {refusal}");
        }
        for entry in entries(&top.join(&dir).join("src/bin")) {
            let nested = format!("{dir}/src/bin/{entry}/main.rs");
            if let Some(name) = entry.strip_suffix(".rs") {
                roots.insert(name.to_owned(), format!("{dir}/src/bin/{entry}"));
            } else if top.join(&nested).is_file() {
                roots.insert(entry, nested);
            }
        }
        if top.join(&dir).join("src/main.rs").is_file() {
            let manifest = fs::read_to_string(top.join(&dir).join("Cargo.toml")).unwrap();
            for name in main_names(&manifest) {
                roots.insert(name, format!("{dir}/src/main.rs"));
            }
        }
    }
    let program = |(name, root): (String, String)| {
        let text = |path: &str| fs::read_to_string(top.join(path)).unwrap();
        let parsed = |path: &str, words: syn::Result<BTreeSet<String>>| {
            words.unwrap_or_else(|error| panic!("{path} parses as a Rust source file: {error}"))
        };
        let words = parsed(&root, listed(&text(&root)));
        let elsewhere = ELSEWHERE.iter().find(|(program, ..)| *program == name);
        let program = match elsewhere {
            Some((_, functions)) => {
                assert_eq!(
                    words,
                    BTreeSet::new(),
                    "premise: {root} lists no word, so {name} takes its words elsewhere"
                );
                let mut program = Program {
                    places: Vec::new(),
                    words,
                };
                for (source, function, side) in *functions {
                    let module = fs::read_to_string(top.join(source)).unwrap_or_else(|error| {
                        panic!(
                            "ELSEWHERE names {source} for {name}, and that file is not read: {error}"
                        )
                    });
                    let words = parsed(source, listed_in(&module, function, *side));
                    assert!(
                        !words.is_empty(),
                        "ELSEWHERE names `fn {function}` of {source} for {name}, and no function of that name lists a command word there"
                    );
                    program.words.extend(words);
                    program
                        .places
                        .push(((*source).to_owned(), arms(function, *side)));
                }
                program
            }
            None => Program {
                places: vec![(root, ON_SOME.to_owned())],
                words,
            },
        };
        (name, program)
    };
    roots.into_iter().map(program).collect()
}

/// What [`read`] finds in one runbook.
#[derive(Debug, Default, PartialEq, Eq)]
struct Read {
    /// Each command the runbook names, as its program and its word, in the runbook's order.
    commands: Vec<(String, String)>,
    /// One line for each command whose word its program's source does not list.
    unlisted: Vec<String>,
}

/// Whether `word`, the text behind a program's name, stands in a command word's place: it is no option, no
/// parameter in braces or in angle brackets, no variable and no path with a slash or a dot.
fn in_a_word_s_place(word: &str) -> bool {
    !word.starts_with(['-', '{', '<', '$']) && !word.contains(['/', '.'])
}

fn candidate(rest: &str) -> Option<&str> {
    let written = rest.split_whitespace().next()?;
    let Some(quote) = written
        .chars()
        .next()
        .filter(|first| ['\'', '"'].contains(first))
    else {
        return in_a_word_s_place(written).then_some(written);
    };
    match rest[quote.len_utf8()..].split_once(quote) {
        Some((held, joined)) if !joined.starts_with(|next: char| !next.is_whitespace()) => {
            is_word(held).then_some(held)
        }
        _ => Some(written),
    }
}

/// Reads the runbook `name`, whose text is `text`, against `programs`. A command stands in a code span of a
/// line outside every block, or is a line of a fenced block; its step is the last `### Step` heading above it,
/// which a heading of that level or above ends and a deeper one keeps. A text in a command word's place that
/// is no command word, as a misspelled one, is a command whose word no program lists.
fn read(name: &str, text: &str, programs: &BTreeMap<String, Program>) -> Read {
    let mut found = Read::default();
    let mut step = None;
    for (index, line, block) in blocked(text) {
        let texts: Vec<&str> = match block {
            Some(Block::Comment) => continue,
            Some(Block::Fence) => vec![line],
            None => {
                if line.starts_with('#') && !line.starts_with("####") {
                    let heading = line.strip_prefix("### Step ");
                    step = heading.and_then(|rest| Some(rest.split_once(':')?.0.to_owned()));
                }
                let inner = |span: Range<usize>| line[span].trim_matches('`');
                spans(line).into_iter().map(inner).collect()
            }
        };
        for command in texts {
            let command = command.trim_start();
            let (name_of, rest) = command
                .split_once(char::is_whitespace)
                .unwrap_or((command, ""));
            let rest = rest.trim_start();
            let Some((program, word)) = programs.get(name_of).zip(candidate(rest)) else {
                continue;
            };
            found.commands.push((name_of.to_owned(), word.to_owned()));
            if !program.words.contains(word) {
                let place = step
                    .as_ref()
                    .map_or_else(String::new, |step| format!(" step {step},"));
                found.unlisted.push(format!(
                    "{name}{place} line {}: `{name_of} {word}` names a word that {}",
                    index + 1,
                    unlisted_in(&program.places, word),
                ));
            }
        }
    }
    found
}

fn owned(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    let both = |(a, b): &(&str, &str)| ((*a).to_owned(), (*b).to_owned());
    pairs.iter().map(both).collect()
}

/// The programs of a fixture: the image inspector, with `words` as the words its source lists, and the
/// campaign launcher, whose source lists `sweep-status`.
fn fixture_programs(words: &[&str]) -> BTreeMap<String, Program> {
    let program = |source: &str, words: &[&str]| Program {
        places: vec![(source.to_owned(), ON_SOME.to_owned())],
        words: words.iter().map(|word| (*word).to_owned()).collect(),
    };
    BTreeMap::from([
        (
            "kestrike-inspect".to_owned(),
            program("crates/kestrike/src/bin/kestrike-inspect.rs", words),
        ),
        (
            "campaign".to_owned(),
            program("crates/campaign-supervisor/src/main.rs", &["sweep-status"]),
        ),
    ])
}

/// Every command a committed failover runbook names is a word its program's source lists. The premises
/// show that the reader finds the tree's programs, that it reads the two runbooks that name the clock
/// probe, and that a runbook names a command of each program [`ELSEWHERE`] places, so a pass does not
/// stand on no command read and no entry of that list goes unread. The rule assumes edition 2018 or later:
/// [`programs`] fails the case, with the manifest named, on a manifest under `crates/` that names an earlier
/// edition or none.
#[test]
fn every_command_word_of_a_failover_runbook_stands_in_its_program_s_source() {
    let top = top();
    let programs = programs(&top);
    for program in [
        "kestrike-inspect",
        "kestrike-bind",
        "kestrike-client",
        "kestrike-owner",
        "kestrike-reconciler",
        "campaign",
    ] {
        assert!(
            programs.contains_key(program),
            "premise: {program} is a program of the tree"
        );
    }
    let (mut commands, mut unlisted) = (Vec::new(), Vec::new());
    for name in entries(&top.join(RUNBOOKS)) {
        if name.ends_with(".md") {
            let text = fs::read_to_string(top.join(RUNBOOKS).join(&name)).unwrap();
            let found = read(&name, &text, &programs);
            let named = found.commands.into_iter();
            commands.extend(named.map(|command| (name.clone(), command)));
            unlisted.extend(found.unlisted);
        }
    }
    assert_eq!(
        unlisted,
        Vec::<String>::new(),
        "a runbook names a command that is not there"
    );
    let probe = owned(&[("kestrike-inspect", "clock-probe")]).remove(0);
    for runbook in ["RB-activation.md", "RB-route-recovery.md"] {
        assert!(
            commands.contains(&(runbook.to_owned(), probe.clone())),
            "premise: {runbook} names the clock probe: {commands:?}"
        );
    }
    for (program, functions) in ELSEWHERE {
        assert!(
            commands.iter().any(|(_, (name, _))| name == program),
            "premise: a runbook names a command of {program}, whose words stand elsewhere: {commands:?}"
        );
        let places: Vec<(String, String)> = functions
            .iter()
            .map(|(source, function, side)| ((*source).to_owned(), arms(function, *side)))
            .collect();
        // The program is held to those sources: a misspelled word behind its name is refused by each.
        let misspelled = read("RB-fixture.md", &format!("`{program} chek`\n"), &programs);
        assert_eq!(
            misspelled.unlisted,
            [format!(
                "RB-fixture.md line 1: `{program} chek` names a word that {}",
                unlisted_in(&places, "chek")
            )]
        );
    }
}

/// A runbook of three steps. Step 1 names the listed word, and the inspector behind each text that stands in
/// no command word's place: an option, a parameter in braces and one in angle brackets, a variable, a path
/// with a slash and a file name with a dot.
/// Step 2 names an absent word and two misspelled ones in code spans and an absent word in a fenced block
/// under a subheading of the step, beside a command of a program that is none of this repository's. Step 3
/// names, for the inspector, a word that the campaign launcher lists and the inspector does not. Behind a
/// heading above the steps' level, which ends the last step, the runbook names an absent word once more.
const FIXTURE: &str = r"# RB-fixture

### Step 1: Read

- **Action:** run `kestrike-inspect clock-probe --wait-ms 0`, then `kestrike-inspect --image {image}`, `kestrike-inspect {image}`, `kestrike-inspect <image>`, `kestrike-inspect $IMAGE`, `kestrike-inspect images/golden`, `kestrike-inspect 'image#<n>'` or `kestrike-inspect image.img`.

### Step 2: Read again

- **Action:** run `kestrike-inspect clock-prob --wait-ms 0`, `kestrike-inspect clock_probe`, `kestrike-inspect Clock-probe` or `kestrike-inspect 'clock-prob'`, or `journalctl -u kestrike-inspect status`:

#### In a shell

```sh
kestrike-inspect image-scan {image}
```

### Step 3: Read by another program's word

- **Action:** run `kestrike-inspect sweep-status`, a word that `campaign sweep-status` takes.

## After the steps

The record names `kestrike-inspect image-scan` as the command that ran.
";

/// Control: a fixture runbook that names absent words is refused by the step and the line of each, a
/// misspelled word among them, a word under a subheading of its step, and a word that another program lists:
/// a command is held to the words of the program it names. A word behind a heading that ends the last step
/// is refused by its line alone. The same runbook passes once the inspector lists each word.
#[test]
fn a_fixture_runbook_that_names_an_absent_word_is_refused_by_its_step() {
    let found = read(
        "RB-fixture.md",
        FIXTURE,
        &fixture_programs(&["clock-probe"]),
    );
    let names = [
        ("kestrike-inspect", "clock-probe"),
        ("kestrike-inspect", "clock-prob"),
        ("kestrike-inspect", "clock_probe"),
        ("kestrike-inspect", "Clock-probe"),
        ("kestrike-inspect", "clock-prob"),
        ("kestrike-inspect", "image-scan"),
        ("kestrike-inspect", "sweep-status"),
        ("campaign", "sweep-status"),
        ("kestrike-inspect", "image-scan"),
    ];
    assert_eq!(found.commands, owned(&names));
    let refusal = |place: &str, line: usize, word: &str| {
        format!(
            "RB-fixture.md{place} line {line}: `kestrike-inspect {word}` names a word that crates/kestrike/src/bin/kestrike-inspect.rs does not list: no arm on `Some(..)` of that file holds \"{word}\""
        )
    };
    assert_eq!(
        found.unlisted,
        [
            refusal(" step 2,", 9, "clock-prob"),
            refusal(" step 2,", 9, "clock_probe"),
            refusal(" step 2,", 9, "Clock-probe"),
            refusal(" step 2,", 9, "clock-prob"),
            refusal(" step 2,", 14, "image-scan"),
            refusal(" step 3,", 19, "sweep-status"),
            refusal("", 23, "image-scan"),
        ]
    );
    let all = fixture_programs(&names.map(|(_, word)| word));
    assert_eq!(
        read("RB-fixture.md", FIXTURE, &all),
        Read {
            commands: owned(&names),
            unlisted: Vec::new(),
        }
    );
}

#[test]
fn a_quoted_text_is_read_to_the_quote_that_closes_it() {
    let programs = fixture_programs(&["clock-probe"]);
    let inspector = "crates/kestrike/src/bin/kestrike-inspect.rs";
    let cases: [(&str, Option<(&str, bool)>); 8] = [
        ("'clock-probe' --wait-ms 0", Some(("clock-probe", true))),
        ("\"clock-probe\"", Some(("clock-probe", true))),
        ("'clock-prob'", Some(("clock-prob", false))),
        ("'image#<n>'", None),
        ("'image of host <n>'", None),
        ("\"$IMAGE\"", None),
        ("'image#7 --wait-ms 0", Some(("'image#7", false))),
        ("'clock'-prob", Some(("'clock'-prob", false))),
    ];
    for (behind, named) in cases {
        let found = read(
            "RB-fixture.md",
            &format!("`kestrike-inspect {behind}`\n"),
            &programs,
        );
        let commands: Vec<_> = named
            .iter()
            .map(|&(word, _)| ("kestrike-inspect", word))
            .collect();
        let unlisted: Vec<String> = named
            .iter()
            .filter(|&&(_, listed)| !listed)
            .map(|&(word, _)| {
                format!(
                    "RB-fixture.md line 1: `kestrike-inspect {word}` names a word that {inspector} does not list: no arm on `Some(..)` of that file holds \"{word}\""
                )
            })
            .collect();
        assert_eq!(
            found,
            Read {
                commands: owned(&commands),
                unlisted,
            },
            "{behind}"
        );
    }
}

/// A root source whose match holds each form of arm on `Some(..)` that lists a word, and the places a text
/// stands in that list none.
const SOURCE: &str = r#"fn main() {
    match args.peek().and_then(|word| word.to_str()) {
        Some("clock-probe") => clock_probe::run(args),
        #[cfg(target_os = "linux")]
        Some(
            command @ ("admit" | "show"
            | "sweep-status"),
        ) => run(command),
        Some("sim") | Some("replay") => Exit::Sim(sim(&args[1..])),
        Some("guarded") if ready => 5,
        Some("Hardware") => 1,
        Some(Word { text: "braced" }) => 4,
        Some(Some("nested")) => 6,
        Ok("okay") => 8,
        Some(other) => wrap(Some(Some("inner")), Some("volume")),
        "retire" => show(
            Some("argument"),
            &args,
        ),
        None => {
            let serial = Some("serial"); // Some("comment") => 7,
            let depth = match serial {
                Some("deep") => 1,
                _ => 0,
            };
            matches!(serial, Some("macro"))
        }
    }
}
"#;

/// A source lists a word by an arm on `Some(..)` alone: of one text, of several joined by `|` inside the
/// parentheses and bound to a name, of several `Some` joined by `|`, with a guard, and in a match nested in
/// another arm's body. A text that is no
/// command word, a text inside a further pattern, an arm on another name than `Some`, a `Some` of an
/// expression, a comment and a macro's tokens list none, and a text that is no Rust source file is the
/// parser's error. A crate's `src/main.rs` is built under the name of a `[[bin]]` table that names that path, or
/// that bears the package's name and no path, and under the package's name unless the package turns its
/// automatic binaries off or a `[[bin]]` table takes that name or that path. Each manifest names the edition
/// of the tree's crates, under which that rule is Cargo's.
#[test]
fn a_source_lists_its_arms_and_a_manifest_names_its_main() {
    let expected: BTreeSet<String> = [
        "admit",
        "clock-probe",
        "deep",
        "guarded",
        "replay",
        "show",
        "sim",
        "sweep-status",
    ]
    .map(str::to_owned)
    .into();
    assert_eq!(listed(SOURCE).unwrap(), expected);
    assert!(listed("fn main( {").is_err());
    for (manifest, names) in [
        (
            "[package]\nname = \"source-anchors\"\nedition = \"2024\"\n",
            &["source-anchors"][..],
        ),
        (
            "[package]\nname = \"campaign-supervisor\"\nedition = \"2024\"\n\n[[bin]] # the launcher\nname = \"campaign\" # its name\npath = 'src/main.rs'\n",
            &["campaign"][..],
        ),
        (
            "[package]\nname = \"kestrike\"\nedition = \"2024\"\n\n[[bin]]\nname = \"kestrike-measure\"\npath = \"src/bin/kestrike-measure.rs\"\n",
            &["kestrike"][..],
        ),
        (
            "[package]\nname = \"tools\"\nedition = \"2024\"\n\n[[bin]]\nname = \"other\"\n\n[[bin]]\nname = \"tools\"\n",
            &["tools"][..],
        ),
        (
            "[package]\nname = \"library\"\nedition = \"2024\"\nautobins = false\n",
            &[][..],
        ),
    ] {
        assert_eq!(unread_edition(manifest), None, "{manifest}");
        assert_eq!(main_names(manifest), names, "{manifest}");
    }
}

/// Control: the rule reads a manifest that names edition 2018 or a later one, and refuses, with the edition it
/// read, one that names edition 2015, one that names none, one that takes its edition from the workspace and
/// one whose edition is no year. A `[[bin]]` table of a manifest of edition 2015 turns the discovery of the
/// roots under `src/` off, so the names [`main_names`] gives for it are not Cargo's.
#[test]
fn a_manifest_with_an_edition_before_2018_or_none_is_refused() {
    let manifest = |edition: &str| format!("[package]\nname = \"tools\"\n{edition}");
    for edition in ["2018", "2021", "2024"] {
        let named = manifest(&format!("edition = \"{edition}\"\n"));
        assert_eq!(unread_edition(&named), None, "{named}");
    }
    let later = "and the rule reads a manifest of edition 2018 or later";
    for (edition, refusal) in [
        ("edition = \"2015\"\n", "names edition \"2015\""),
        ("", "names no edition"),
        ("edition.workspace = true\n", "names no edition"),
        ("edition = \"next\"\n", "names edition \"next\""),
        (
            "\n[[bin]]\nname = \"other\"\nedition = \"2024\"\n",
            "names no edition",
        ),
    ] {
        let named = manifest(edition);
        assert_eq!(
            unread_edition(&named),
            Some(format!("{refusal}, {later}")),
            "{named}"
        );
    }
}

/// A library source whose free function `parse` holds each form of arm on a text that lists a word, and the
/// places a text stands in that list none.
const MODULE: &str = r#"fn parse(step: &str, rest: Option<Vec<String>>) -> Step {
    let page = words.parsed("--page", |size| match size {
        "closure" => Some(1),
        _ => None,
    });
    let words = match step {
        "stop" | "check" => read(args),
        "Serve" => read(args),
        _ => return refused(),
    };
    match (step, rest) {
        ("drain", Some(rest)) => Step::Drain(rest),
        (other, Some("second")) => refused(),
        Some("optional") => refused(),
        _ => refused(),
    }
}

fn posture(word: &str) -> bool {
    match word {
        "allowed" => true,
        _ => false,
    }
}

impl Words {
    fn parse(word: &str) -> bool {
        match word {
            "method" => true,
            _ => false,
        }
    }

    fn posture(word: &str) -> bool {
        match word {
            "refused" => true,
            _ => false,
        }
    }

    fn word(self) -> &'static str {
        match self {
            Self::Serve => "serve",
            Self::Loud => "Loud",
            Self::Made => made("made"),
        }
    }
}
"#;

/// A free function lists a word by a match arm on a text: of one text, of several joined by `|`, and of a
/// tuple that opens with a text. A text that is no command word, a text behind a tuple's first member, a
/// text inside `Some(..)`, an arm of a closure, of a function of another name and of a method of the same
/// name or of another list none, and a text that is no Rust source file is the parser's error. A method lists
/// its words under its type's name, and a function that gives a value's word lists the texts its arms give.
#[test]
fn a_function_lists_its_arms_on_a_text() {
    let expected: BTreeSet<String> = ["check", "drain", "stop"].map(str::to_owned).into();
    let patterns = |function: &str| listed_in(MODULE, function, Side::Pattern).unwrap();
    let one = |word: &str| BTreeSet::from([word.to_owned()]);
    assert_eq!(patterns("parse"), expected);
    assert_eq!(patterns("posture"), one("allowed"));
    assert_eq!(patterns("Words::parse"), one("method"));
    assert_eq!(patterns("Words::posture"), one("refused"));
    assert_eq!(patterns("Other::parse"), BTreeSet::new());
    assert_eq!(patterns("Words::word"), BTreeSet::new());
    let given = listed_in(MODULE, "Words::word", Side::Value).unwrap();
    assert_eq!(given, one("serve"));
    assert!(listed_in("fn parse( {", "parse", Side::Pattern).is_err());
}
