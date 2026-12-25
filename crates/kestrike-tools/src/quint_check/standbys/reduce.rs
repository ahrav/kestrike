use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ffi::OsString;
use std::fs::OpenOptions;
use std::io;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use regex::Regex;

use crate::classes;
use crate::paths;
use crate::python;
use crate::quint_check::case::property_repr;
use crate::quint_check::dispatch::read_opened;
use crate::quint_check::forms::mutated;
use crate::quint_check::{Case, Command, FIXTURE_LIMIT, Refusal};
use crate::text::strip_str;

static ITEM: LazyLock<Regex> = LazyLock::new(|| {
    classes::compiled(&format!(
        r"\A  (pure val|pure def|action|def|val|type|var|const) ({}+)",
        *python::WORD
    ))
});
static DECLARATION: LazyLock<Regex> = LazyLock::new(|| {
    classes::compiled(
        r"\b(?:pure[ \t]+(?:val|def)|action|def|val|type|var|const|run|temporal|assume|import|export)\b",
    )
});
static WORD: LazyLock<Regex> =
    LazyLock::new(|| classes::compiled(&format!("[A-Za-z_]{}*", *python::WORD)));
static QUOTED: LazyLock<Regex> =
    LazyLock::new(|| classes::compiled(r#"(?s)"[^"]*"|//[^\n]*|/\*.*?\*/|"|/\*"#));

const PRUNABLE: [&str; 4] = ["action", "def", "val", "pure def"];

#[derive(Debug)]
pub(in crate::quint_check) struct Item<'t> {
    pub(in crate::quint_check) kind: &'t str,
    pub(in crate::quint_check) name: &'t str,
    pub(in crate::quint_check) lines: Vec<&'t str>,
}

/// A model's lines as [`split`] splits them, which the cases read.
#[cfg(test)]
#[derive(Debug)]
pub(in crate::quint_check) struct Items<'t> {
    pub(in crate::quint_check) head: Vec<&'t str>,
    pub(in crate::quint_check) found: Vec<Item<'t>>,
    pub(in crate::quint_check) tail: Vec<&'t str>,
}

fn refused(case: &str, reason: &str, line: &str) -> Refusal {
    Refusal(format!(
        "{case}: the model holds {reason}: {}",
        property_repr(line)
    ))
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    WORD.find_iter(text).map(|m| m.as_str())
}

/// `entries` supplies the roots for reachability. It roots `init` unless `case.fields().extra` holds the marker
/// `own_init` gives.
pub(in crate::quint_check) fn entries(case: &Case, own_init: Option<&str>) -> BTreeSet<String> {
    let f = case.fields();
    let named = [f.invariant.as_deref(), f.step.as_deref()];
    let mut names: BTreeSet<String> = std::iter::once(f.extra.as_str())
        .chain(f.recipe.iter().map(String::as_str))
        .chain(named.into_iter().flatten())
        .flat_map(words)
        .map(Into::into)
        .collect();
    if !own_init.is_some_and(|marker| f.extra.contains(marker)) {
        names.insert("init".into());
    }
    if f.recipe.is_empty() && f.step.as_deref().unwrap_or_default().is_empty() {
        names.insert("step".into());
    }
    names
}

/// `bare` blanks strings and comments while preserving byte offsets and line breaks. It refuses an
/// unterminated span or a nonblank continuation line that starts with fewer than three spaces, and
/// adds to `broken` each span that holds a line break: the line it opens on and its count of breaks.
fn bare(
    text: &str,
    lines: &[&str],
    case: &str,
    broken: &mut Vec<(usize, usize)>,
) -> Result<String, Refusal> {
    let mut out = String::with_capacity(text.len());
    let (mut end, mut counted, mut at) = (0, 0, 0);
    for m in QUOTED.find_iter(text) {
        let span = m.as_str();
        let open = span == "\"" || span == "/*";
        if open || span.contains('\n') {
            at += text[counted..m.start()].matches('\n').count();
            counted = m.start();
            if open {
                let reason = "a string or a block comment that has no end";
                return Err(refused(case, reason, lines[at]));
            }
            let mut continued = lines.iter().skip(at + 1).take(span.matches('\n').count());
            if let Some(line) =
                continued.find(|l| !strip_str(l).is_empty() && !l.starts_with("   "))
            {
                let reason = "a string or a block comment that continues onto a line not indented past two spaces";
                return Err(refused(case, reason, line));
            }
            broken.push((at, span.matches('\n').count()));
        }
        out.push_str(&text[end..m.start()]);
        out.extend(
            span.bytes()
                .map(|byte| if byte == b'\n' { '\n' } else { ' ' }),
        );
        end = m.end();
    }
    out.push_str(&text[end..]);
    Ok(out)
}

/// The state [`split`] carries from one line of a model to the next. The counts of open parentheses
/// and brackets pass from one item to the next; the brace depth is zero wherever an item ends.
struct Walk<'t> {
    found: Vec<Item<'t>>,
    /// The open parentheses and brackets behind the last line of each item of `found`.
    left: Vec<(usize, usize)>,
    block: Vec<&'t str>,
    opened: Option<(&'t str, &'t str)>,
    closed: bool,
    depth: usize,
    parens: usize,
    brackets: usize,
}

impl<'t> Walk<'t> {
    /// A walk that stands ahead of an item's first line with `entered` parentheses and brackets open.
    fn entered(entered: (usize, usize)) -> Self {
        Self {
            found: Vec::new(),
            left: Vec::new(),
            block: Vec::new(),
            opened: None,
            closed: false,
            depth: 0,
            parens: entered.0,
            brackets: entered.1,
        }
    }

    /// `line` takes one line with its text bare of strings and comments, and returns whether the
    /// line is a doc comment or opens an item, the two lines that end the item ahead of them.
    fn line(&mut self, line: &'t str, plain: &str, case: &str) -> Result<bool, Refusal> {
        let level = line.starts_with("  ") && !line.starts_with("   ");
        let doc = level && line.starts_with("  ///");
        let opening = (level && !doc)
            .then(|| ITEM.captures(line))
            .flatten()
            .map(|m| {
                let (_, [kind, name]) = m.extract();
                (kind, name)
            });
        let closing = line.starts_with("  }");
        if level && !doc && opening.is_none() && !closing {
            return Err(refused(
                case,
                "a module-level line that opens no item",
                line,
            ));
        }
        let body = if closing {
            self.depth > 0
        } else {
            line.starts_with("   ")
        };
        if !strip_str(line).is_empty()
            && !doc
            && opening.is_none()
            && !(self.opened.is_some() && body && !self.closed)
        {
            return Err(refused(case, "a line outside every item's body", line));
        }
        if (doc || opening.is_some())
            && let Some((kind, name)) = self.opened.take()
        {
            if self.depth > 0 {
                return Err(refused(case, "an item that ends with a brace open", name));
            }
            let lines = std::mem::take(&mut self.block);
            self.found.push(Item { kind, name, lines });
            self.left.push((self.parens, self.brackets));
        }
        self.block.push(line);
        if opening.is_some() {
            self.opened = opening;
            self.closed = false;
        }
        let mut declarations = DECLARATION.find_iter(plain).peekable();
        for (offset, byte) in plain.bytes().enumerate() {
            let starts_declaration = declarations
                .next_if(|item| item.start() == offset)
                .is_some();
            if starts_declaration
                && self.depth == 0
                && self.parens == 0
                && self.brackets == 0
                && !(opening.is_some() && offset == 2)
            {
                let before = plain[..offset].trim();
                if !(before.is_empty() || before.ends_with('=') || before.ends_with("=>")) {
                    return Err(refused(
                        case,
                        "a second declaration on an item's line",
                        line,
                    ));
                }
            }
            match byte {
                b'{' => self.depth += 1,
                b'}' if self.depth == 0 => {
                    let reason = "a line that closes a brace its item does not hold open";
                    return Err(refused(case, reason, line));
                }
                b'}' => self.depth -= 1,
                b'(' => self.parens += 1,
                b')' => self.parens = self.parens.saturating_sub(1),
                b'[' => self.brackets += 1,
                b']' => self.brackets = self.brackets.saturating_sub(1),
                _ => {}
            }
        }
        self.closed |= closing;
        Ok(doc || opening.is_some())
    }
}

/// A model's lines between the line that opens its module and the line that closes it, split into
/// items.
struct Split<'t> {
    lines: Vec<&'t str>,
    /// The index of the first line behind the module's opening line.
    first: usize,
    /// The index of the module's closing line.
    last: usize,
    found: Vec<Item<'t>>,
    /// The open parentheses and brackets behind the last line of each item of `found`.
    left: Vec<(usize, usize)>,
    /// Each string or comment that holds a line break: the line it opens on and its count of breaks.
    broken: Vec<(usize, usize)>,
}

fn split<'t>(text: &'t str, case: &str) -> Result<Split<'t>, Refusal> {
    let lines: Vec<&str> = text.split('\n').collect();
    let mut broken = Vec::new();
    let bared = bare(text, &lines, case, &mut broken)?;
    let missing = |what: &str| Refusal(format!("{case}: the model holds no line that {what}"));
    let last = lines
        .iter()
        .rposition(|line| *line == "}")
        .ok_or_else(|| missing("closes its module"))?;
    let first = 1 + lines
        .iter()
        .position(|line| line.starts_with("module "))
        .ok_or_else(|| missing("opens a module"))?;
    let mut walk = Walk::entered((0, 0));
    let paired = lines.iter().zip(bared.split('\n')).take(last).skip(first);
    for (&line, plain) in paired {
        walk.line(line, plain, case)?;
    }
    let Some((kind, name)) = walk.opened else {
        return Err(Refusal(format!(
            "{case}: the model ends in a doc comment that no item follows"
        )));
    };
    if walk.depth > 0 {
        return Err(refused(case, "an item that ends with a brace open", name));
    }
    walk.found.push(Item {
        kind,
        name,
        lines: walk.block,
    });
    walk.left.push((walk.parens, walk.brackets));
    Ok(Split {
        lines,
        first,
        last,
        found: walk.found,
        left: walk.left,
        broken,
    })
}

#[cfg(test)]
pub(in crate::quint_check) fn items<'t>(text: &'t str, case: &str) -> Result<Items<'t>, Refusal> {
    let Split {
        lines,
        first,
        last,
        found,
        ..
    } = split(text, case)?;
    Ok(Items {
        head: lines[..first].to_vec(),
        found,
        tail: lines[last..].to_vec(),
    })
}

pub(in crate::quint_check) fn code<'t>(block: &[&'t str]) -> HashSet<&'t str> {
    block
        .iter()
        .filter(|line| !line.starts_with("  ///"))
        .flat_map(|line| words(line))
        .collect()
}

/// `prune` returns a `Refusal` when two items of one namespace define the same name.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::quint_check) enum Names {
    /// Every kind of item defines names in one namespace.
    Shared,
    /// Types define names in one namespace and the items of every other kind in a second one.
    TypesApart,
}

pub(in crate::quint_check) fn prune(
    text: &str,
    keep: &BTreeSet<String>,
    case: &str,
    names: Names,
) -> Result<String, Refusal> {
    Ok(Sliced::of(text, case, names)?.pruned(keep))
}

/// One item of a [`Sliced`] model.
#[derive(Clone)]
struct Block {
    /// The item's lines, joined by line feeds.
    text: Arc<str>,
    kind: Arc<str>,
    name: Arc<str>,
    /// A case that does not reach the item leaves it out.
    prunable: bool,
    /// The places of the prunable items whose names the item's code holds.
    reaches: Arc<[usize]>,
    /// The open parentheses and brackets ahead of the item's first line and behind its last.
    entered: (usize, usize),
    left: (usize, usize),
    /// No string or comment holds the line break ahead of the item's first line or the one behind
    /// its last.
    apart: bool,
}

/// A model text as [`prune`] reads it whatever names a case keeps: the text's items in its order,
/// each with the prunable items its code names, so the items a case reaches are a search of this
/// graph and no second read of the text (Ottenstein and Ottenstein, *The Program Dependence Graph
/// in a Software Development Environment*, 1984).
///
/// - A `Sliced` stands only for a text that [`split`] splits and in which no namespace of `Names`
///   holds a name twice, the texts [`prune`] does not refuse.
/// - [`Sliced::pruned`] returns what [`prune`] returns for the text and the same names.
/// - [`Sliced::edited`] returns the `Sliced` of the edited text, or `None`.
struct Sliced {
    head: Arc<str>,
    blocks: Vec<Block>,
    tail: Arc<str>,
    /// The place in `blocks` of each prunable item, by its name.
    named: Arc<HashMap<String, usize>>,
}

/// `reaches` returns the places in `named` of the words `lines` hold outside doc comments.
fn reaches(lines: &[&str], named: &HashMap<String, usize>) -> Arc<[usize]> {
    code(lines)
        .into_iter()
        .filter_map(|word| named.get(word).copied())
        .collect()
}

impl Sliced {
    /// # Errors
    ///
    /// The refusal [`prune`] gives `text` under `names`, whatever names a case keeps.
    fn of(text: &str, case: &str, names: Names) -> Result<Self, Refusal> {
        let Split {
            lines,
            first,
            last,
            found,
            left,
            broken,
        } = split(text, case)?;
        let spaces: &[fn(&Item<'_>) -> bool] = match names {
            Names::Shared => &[|_| true],
            Names::TypesApart => &[|item| item.kind == "type", |item| item.kind != "type"],
        };
        for space in spaces {
            let mut counts = BTreeMap::new();
            for item in found.iter().filter(|item| space(item)) {
                *counts.entry(item.name).or_insert(0usize) += 1;
            }
            let repeated: Vec<_> = counts
                .into_iter()
                .filter(|&(_, count)| count > 1)
                .map(|(name, _)| property_repr(name))
                .collect();
            if !repeated.is_empty() {
                return Err(Refusal(format!(
                    "{case}: the model defines [{}] more than once",
                    repeated.join(", ")
                )));
            }
        }
        let prunable = |item: &Item<'_>| PRUNABLE.contains(&item.kind);
        let named: HashMap<String, usize> = found
            .iter()
            .enumerate()
            .filter(|(_, item)| prunable(item))
            .map(|(at, item)| (item.name.to_owned(), at))
            .collect();
        // `held[line]` reads true where a string or a comment holds the break ahead of `line`.
        let mut held = vec![false; lines.len() + 1];
        for &(at, breaks) in &broken {
            held[at + 1..=at + breaks].fill(true);
        }
        let mut blocks = Vec::with_capacity(found.len());
        let (mut from, mut entered) = (first, (0, 0));
        for (item, &left) in found.iter().zip(&left) {
            let to = from + item.lines.len();
            blocks.push(Block {
                text: item.lines.join("\n").into(),
                kind: item.kind.into(),
                name: item.name.into(),
                prunable: prunable(item),
                reaches: reaches(&item.lines, &named),
                entered,
                left,
                apart: !held[from] && !held[to],
            });
            (from, entered) = (to, left);
        }
        Ok(Self {
            head: lines[..first].join("\n").into(),
            blocks,
            tail: lines[last..].join("\n").into(),
            named: Arc::new(named),
        })
    }

    /// The head, the items a case that keeps `keep` reaches, and the tail, joined by line feeds:
    /// each item that is no action, `def`, `val` or `pure def`, and each of those four kinds that
    /// `keep` or the code of a kept item names.
    fn pruned(&self, keep: &BTreeSet<String>) -> String {
        let mut reached = vec![false; self.blocks.len()];
        let named = keep.iter().filter_map(|name| self.named.get(name).copied());
        let mut frontier: Vec<usize> = named.collect();
        for block in self.blocks.iter().filter(|block| !block.prunable) {
            frontier.extend(block.reaches.iter().copied());
        }
        while let Some(at) = frontier.pop() {
            if !std::mem::replace(&mut reached[at], true) {
                frontier.extend(self.blocks[at].reaches.iter().copied());
            }
        }
        let kept = self
            .blocks
            .iter()
            .zip(reached)
            .filter(|(block, reached)| !block.prunable || *reached)
            .map(|(block, _)| &*block.text);
        std::iter::once(&*self.head)
            .chain(kept)
            .chain(std::iter::once(&*self.tail))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// The `Sliced` of this text with `new` in place of the `len` bytes at `at`, read from the one
    /// item that holds those bytes, or `None` where the edit may change more than that item's lines
    /// and the names its code holds:
    ///
    /// - the bytes lie outside every item, in two items or on the break between two;
    /// - a string or a comment holds a break at an end of the item, or the edited item leaves one
    ///   open, so the text bare of strings and comments may differ outside the item;
    /// - the edited lines split as no one item of the same kind and name, or as one that a line
    ///   ahead of its doc comments and its opening line now belongs to another item's lines;
    /// - the edited item ends with another count of open parentheses or brackets, which the items
    ///   behind it are split under.
    ///
    /// Under none of these the lines outside the item split as they did, so [`Sliced::of`] gives
    /// the edited text the same items with the same names and, but for the one, the same lines.
    fn edited(&self, at: usize, len: usize, new: &str, case: &str) -> Option<Self> {
        let mut start = self.head.len() + 1;
        let mut place = None;
        for (index, block) in self.blocks.iter().enumerate() {
            let end = start + block.text.len();
            if at < end {
                place = (start <= at && at + len <= end).then(|| (index, at - start));
                break;
            }
            start = end + 1;
        }
        let (index, within) = place?;
        let block = &self.blocks[index];
        if !block.apart || len == 0 {
            return None;
        }
        let mut text = String::with_capacity(block.text.len() - len + new.len());
        text.push_str(&block.text[..within]);
        text.push_str(new);
        text.push_str(&block.text[within + len..]);
        let lines: Vec<&str> = text.split('\n').collect();
        let bared = bare(&text, &lines, case, &mut Vec::new()).ok()?;
        let mut walk = Walk::entered(block.entered);
        for (nth, (&line, plain)) in lines.iter().zip(bared.split('\n')).enumerate() {
            let ends = walk.line(line, plain, case).ok()?;
            if nth == 0 && index > 0 && !ends {
                return None;
            }
        }
        let same = walk.found.is_empty()
            && walk.opened == Some((&*block.kind, &*block.name))
            && walk.depth == 0
            && (walk.parens, walk.brackets) == block.left;
        if !same {
            return None;
        }
        let reaches = reaches(&lines, &self.named);
        let mut blocks = self.blocks.clone();
        blocks[index] = Block {
            text: text.into(),
            reaches,
            ..block.clone()
        };
        Some(Self {
            head: Arc::clone(&self.head),
            blocks,
            tail: Arc::clone(&self.tail),
            named: Arc::clone(&self.named),
        })
    }
}

/// `model` reports a close error in preference to a read error when both occur.
pub(in crate::quint_check) fn model(source: &Path, file: &str) -> Result<String, Refusal> {
    let whole = paths::join(source.as_os_str().as_bytes(), file.as_bytes());
    let path = PathBuf::from(OsString::from_vec(paths::pure_bytes(&whole)));
    let failed = |e| Refusal(format!("{}: {e}", path.display()));
    let opened = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(&path)
        .map_err(failed)?;
    let regular = opened.metadata().and_then(|status| {
        if !status.is_file() {
            let kind = io::ErrorKind::InvalidInput;
            Err(io::Error::new(kind, "not a regular file"))
        } else if status.len() > FIXTURE_LIMIT {
            let large = format!("the file holds more than {FIXTURE_LIMIT} bytes");
            Err(io::Error::new(io::ErrorKind::FileTooLarge, large))
        } else {
            Ok(())
        }
    });
    match regular {
        Ok(()) => read_opened(opened, crate::fixtures::close).map_err(failed),
        Err(error) => {
            crate::fixtures::close(opened).map_err(failed)?;
            Err(failed(error))
        }
    }
}

/// A model text that [`held`] read whole, with the [`Sliced`] of it.
type Held = Option<(Arc<str>, Arc<Sliced>)>;

/// The text last read whole under each rule of [`Names`].
static HELD: Mutex<[Held; 2]> = Mutex::new([None, None]);

/// `held` returns the [`Sliced`] of `original` under `names`, made once for the cases that follow
/// one another on one model text, or `None` where [`prune`] refuses `original`.
fn held(original: &str, case: &str, names: Names) -> Option<Arc<Sliced>> {
    let slot = match names {
        Names::Shared => 0,
        Names::TypesApart => 1,
    };
    let kept = HELD.lock().unwrap_or_else(PoisonError::into_inner)[slot].clone();
    if let Some((text, sliced)) = kept
        && *text == *original
    {
        return Some(sliced);
    }
    let sliced = Arc::new(Sliced::of(original, case, names).ok()?);
    HELD.lock().unwrap_or_else(PoisonError::into_inner)[slot] =
        Some((original.into(), Arc::clone(&sliced)));
    Some(sliced)
}

/// `cut` returns what [`prune`] returns for `text`, the text `mutations` make of `original`. Where
/// `base` is the [`Sliced`] of `original` and every mutation's target lies in one item that
/// [`Sliced::edited`] reads alone, `cut` reads those items and no other line of `text`.
fn cut<'m>(
    base: Option<&Sliced>,
    original: &str,
    mutations: impl IntoIterator<Item = &'m (String, String)>,
    text: &str,
    keep: &BTreeSet<String>,
    case: &str,
    names: Names,
) -> Result<String, Refusal> {
    if let Some(base) = base {
        let mut made: Option<Sliced> = None;
        let mut before = Cow::Borrowed(original);
        let mut whole = true;
        for (old, new) in mutations {
            let now = made.as_ref().unwrap_or(base);
            let edited = before.find(old.as_str()).and_then(|at| {
                now.edited(at, old.len(), new, case)
                    .map(|edited| (at, edited))
            });
            let Some((at, edited)) = edited else {
                whole = false;
                break;
            };
            before.to_mut().replace_range(at..at + old.len(), new);
            made = Some(edited);
        }
        if whole && *before == *text {
            return Ok(made.as_ref().unwrap_or(base).pruned(keep));
        }
    }
    prune(text, keep, case, names)
}

/// `instance` returns the whole mutated text for `Command::Typecheck` and `Command::Replay`, and otherwise the
/// mutated text pruned to what the case reaches. For a pruned text it returns a `Refusal` where leaving one mutation
/// out gives the same pruned text or leaves a later mutation's target absent or repeated.
pub(in crate::quint_check) fn instance(
    case: &Case,
    original: &str,
    own_init: Option<&str>,
    names: Names,
) -> Result<String, Refusal> {
    let f = case.fields();
    let mut text = mutated(&f.name, original.to_owned(), &f.mutations)?;
    if matches!(f.command, Command::Typecheck | Command::Replay) {
        return Ok(text);
    }
    let keep = entries(case, own_init);
    let base = held(original, &f.name, names);
    let base = base.as_deref();
    text = cut(base, original, &f.mutations, &text, &keep, &f.name, names)?;
    for at in 0..f.mutations.len() {
        let others = f.mutations.iter().take(at).chain(&f.mutations[at + 1..]);
        let left_out = mutated(&f.name, original.to_owned(), others.clone()).map_err(|_| {
            Refusal(format!(
                "{}: mutation {} cannot be left out: a later mutation needs it",
                f.name,
                at + 1
            ))
        })?;
        if cut(base, original, others, &left_out, &keep, &f.name, names)? == text {
            return Err(Refusal(format!(
                "{}: mutation {} changes no item of the case's instance",
                f.name,
                at + 1
            )));
        }
    }
    Ok(text)
}
