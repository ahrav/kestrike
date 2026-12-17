//! The build script digests the files of each judge's directory that its name rule and its two lists
//! take; `production` derives a judge's production files from its module declarations and includes, read
//! as tokens, and `the_hashed_set_is_the_production_set` holds the two sets equal. The other cases derive
//! each digest again from the checkout, check the table's shape and run `production` over the texts of
//! `ROWS`.

use std::collections::{BTreeSet, HashMap};
use std::fmt;
use std::fs;
use std::io;
use std::ops::Range;
use std::path::Path;

use kestrike_tools::chaos_contract::projection::Input;
use kestrike_tools::json::Text;
use kestrike_tools::judges::{self, NAMES};
use kestrike_tools::python::hexdigest;
use kestrike_tools::rust_tokens::{self, Bracket, Kind, LiteralKind, Tokens};

#[cfg(target_os = "linux")]
use crate::paths::tests::Scratch;

/// The form at a file's line that stops `production`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Form {
    /// UTF-8 decoding or `rust_tokens::read` fails.
    Unread,
    Body,
    Cfg,
    CfgAttr,
    Include,
    Argument,
    /// `#![cfg(...)]` or `#![cfg_attr(...)]` heads a walked file.
    Inner,
    Module,
    /// A `..` of a path literal follows a component whose name begins with `.`, or the literal climbs above
    /// its starting directory's first two components and ends under them again.
    Traversal,
    /// `read` gives `None` for each path of a declared module, or for an include's target.
    Absent,
    Undecided,
}

const FORMS: [Form; 11] = [
    Form::Unread,
    Form::Body,
    Form::Cfg,
    Form::CfgAttr,
    Form::Include,
    Form::Argument,
    Form::Inner,
    Form::Module,
    Form::Traversal,
    Form::Absent,
    Form::Undecided,
];

type Guards = Vec<(Range<usize>, Form)>;

/// A line of 0 names the file as a whole.
#[derive(Debug, PartialEq, Eq)]
struct Refusal {
    file: String,
    line: usize,
    form: Form,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let reason = match self.form {
            Form::Unread => "the file is no UTF-8 or does not lex",
            Form::Body => "a `mod` item with a body stands under no `#[cfg(test)]`",
            Form::Cfg => {
                "a `cfg` other than `cfg(test)`, `cfg(all(test, target_os = \"linux\"))` and \
                 `cfg(target_os = \"linux\")` stands on a `mod` item, or other than those and \
                 `cfg(not(test))` on an item or statement that holds an include"
            }
            Form::CfgAttr => {
                "a `cfg_attr` stands on a `mod` item or on an item or statement that holds an include"
            }
            Form::Include => {
                "an `include!`, or an identifier spelled as an include macro other than in its call, \
                 stands in a walked file"
            }
            Form::Argument => {
                "an include or a `#[path]` takes an argument other than one string literal"
            }
            Form::Inner => "an inner `cfg` or `cfg_attr` attribute heads a walked file",
            Form::Module => "a `mod` takes a token other than a name, `;` or a braced body",
            Form::Traversal => {
                "a path literal steps back through a name that begins with `.`, or climbs out of the \
                 judge's directory and back into it"
            }
            Form::Absent => "no file stands at the declared module's paths or the include's target",
            Form::Undecided => {
                "an include or a `mod` stands beside a `#[cfg(test)]` or `#[test]` element whose end \
                 the walk does not decide"
            }
        };
        write!(f, "{}:{}: {reason}", self.file, self.line)
    }
}

/// A module or an include that a walked file declares at `line`; the first of `paths` that names a file is
/// its file. A module that `#[path]` names declares its own modules beside its file, as a `mod.rs` does.
struct Target {
    line: usize,
    paths: Vec<String>,
    module: bool,
    beside: bool,
}

/// `production` walks the judge's module tree from `src/<judge>/mod.rs` through `read`, which gives a
/// path's bytes or `None` where no file stands there, and returns each walked file and each include's
/// target.
fn production(
    judge: &str,
    read: &dyn Fn(&str) -> Option<Vec<u8>>,
) -> Result<BTreeSet<String>, Refusal> {
    production_from(format!("src/{judge}/mod.rs"), false, read)
}

/// `production_from` walks the module tree whose root file is `root` through `read` and returns each
/// walked file and each `include_str!` or `include_bytes!` target. When `generated` is true, the walk
/// skips the `include!` of `OUT_DIR/judges.rs` in `src/judges.rs`, passes over a `mod` item with a body, and
/// takes a `mod` under a `cfg` that `Walk::gates_tests` does not hold for as production.
fn production_from(
    root: String,
    generated: bool,
    read: &dyn Fn(&str) -> Option<Vec<u8>>,
) -> Result<BTreeSet<String>, Refusal> {
    let mut found = BTreeSet::from([root.clone()]);
    let beside = root.ends_with("/mod.rs");
    let mut walked = BTreeSet::from([(root.clone(), beside)]);
    let mut queue = vec![(root, beside)];
    while let Some((file, beside)) = queue.pop() {
        let refusal = |line, form| Refusal {
            file: file.clone(),
            line,
            form,
        };
        let bytes = read(&file).ok_or_else(|| refusal(0, Form::Absent))?;
        let text = String::from_utf8(bytes).map_err(|_| refusal(0, Form::Unread))?;
        let tokens =
            rust_tokens::read(&text).map_err(|refused| refusal(refused.line(), Form::Unread))?;
        let targets = Walk::new(&file, beside, &text, &tokens)
            .targets(generated)
            .map_err(|(line, form)| refusal(line, form))?;
        for target in targets {
            let Some(path) = target.paths.into_iter().find(|path| read(path).is_some()) else {
                return Err(refusal(target.line, Form::Absent));
            };
            found.insert(path.clone());
            if target.module && walked.insert((path.clone(), target.beside)) {
                queue.push((path, target.beside));
            }
        }
    }
    Ok(found)
}

/// `Walk` reads one file's token table; `siblings` lists the direct entries of each group, and of the top
/// under `None`, in source order, so an entry's `place` indexes its group's list.
struct Walk<'a> {
    file: &'a str,
    beside: bool,
    text: &'a str,
    tokens: &'a Tokens,
    siblings: HashMap<Option<usize>, Vec<usize>>,
}

impl<'a> Walk<'a> {
    fn new(file: &'a str, beside: bool, text: &'a str, tokens: &'a Tokens) -> Self {
        let mut siblings: HashMap<Option<usize>, Vec<usize>> = HashMap::new();
        for (index, entry) in tokens.entries().iter().enumerate() {
            siblings.entry(entry.group()).or_default().push(index);
        }
        Walk {
            file,
            beside,
            text,
            tokens,
            siblings,
        }
    }

    fn kind(&self, index: usize) -> &Kind {
        self.tokens.entries()[index].kind()
    }

    fn range(&self, index: usize) -> Range<usize> {
        self.tokens.entries()[index].range()
    }

    fn line(&self, index: usize) -> usize {
        self.tokens.entries()[index].line()
    }

    fn spelled(&self, index: usize) -> &'a str {
        let text: &'a str = self.text;
        &text[self.range(index)]
    }

    fn is(&self, index: usize, word: &str) -> bool {
        matches!(self.kind(index), Kind::Ident { raw: false } | Kind::Punct)
            && self.spelled(index) == word
    }

    fn named(&self, index: usize, word: &str) -> bool {
        matches!(self.kind(index), Kind::Ident { .. })
            && self.spelled(index).trim_start_matches("r#") == word
    }

    fn bracket(&self, index: usize) -> Option<Bracket> {
        match self.kind(index) {
            Kind::Group { bracket, .. } => Some(*bracket),
            _ => None,
        }
    }

    fn inside(&self, group: usize) -> &[usize] {
        self.siblings.get(&Some(group)).map_or(&[], Vec::as_slice)
    }

    fn around(&self, index: usize) -> (&[usize], usize) {
        let entry = &self.tokens.entries()[index];
        (&self.siblings[&entry.group()], entry.place())
    }

    fn string(&self, index: usize) -> Option<&'a str> {
        let text: &'a str = self.text;
        match self.kind(index) {
            Kind::Literal {
                kind: LiteralKind::Str | LiteralKind::RawStr,
                content: Some(content),
            } => Some(&text[content.clone()]),
            _ => None,
        }
    }

    fn attribute(&self, brackets: usize) -> Option<&'a str> {
        let first = *self.inside(brackets).first()?;
        matches!(self.kind(first), Kind::Ident { .. })
            .then(|| self.spelled(first).trim_start_matches("r#"))
    }

    fn linux(&self, predicate: &[usize]) -> bool {
        matches!(predicate, [name, equals, value]
            if self.named(*name, "target_os")
                && self.is(*equals, "=")
                && self.string(*value) == Some("linux"))
    }

    /// `cfg_test` holds for `test`, `cfg(test)` and `cfg(all(test, target_os = "linux"))`.
    fn cfg_test(&self, brackets: usize) -> bool {
        match self.inside(brackets) {
            [test] => self.named(*test, "test"),
            [cfg, predicate] => {
                self.named(*cfg, "cfg")
                    && self.bracket(*predicate) == Some(Bracket::Parenthesis)
                    && match self.inside(*predicate) {
                        [test] => self.named(*test, "test"),
                        [all, both] => {
                            self.named(*all, "all")
                                && self.bracket(*both) == Some(Bracket::Parenthesis)
                                && matches!(self.inside(*both), [test, comma, rest @ ..]
                                    if self.named(*test, "test")
                                        && self.is(*comma, ",")
                                        && self.linux(rest))
                        }
                        _ => false,
                    }
            }
            _ => false,
        }
    }

    /// `cfg_linux` holds for `cfg(target_os = "linux")`, under which an item is production on the
    /// host of the judges.
    fn cfg_linux(&self, brackets: usize) -> bool {
        match self.inside(brackets) {
            [cfg, predicate] => {
                self.named(*cfg, "cfg")
                    && self.bracket(*predicate) == Some(Bracket::Parenthesis)
                    && self.linux(self.inside(*predicate))
            }
            _ => false,
        }
    }

    fn cfg_not_test(&self, brackets: usize) -> bool {
        match self.inside(brackets) {
            [cfg, predicate] => {
                self.named(*cfg, "cfg")
                    && self.bracket(*predicate) == Some(Bracket::Parenthesis)
                    && matches!(self.inside(*predicate), [not, inner]
                        if self.named(*not, "not")
                            && self.bracket(*inner) == Some(Bracket::Parenthesis)
                            && matches!(self.inside(*inner), [test] if self.named(*test, "test")))
            }
            _ => false,
        }
    }

    fn outer(&self, group: &[usize], at: usize) -> bool {
        group.get(at + 1).is_some_and(|&brackets| {
            self.is(group[at], "#") && self.bracket(brackets) == Some(Bracket::Square)
        })
    }

    fn bang(&self, index: usize) -> bool {
        let (group, at) = self.around(index);
        group.get(at + 1).is_some_and(|&next| self.is(next, "!"))
    }

    /// `item_end` gives the end of the element whose outer attributes start at `at`, and whether that end
    /// is decided: a `;` of `group`, the closing brace of the body of an item that an item keyword opens,
    /// or the brace group of a macro invocation `name! { ... }` that starts the element where no token
    /// that continues an expression follows that group.
    fn item_end(&self, group: &[usize], mut at: usize) -> (usize, bool) {
        while at < group.len() {
            if self.outer(group, at) {
                at += 2;
            } else if matches!(self.kind(group[at]), Kind::DocComment) {
                at += 1;
            } else {
                break;
            }
        }
        let mut first = at;
        if group.get(first).is_some_and(|&word| self.is(word, "pub")) {
            first += 1;
            if group
                .get(first)
                .is_some_and(|&scope| self.bracket(scope) == Some(Bracket::Parenthesis))
            {
                first += 1;
            }
        }
        let opens = |words: &[&str], at: usize| {
            group
                .get(at)
                .is_some_and(|&word| words.iter().any(|name| self.is(word, name)))
        };
        let assigned = opens(&["let", "const", "static", "type", "use"], first)
            && !opens(&["fn", "unsafe", "async", "extern"], first + 1)
            && group
                .get(first + 1)
                .is_none_or(|&next| self.bracket(next) != Some(Bracket::Brace));
        let mut word = first;
        while group.get(word).is_some_and(|&index| {
            ["const", "async", "unsafe", "safe", "extern"]
                .iter()
                .any(|name| self.is(index, name))
                || self.string(index).is_some()
        }) {
            word += 1;
        }
        let keyword = opens(
            &[
                "fn",
                "impl",
                "struct",
                "enum",
                "union",
                "trait",
                "mod",
                "macro_rules",
            ],
            word,
        ) || (group[first..word]
            .iter()
            .any(|&index| self.is(index, "extern"))
            && group
                .get(word)
                .is_some_and(|&body| self.bracket(body) == Some(Bracket::Brace)));
        let invoked = group
            .get(at)
            .is_some_and(|&name| matches!(self.kind(name), Kind::Ident { .. }))
            && group.get(at + 1).is_some_and(|&bang| self.is(bang, "!"))
            && group
                .get(at + 2)
                .is_some_and(|&body| self.bracket(body) == Some(Bracket::Brace));
        let (mut angles, mut bounded) = (0usize, false);
        for (place, &index) in group.iter().enumerate().skip(at) {
            if self.is(index, ";") {
                return (self.range(index).end, true);
            }
            if assigned {
                continue;
            }
            if self.bracket(index) == Some(Bracket::Brace)
                && !opens(
                    &[
                        "else", "=", "=>", "in", ".", "?", "as", "+", "/", "%", "^", ">", ",",
                    ],
                    place + 1,
                )
            {
                return (
                    self.range(index).end,
                    (keyword && angles == 0) || (invoked && place == at + 2),
                );
            }
            if self.is(index, "<")
                && place.checked_sub(1).is_some_and(|before| {
                    let before = group[before];
                    self.range(before).end == self.range(index).start
                        && (matches!(self.kind(before), Kind::Ident { .. })
                            || self.is(before, "::"))
                })
            {
                angles += 1;
            } else if self.is(index, ">") {
                if angles == 0
                    && place.checked_sub(1).is_some_and(|before| {
                        self.range(group[before]).end == self.range(index).start
                    })
                {
                    return (self.range(index).start, false);
                }
                angles -= angles.min(1);
            }
            bounded |= self.is(index, "where");
            if angles == 0 && !bounded && self.is(index, ",") {
                return (self.range(index).end, false);
            }
        }
        let end = group
            .last()
            .map_or(self.text.len(), |&last| self.range(last).end);
        (end, false)
    }

    /// `skipped` gives the ranges of the `#[cfg(test)]` and `#[test]` elements, the open spans and the
    /// ranges of the elements under another `cfg` or a `cfg_attr`. An open span runs from a test element's
    /// start to the end of its group, for a test element whose end is undecided or that starts inside a
    /// list.
    fn skipped(&self) -> (Vec<Range<usize>>, Vec<Range<usize>>, Guards) {
        let (mut tests, mut open, mut guards) = (Vec::new(), Vec::new(), Vec::new());
        for group in self.siblings.values() {
            let holder = group
                .first()
                .and_then(|&index| self.tokens.entries()[index].group());
            let holder_end = holder.map_or(self.text.len(), |holder| self.range(holder).end);
            let statements =
                holder.is_none_or(|holder| self.bracket(holder) == Some(Bracket::Brace));
            for at in 0..group.len() {
                if !self.outer(group, at) {
                    continue;
                }
                let brackets = group[at + 1];
                let mut first = at;
                loop {
                    if first >= 1 && matches!(self.kind(group[first - 1]), Kind::DocComment) {
                        first -= 1;
                    } else if first >= 2 && self.outer(group, first - 2) {
                        first -= 2;
                    } else {
                        break;
                    }
                }
                let starts = statements
                    && (first == 0 || {
                        let before = group[first - 1];
                        self.is(before, ";")
                            || self.bracket(before) == Some(Bracket::Brace)
                            || (self.bracket(before) == Some(Bracket::Square)
                                && first >= 3
                                && self.is(group[first - 2], "!")
                                && self.is(group[first - 3], "#"))
                    });
                let (end, decided) = self.item_end(group, at);
                let range = self.range(group[first]).start..end;
                if self.cfg_test(brackets) {
                    if !(starts && decided) {
                        open.push(range.start..holder_end);
                    }
                    tests.push(range);
                } else if self.cfg_not_test(brackets) || self.cfg_linux(brackets) {
                } else if self.attribute(brackets) == Some("cfg") {
                    guards.push((range, Form::Cfg));
                } else if self.attribute(brackets) == Some("cfg_attr") {
                    guards.push((range, Form::CfgAttr));
                }
            }
        }
        tests.sort_unstable_by_key(|range| range.start);
        open.retain(|span| {
            !tests
                .iter()
                .any(|test| test.start < span.start && span.start < test.end)
        });
        guards.sort_unstable_by_key(|(range, _)| range.start);
        (tests, open, guards)
    }

    fn targets(&self, generated: bool) -> Result<Vec<Target>, (usize, Form)> {
        let (tests, open, guards) = self.skipped();
        let (mut test, mut test_end) = (0, 0);
        let (mut guard, mut guard_end) = (0, None::<(usize, Form)>);
        let mut targets = Vec::new();
        for index in 0..self.tokens.entries().len() {
            let start = self.range(index).start;
            if (self.is(index, "mod")
                || (["include_str", "include_bytes", "include"]
                    .iter()
                    .any(|name| self.named(index, name))
                    && self.bang(index)))
                && open.iter().any(|span| span.contains(&start))
            {
                return Err((self.line(index), Form::Undecided));
            }
            while let Some(range) = tests.get(test).filter(|range| range.start <= start) {
                test_end = test_end.max(range.end);
                test += 1;
            }
            while let Some((range, form)) =
                guards.get(guard).filter(|(range, _)| range.start <= start)
            {
                if guard_end.is_none_or(|(end, _)| range.end > end) {
                    guard_end = Some((range.end, *form));
                }
                guard += 1;
            }
            if start < test_end {
                continue;
            }
            let (group, at) = self.around(index);
            if self.is(index, "#")
                && group.get(at + 1).is_some_and(|&bang| self.is(bang, "!"))
                && let Some(&brackets) = group.get(at + 2)
                && self.bracket(brackets) == Some(Bracket::Square)
                && matches!(self.attribute(brackets), Some("cfg" | "cfg_attr"))
            {
                return Err((self.line(index), Form::Inner));
            }
            let guarded = guard_end
                .filter(|(end, _)| start < *end)
                .map(|(_, form)| form);
            if self.is(index, "mod") {
                // A module under an enclosing element's other `cfg` counts as production;
                // `the_hashed_set_is_the_production_set` reports its file where the name rule or
                // `TEST_ONLY` leaves that file unhashed.
                match self.module(index, generated) {
                    Err((_, Form::Body | Form::Cfg)) if generated => {}
                    target => targets.push(target?),
                }
            } else if self.named(index, "include_str") || self.named(index, "include_bytes") {
                if !self.bang(index) {
                    return Err((self.line(index), Form::Include));
                }
                if let Some(form) = guarded {
                    return Err((self.line(index), form));
                }
                targets.push(self.include(index)?);
            } else if self.named(index, "include") {
                let built = generated
                    && self.bang(index)
                    && group.get(at + 2).is_some_and(|&argument| {
                        self.bracket(argument) == Some(Bracket::Parenthesis)
                            && self.output_path(self.inside(argument))
                    });
                if !built {
                    return Err((self.line(index), Form::Include));
                }
            }
        }
        Ok(targets)
    }

    /// Outside test elements, `paths` returns `(used, inline, segments)` for each path that a `use`
    /// introduces or that a word of `LEADS` leads. `used` is true when a `use` introduces the path.
    /// `inline` names the `mod` items with a body that enclose the path, outermost first. A use group
    /// gives one path for each of its leaves.
    fn paths(&self) -> Vec<(bool, Vec<&'a str>, Vec<&'a str>)> {
        let (tests, _, _) = self.skipped();
        let (mut test, mut test_end) = (0, 0);
        let mut found = Vec::new();
        for index in 0..self.tokens.entries().len() {
            let start = self.range(index).start;
            while let Some(range) = tests.get(test).filter(|range| range.start <= start) {
                test_end = test_end.max(range.end);
                test += 1;
            }
            if start < test_end || !matches!(self.kind(index), Kind::Ident { .. }) {
                continue;
            }
            let (group, at) = self.around(index);
            let visibility = self.tokens.entries()[index].group().is_some_and(|holder| {
                let (around, place) = self.around(holder);
                self.bracket(holder) == Some(Bracket::Parenthesis)
                    && place >= 1
                    && self.is(around[place - 1], "pub")
                    && match self.inside(holder) {
                        [scope] => ["crate", "self", "super"]
                            .iter()
                            .any(|word| self.is(*scope, word)),
                        [first, ..] => self.is(*first, "in"),
                        [] => false,
                    }
            });
            if visibility {
                continue;
            }
            let used = at >= 1 && self.is(group[at - 1], "use");
            let later = at >= 1 && self.is(group[at - 1], "::");
            if !later && (used || LEADS.contains(&self.spelled(index))) {
                let mut inline = Vec::new();
                let mut holder = self.tokens.entries()[index].group();
                while let Some(body) = holder {
                    let (around, place) = self.around(body);
                    if self.bracket(body) == Some(Bracket::Brace)
                        && place >= 2
                        && self.is(around[place - 2], "mod")
                        && matches!(self.kind(around[place - 1]), Kind::Ident { .. })
                    {
                        inline.push(self.spelled(around[place - 1]).trim_start_matches("r#"));
                    }
                    holder = self.tokens.entries()[body].group();
                }
                inline.reverse();
                let mut leaves = Vec::new();
                self.leaves(group, at, Vec::new(), &mut leaves);
                found.extend(leaves.into_iter().map(|path| (used, inline.clone(), path)));
            }
        }
        found
    }

    /// `leaves` reads the path whose first segment stands at `group[at]` behind the segments of `path`,
    /// and pushes it at its end: a segment no `::` follows, a `::` that a `*` or a `<` follows, or each
    /// leaf of a brace group.
    fn leaves(
        &self,
        group: &[usize],
        mut at: usize,
        mut path: Vec<&'a str>,
        found: &mut Vec<Vec<&'a str>>,
    ) {
        loop {
            path.push(self.spelled(group[at]).trim_start_matches("r#"));
            if !group.get(at + 1).is_some_and(|&sign| self.is(sign, "::")) {
                break;
            }
            match group.get(at + 2) {
                Some(&next) if matches!(self.kind(next), Kind::Ident { .. }) => at += 2,
                Some(&next) if self.bracket(next) == Some(Bracket::Brace) => {
                    let inner = self.inside(next);
                    for (place, &leaf) in inner.iter().enumerate() {
                        let first = place == 0 || self.is(inner[place - 1], ",");
                        if first && matches!(self.kind(leaf), Kind::Ident { .. }) {
                            self.leaves(inner, place, path.clone(), found);
                        } else if first {
                            found.push(path.clone());
                        }
                    }
                    return;
                }
                _ => break,
            }
        }
        found.push(path);
    }

    /// `module` reads the declaration whose `mod` is the entry at `index`, with the attributes and the
    /// visibility ahead of it.
    fn module(&self, index: usize, generated: bool) -> Result<Target, (usize, Form)> {
        let line = self.line(index);
        let (group, at) = self.around(index);
        let Some(&name) = group
            .get(at + 1)
            .filter(|&&name| matches!(self.kind(name), Kind::Ident { .. }))
        else {
            return Err((line, Form::Module));
        };
        match group.get(at + 2) {
            Some(&end) if self.is(end, ";") => {}
            Some(&end) if self.bracket(end) == Some(Bracket::Brace) => {
                return Err((line, Form::Body));
            }
            _ => return Err((line, Form::Module)),
        }
        let mut before = at;
        if before >= 2
            && self.bracket(group[before - 1]) == Some(Bracket::Parenthesis)
            && self.is(group[before - 2], "pub")
        {
            before -= 2;
        } else if before >= 1 && self.is(group[before - 1], "pub") {
            before -= 1;
        }
        let mut path = None;
        while before >= 1 {
            if matches!(self.kind(group[before - 1]), Kind::DocComment) {
                before -= 1;
                continue;
            }
            if before < 2 || !self.outer(group, before - 2) {
                break;
            }
            let brackets = group[before - 1];
            if self
                .inside(brackets)
                .first()
                .is_some_and(|&first| self.is(first, "$"))
            {
                return Err((line, Form::Module));
            }
            match self.attribute(brackets) {
                Some("path") => path = Some(self.path(brackets).ok_or((line, Form::Argument))?),
                Some("cfg") if generated && !self.gates_tests(brackets) => {}
                Some("cfg") if self.cfg_linux(brackets) => {}
                Some("cfg") => return Err((line, Form::Cfg)),
                Some("cfg_attr") => return Err((line, Form::CfgAttr)),
                _ => {}
            }
            before -= 2;
        }
        if before >= 1
            && (["$", "*", "+", "?"]
                .iter()
                .any(|sign| self.is(group[before - 1], sign))
                || (before >= 2 && self.is(group[before - 2], "$")))
        {
            return Err((line, Form::Module));
        }
        let name = self.spelled(name).trim_start_matches("r#");
        let directory = parent(self.file);
        let beside = path.is_some();
        let paths = match path {
            Some(path) => vec![joined(directory, path).ok_or((line, Form::Traversal))?],
            None => {
                let base = match self.file.strip_suffix("/mod.rs") {
                    Some(_) => directory,
                    None if self.beside => directory,
                    None => self.file.strip_suffix(".rs").unwrap_or(self.file),
                };
                vec![format!("{base}/{name}.rs"), format!("{base}/{name}/mod.rs")]
            }
        };
        Ok(Target {
            line,
            paths,
            module: true,
            beside,
        })
    }

    /// `gates_tests` holds for `cfg(test)` and for `cfg(all(..))` with `test` as a direct operand.
    fn gates_tests(&self, brackets: usize) -> bool {
        let [cfg, predicate] = self.inside(brackets) else {
            return false;
        };
        if !self.named(*cfg, "cfg") {
            return false;
        }
        match self.inside(*predicate) {
            [test] => self.named(*test, "test"),
            [all, operands] if self.named(*all, "all") => {
                let operands = self.inside(*operands);
                operands.iter().enumerate().any(|(place, &word)| {
                    self.named(word, "test")
                        && (place == 0 || self.is(operands[place - 1], ","))
                        && operands
                            .get(place + 1)
                            .is_none_or(|&next| self.is(next, ","))
                })
            }
            _ => false,
        }
    }

    /// `output_path` holds in `src/judges.rs` for the tokens
    /// `concat!(env!("OUT_DIR"), "/judges.rs")`.
    fn output_path(&self, argument: &[usize]) -> bool {
        let [concat, bang, parts] = argument else {
            return false;
        };
        let [env, mark, name, comma, file] = self.inside(*parts) else {
            return false;
        };
        self.file == "src/judges.rs"
            && self.named(*concat, "concat")
            && self.is(*bang, "!")
            && self.named(*env, "env")
            && self.is(*mark, "!")
            && matches!(self.inside(*name), [name] if self.string(*name) == Some("OUT_DIR"))
            && self.is(*comma, ",")
            && self.string(*file) == Some("/judges.rs")
    }

    fn path(&self, brackets: usize) -> Option<&'a str> {
        match self.inside(brackets) {
            [name, sign, literal] if self.named(*name, "path") && self.is(*sign, "=") => {
                self.string(*literal)
            }
            _ => None,
        }
    }

    fn include(&self, index: usize) -> Result<Target, (usize, Form)> {
        let line = self.line(index);
        let (group, at) = self.around(index);
        let argument = group
            .get(at + 2)
            .filter(|&&brackets| self.bracket(brackets).is_some())
            .and_then(|&brackets| match self.inside(brackets) {
                [literal] => self.string(*literal),
                _ => None,
            })
            .ok_or((line, Form::Argument))?;
        Ok(Target {
            line,
            paths: vec![joined(parent(self.file), argument).ok_or((line, Form::Traversal))?],
            module: false,
            beside: false,
        })
    }
}

/// The words that lead a path `reach` follows: the crate's root under its two names, the file's own
/// module and the one above it, and the tools' table.
const LEADS: [&str; 5] = ["crate", "kestrike_tools", "self", "super", "tools"];

/// The module file whose children the build script's listing declares; `reach` takes it alone.
const TABLE: &str = "src/tools/mod.rs";

/// `module_of` gives the module path of a file under `src/`: `src/a/b.rs` and `src/a/b/mod.rs` are
/// `a::b`, and the library's and the binary's roots are the empty path.
fn module_of(file: &str) -> Option<Vec<&str>> {
    let inner = file.strip_prefix("src/")?.strip_suffix(".rs")?;
    let mut parts: Vec<&str> = inner.split('/').collect();
    if parts.last() == Some(&"mod") || inner == "lib" || inner == "main" {
        parts.pop();
    }
    Some(parts)
}

/// For a nonempty `path`, `module_file` returns the first file `read` finds: `src/<path>.rs`, then
/// `src/<path>/mod.rs`. For the empty `path` it returns `src/lib.rs` unconditionally.
fn module_file<S: AsRef<str>>(
    path: &[S],
    read: &dyn Fn(&str) -> Option<Vec<u8>>,
) -> Option<String> {
    if path.is_empty() {
        return Some("src/lib.rs".to_owned());
    }
    let parts: Vec<&str> = path.iter().map(AsRef::as_ref).collect();
    let base = format!("src/{}", parts.join("/"));
    [format!("{base}.rs"), format!("{base}/mod.rs")]
        .into_iter()
        .find(|file| read(file).is_some())
}

/// A path of [`Walk::paths`] with owned words: whether a `use` introduces it, the `mod` items with a
/// body around it, and its segments.
type Spelled = (bool, Vec<String>, Vec<String>);

/// `spelled_paths` reads `file` through `read` and returns what [`Walk::paths`] gives for it.
fn spelled_paths(
    file: &str,
    read: &dyn Fn(&str) -> Option<Vec<u8>>,
) -> Result<Vec<Spelled>, String> {
    let bytes = read(file).ok_or_else(|| format!("{file}: no file"))?;
    let text = String::from_utf8(bytes).map_err(|_| format!("{file}: no UTF-8"))?;
    let tokens = rust_tokens::read(&text)
        .map_err(|refused| format!("{file}:{}: the file does not lex", refused.line()))?;
    let owned = |words: Vec<&str>| words.into_iter().map(str::to_owned).collect();
    Ok(Walk::new(file, false, &text, &tokens)
        .paths()
        .into_iter()
        .map(|(used, inline, path)| (used, owned(inline), owned(path)))
        .collect())
}

/// `placed` resolves `path`, spelled in a file of the module `from`, to the modules it reaches, each
/// with whether the path reaches the module's whole tree. The path's leading segments name modules
/// while `read` finds a file for them. The first segment that names no module is an item of the last
/// module: when `depth < 8` and the module's file differs from `TABLE`, `placed` follows the `use`
/// paths of that file with two segments or more that end in the item. If any resolves to modules, the
/// path reaches those modules and the module's file alone; otherwise it reaches the module's whole
/// tree. A path that starts with an unresolved unqualified name, or that resolves to `from`, reaches
/// nothing. When `from` is nonempty, `placed` returns an error for a path that resolves to an item of
/// the crate's root.
fn placed(
    from: &[&str],
    path: &[String],
    read: &dyn Fn(&str) -> Option<Vec<u8>>,
    depth: usize,
) -> Result<Vec<(Vec<String>, bool)>, String> {
    let own: Vec<String> = from.iter().map(|part| (*part).to_owned()).collect();
    let child =
        |word: &String| module_file(&[own.as_slice(), std::slice::from_ref(word)].concat(), read);
    let first = path[0].as_str();
    let rooted = matches!(first, "crate" | "kestrike_tools")
        || (first == "tools" && child(&path[0]).is_none());
    let led = rooted || matches!(first, "self" | "super");
    let mut module = if rooted { Vec::new() } else { own.clone() };
    let mut at = usize::from(matches!(first, "crate" | "kestrike_tools"));
    while led
        && path
            .get(at)
            .is_some_and(|word| word == "self" || word == "super")
    {
        if path[at] == "super" && module.pop().is_none() {
            return Err(format!(
                "{}: the path climbs above the crate's root",
                path.join("::")
            ));
        }
        at += 1;
    }
    let start = module.len();
    let mut item = None;
    for word in path[at..].iter().filter(|word| *word != "self") {
        let next = [module.as_slice(), std::slice::from_ref(word)].concat();
        if module_file(&next, read).is_none() {
            item = Some(word);
            break;
        }
        module = next;
    }
    let named = led || module.len() > start;
    // `placed` attributes the path of a `mod` item with a body to the module of the enclosing file.
    let mut home = own.clone();
    for inline in [&mut module, &mut home] {
        while !inline.is_empty() && module_file(inline, read).is_none() {
            inline.pop();
        }
    }
    if !named || module == home {
        return Ok(Vec::new());
    }
    if module.is_empty() {
        return match item {
            Some(_) => Err(format!(
                "{}: the path names an item of the crate's root",
                path.join("::")
            )),
            None => Ok(Vec::new()),
        };
    }
    let file = module_file(&module, read).expect("each placed module has a file");
    if let Some(item) = item.filter(|_| depth < 8 && file != TABLE) {
        let inner: Vec<&str> = module.iter().map(String::as_str).collect();
        let mut through = Vec::new();
        for (used, inline, named) in spelled_paths(&file, read)? {
            if used && inline.is_empty() && named.len() > 1 && named.last() == Some(item) {
                through.extend(placed(&inner, &named, read, depth + 1)?);
            }
        }
        if !through.is_empty() {
            through.push((module, false));
            return Ok(through);
        }
    }
    Ok(vec![(module, true)])
}

/// `reach` returns the files of `alone`, the module trees whose root files are `roots`, and each module
/// tree a path of a walked file reaches, with the file of each nonroot ancestor of a reached module.
/// It walks a tree as `production_from` does and takes [`TABLE`] alone.
fn reach(
    roots: &[String],
    alone: &[&str],
    read: &dyn Fn(&str) -> Option<Vec<u8>>,
) -> Result<BTreeSet<String>, String> {
    let mut files: BTreeSet<String> = alone.iter().map(|file| (*file).to_owned()).collect();
    let mut trees = roots.to_vec();
    let (mut walked, mut read_for_paths) = (BTreeSet::new(), BTreeSet::new());
    while let Some(root) = trees.pop() {
        if !walked.insert(root.clone()) {
            continue;
        }
        let tree = if root == TABLE {
            BTreeSet::from([root])
        } else {
            production_from(root, true, read).map_err(|refusal| refusal.to_string())?
        };
        for file in tree {
            files.insert(file.clone());
            if file == TABLE || !file.ends_with(".rs") || !read_for_paths.insert(file.clone()) {
                continue;
            }
            let Some(module) = module_of(&file) else {
                continue;
            };
            for (_, inline, path) in spelled_paths(&file, read)? {
                let from: Vec<&str> = module
                    .iter()
                    .copied()
                    .chain(inline.iter().map(String::as_str))
                    .collect();
                let targets =
                    placed(&from, &path, read, 0).map_err(|fault| format!("{file}: {fault}"))?;
                for (target, whole) in targets {
                    for depth in 1..=target.len() {
                        let above = module_file(&target[..depth], read)
                            .expect("a placed module has a file");
                        if whole && depth == target.len() {
                            trees.push(above);
                        } else {
                            files.insert(above);
                        }
                    }
                }
            }
        }
    }
    Ok(files)
}

#[test]
fn frozen_paths_cover_the_validator_sources_and_build_inputs() {
    let roots = ["src/main.rs", "src/tools/chaos_validate_contract.rs"].map(str::to_owned);
    let sources = reach(
        &roots,
        &["Cargo.toml", "build.rs", "src/lib.rs", TABLE],
        &checkout,
    )
    .expect("validator source paths");
    let project =
        fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../chaos/project.yaml"))
            .expect("the project file");
    let frozen =
        kestrike_tools::chaos_contract::yaml_list(&Text::from(project), "frozen_paths", None);
    let mut paths: Vec<_> = sources
        .into_iter()
        .map(|s| format!("crates/kestrike-tools/{s}"))
        .collect();
    paths.extend(
        [
            ".cargo/config.toml",
            ".github/workflows/agent-checks.yml",
            "Cargo.lock",
            "Cargo.toml",
            "scripts/tool.sh",
        ]
        .map(str::to_owned),
    );
    let missing: Vec<_> = paths
        .into_iter()
        .filter(|p| !kestrike_tools::chaos_contract::under(&Text::from(p.as_str()), &frozen))
        .collect();
    assert!(missing.is_empty(), "unfrozen sources: {missing:?}");
}

/// The files of the package that the two chaos judges hash: what the three chaos libraries, the tool
/// roots `tools` and the roots `src/main.rs` and `src/judges.rs` reach, plus `build.rs`, `TABLE`, the
/// package's manifest and the crate's root.
fn chaos_reach(
    read: &dyn Fn(&str) -> Option<Vec<u8>>,
    tools: &[String],
) -> Result<BTreeSet<String>, String> {
    let mut roots: Vec<String> = ["chaos_contract", "chaos_harness", "chaos_judges"]
        .iter()
        .map(|library| format!("src/{library}/mod.rs"))
        .collect();
    roots.push("src/main.rs".to_owned());
    roots.push("src/judges.rs".to_owned());
    roots.extend(tools.iter().cloned());
    reach(
        &roots,
        &["Cargo.toml", "build.rs", "src/lib.rs", TABLE],
        read,
    )
}

/// The build inputs above the package's directory that the two chaos judges hash, as the build
/// script's list `CHAOS_INPUTS` spells them.
const INPUTS: [&str; 5] = [
    "../../.cargo/config.toml",
    "../../.github/workflows/agent-checks.yml",
    "../../Cargo.lock",
    "../../Cargo.toml",
    "../../scripts/tool.sh",
];

fn parent(file: &str) -> &str {
    file.rsplit_once('/').map_or("", |(directory, _)| directory)
}

/// `joined` skips `.` components of `relative`, and each `..` removes the preceding ordinary component; a
/// `..` above the package's directory stays in the path. `joined` returns an absolute `relative` unchanged,
/// and `None` where a `..` removes a component that begins with `.`, or where the path climbs above the
/// first two components of `directory` and ends under them.
fn joined(directory: &str, relative: &str) -> Option<String> {
    if relative.starts_with('/') {
        return Some(relative.to_owned());
    }
    let mut parts: Vec<&str> = directory
        .split('/')
        .filter(|part| !part.is_empty())
        .collect();
    let root = parts.iter().take(2).copied().collect::<Vec<_>>();
    let mut climbed = false;
    for part in relative.split('/') {
        match part {
            "" | "." => {}
            ".." if parts.last().is_some_and(|last| *last != "..") => {
                if parts.pop().is_some_and(|last| last.starts_with('.')) {
                    return None;
                }
                climbed |= parts.len() < root.len();
            }
            _ => parts.push(part),
        }
    }
    if climbed && parts.starts_with(&root) {
        return None;
    }
    Some(parts.join("/"))
}

fn checkout(path: &str) -> Option<Vec<u8>> {
    use std::io::Read;
    use std::os::unix::fs::OpenOptionsExt;
    let opened = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(Path::new(env!("CARGO_MANIFEST_DIR")).join(path));
    let mut file = match opened {
        Ok(file) => file,
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            return None;
        }
        Err(error) => panic!("{path}: {error}"),
    };
    let metadata = file
        .metadata()
        .unwrap_or_else(|error| panic!("{path}: {error}"));
    assert!(
        metadata.is_file(),
        "{path}: neither a regular file nor absent, which stops the build script"
    );
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)
        .unwrap_or_else(|error| panic!("{path}: {error}"));
    Some(bytes)
}

/// `hashed_by_name` holds for the names the build script hashes ahead of its lists `TEST_ONLY` and
/// `PRODUCTION`.
fn hashed_by_name(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    (name.ends_with(".rs") || name.ends_with(".json"))
        && !["_tests.rs", "_support.rs", "_recorded.json"]
            .iter()
            .any(|ending| name.ends_with(ending))
        && !(name.starts_with("recorded") && name.ends_with(".json"))
}

/// `listed` pushes onto `files` the path under `prefix` of each regular file named `*.rs` or `*.json` of
/// `directory` at every depth, and onto `others` a fault for each entry that is neither a regular file nor
/// a directory and for each file the name rule hashes whose path is no UTF-8, passing over names that
/// begin with `.` as the build script does. `exact` holds where `prefix` spells the directory's bytes.
fn listed(
    directory: &Path,
    prefix: &str,
    exact: bool,
    files: &mut Vec<String>,
    others: &mut Vec<String>,
) {
    let entries = fs::read_dir(directory).unwrap_or_else(|error| panic!("{prefix}: {error}"));
    let mut names: Vec<_> = entries
        .map(|entry| {
            entry
                .unwrap_or_else(|error| panic!("{prefix}: {error}"))
                .file_name()
        })
        .collect();
    names.sort_unstable();
    for name in names {
        let bytes = name.as_encoded_bytes();
        if bytes.starts_with(b".") {
            continue;
        }
        let candidate = bytes.ends_with(b".rs") || bytes.ends_with(b".json");
        let (at, path) = (
            directory.join(&name),
            format!("{prefix}/{}", name.to_string_lossy()),
        );
        let kind = match fs::symlink_metadata(&at) {
            Ok(metadata) => metadata.file_type(),
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => panic!("{path}: {error}"),
        };
        let exact = exact && name.to_str().is_some();
        if kind.is_dir() {
            listed(&at, &path, exact, files, others);
        } else if !kind.is_file() {
            others.push(format!(
                "{path}: neither a regular file nor a directory, which stops the build script"
            ));
        } else if !exact && hashed_by_name(&path) {
            others.push(format!(
                "{path}: a hashed path of no UTF-8, which stops the build script"
            ));
        } else if candidate && exact {
            files.push(path);
        }
    }
}

/// `faults` names each path that one of `walked` and `hashed` holds alone, and each file of `listed` that
/// `hashed` leaves out though its name and `test_only` leave it hashed, as a build that ran before the
/// file was added gives; each fault ends with the change that puts it right.
fn faults(
    judge: &str,
    walked: &BTreeSet<String>,
    hashed: &BTreeSet<String>,
    listed: &[String],
    test_only: &[&str],
) -> Vec<String> {
    let mut faults = Vec::new();
    for path in walked.difference(hashed) {
        let inside = path.strip_prefix(&format!("src/{judge}/"));
        let fix = if inside.is_none() {
            "move it into the judge's directory"
        } else if inside.is_some_and(|inside| inside.split('/').any(|part| part.starts_with('.'))) {
            "rename each component of its path that begins with `.`"
        } else if !hashed_by_name(path) {
            "put it on PRODUCTION"
        } else if test_only.contains(&path.as_str()) {
            "take it off TEST_ONLY"
        } else {
            "update the time of the declaring file with `touch` and build again; on a gate host the \
             build directory of the tools crate is cleaned"
        };
        faults.push(format!(
            "{path}: the declarations reach it and the build script leaves it out; {fix}"
        ));
    }
    for path in hashed.difference(walked) {
        let fix = if hashed_by_name(path) {
            "put it on TEST_ONLY"
        } else {
            "take it off PRODUCTION"
        };
        faults.push(format!(
            "{path}: the build script hashes it and no production declaration reaches it; {fix}"
        ));
    }
    for path in listed {
        if !hashed.contains(path)
            && !walked.contains(path)
            && hashed_by_name(path)
            && !test_only.contains(&path.as_str())
        {
            faults.push(format!(
                "{path}: the build script hashes it at its next run and no production declaration \
                 reaches it; put it on TEST_ONLY"
            ));
        }
    }
    faults
}

fn rooted(directory: &str) -> Result<(), String> {
    let package = Path::new(env!("CARGO_MANIFEST_DIR"));
    for directory in ["src", directory] {
        if !fs::symlink_metadata(package.join(directory)).is_ok_and(|metadata| metadata.is_dir()) {
            return Err(format!(
                "{directory}: no directory, which stops the build script"
            ));
        }
    }
    Ok(())
}

#[test]
fn the_hashed_set_is_the_production_set() {
    let package = Path::new(env!("CARGO_MANIFEST_DIR"));
    let (mut found, mut every, mut others) = (Vec::new(), Vec::new(), Vec::new());
    for judge in NAMES {
        let directory = format!("src/{judge}");
        if let Err(fault) = rooted(&directory) {
            found.push(fault);
            continue;
        }
        let walked = production(judge, &checkout).unwrap_or_else(|refusal| panic!("{refusal}"));
        let hashed: BTreeSet<String> = judges::files(judge)
            .expect("each name of NAMES has files")
            .iter()
            .filter(|path| path.starts_with(&format!("{directory}/")))
            .map(|path| (*path).to_owned())
            .collect();
        let mut files = Vec::new();
        listed(
            &package.join(&directory),
            &directory,
            true,
            &mut files,
            &mut others,
        );
        found.extend(faults(judge, &walked, &hashed, &files, judges::TEST_ONLY));
        every.extend(files);
    }
    found.extend(others);
    for path in judges::TEST_ONLY {
        if !every.iter().any(|listed| listed == path) {
            found.push(format!(
                "{path}: no file of a judge's directory; take it off TEST_ONLY"
            ));
        }
    }
    assert!(found.is_empty(), "{}", found.join("\n"));
}

#[test]
fn each_fault_names_the_change_that_puts_it_right() {
    let set = |paths: &[&str]| -> BTreeSet<String> {
        paths.iter().map(|path| (*path).to_owned()).collect()
    };
    let walked = set(&[
        "src/j/mod.rs",
        "src/j/.gen/table.rs",
        "src/j/.gen/table_tests.rs",
        "src/j/.hidden.json",
        "src/j/late.rs",
        "src/j/moved.rs",
        "src/j/recorded_rows.json",
        "src/other/x.rs",
    ]);
    let hashed = set(&[
        "src/j/mod.rs",
        "src/j/helper.rs",
        "src/j/rows_recorded.json",
    ]);
    let listed: Vec<String> = [
        "src/j/mod.rs",
        "src/j/copy.rs",
        "src/j/fixture.json",
        "src/j/keep_tests.rs",
        "src/j/late.rs",
    ]
    .map(str::to_owned)
    .to_vec();
    let test_only = ["src/j/fixture.json", "src/j/moved.rs"];
    let reached = "the declarations reach it and the build script leaves it out";
    let unreached = "the build script hashes it and no production declaration reaches it";
    let hidden = "rename each component of its path that begins with `.`";
    assert_eq!(
        faults("j", &walked, &hashed, &listed, &test_only),
        [
            format!("src/j/.gen/table.rs: {reached}; {hidden}"),
            format!("src/j/.gen/table_tests.rs: {reached}; {hidden}"),
            format!("src/j/.hidden.json: {reached}; {hidden}"),
            format!(
                "src/j/late.rs: {reached}; update the time of the declaring file with `touch` and \
                 build again; on a gate host the build directory of the tools crate is cleaned"
            ),
            format!("src/j/moved.rs: {reached}; take it off TEST_ONLY"),
            format!("src/j/recorded_rows.json: {reached}; put it on PRODUCTION"),
            format!("src/other/x.rs: {reached}; move it into the judge's directory"),
            format!("src/j/helper.rs: {unreached}; put it on TEST_ONLY"),
            format!("src/j/rows_recorded.json: {unreached}; take it off PRODUCTION"),
            "src/j/copy.rs: the build script hashes it at its next run and no production \
             declaration reaches it; put it on TEST_ONLY"
                .to_owned(),
        ]
    );
    let same = set(&["src/j/mod.rs", "src/j/copy.rs", "src/j/late.rs"]);
    assert_eq!(
        faults("j", &same, &same, &listed, &test_only),
        Vec::<String>::new()
    );
}

/// `lines_of` applies `str::lines` semantics to byte slices.
fn lines_of(text: &[u8]) -> Vec<&[u8]> {
    let wholes = text.split_inclusive(|byte| *byte == b'\n');
    wholes
        .map(|whole| match whole.strip_suffix(b"\n") {
            Some(line) => line.strip_suffix(b"\r").unwrap_or(line),
            None => whole,
        })
        .collect()
}

/// `trimmed` applies `str::trim_matches` semantics to byte slices, with each byte of `ends`.
fn trimmed<'t>(text: &'t [u8], ends: &[u8]) -> &'t [u8] {
    let kept = |byte: &u8| !ends.contains(byte);
    let start = text.iter().position(kept).unwrap_or(text.len());
    let end = text.iter().rposition(kept).map_or(start, |end| end + 1);
    &text[start..end]
}

fn starts_of(lines: &[&[u8]]) -> Vec<usize> {
    (0..lines.len())
        .filter(|at| lines[*at] == b"[[package]]")
        .collect()
}

fn entries_of(lock: &[u8]) -> usize {
    starts_of(&lines_of(lock)).len()
}

fn displayed(line: &[u8]) -> String {
    let line = line.strip_suffix(b"\n").unwrap_or(line);
    line.escape_ascii().to_string()
}

/// `closure_of` derives the lock file's closure of the tools package by a reading of its own:
/// each entry runs from a line `[[package]]` to the line ahead of the next blank line, the
/// `version` line is the one ahead of the first entry, and the closure holds each entry the
/// tools package's entry reaches through its quoted dependency lines.
fn closure_of(lock: &[u8]) -> (Vec<u8>, Vec<(String, String)>) {
    let lines = lines_of(lock);
    let starts = starts_of(&lines);
    let blocks: Vec<&[&[u8]]> = starts
        .iter()
        .map(|start| {
            let behind = &lines[*start..];
            let length = behind.iter().position(|line| line.is_empty());
            &behind[..length.unwrap_or(behind.len())]
        })
        .collect();
    fn field<'l>(block: &[&'l [u8]], key: &[u8]) -> Option<&'l [u8]> {
        let line = block.iter().find_map(|line| line.strip_prefix(key));
        line.map(|rest| trimmed(rest, b"\""))
    }
    let entries: Vec<_> = blocks
        .iter()
        .enumerate()
        .map(|(at, block)| {
            let name = field(block, b"name = ").expect("an entry has a name");
            let version = field(block, b"version = ").expect("an entry has a version");
            (at, name, version, field(block, b"source = "))
        })
        .collect();
    let named = |string: &[u8]| {
        let words: Vec<&[u8]> = string.split(|byte| *byte == b' ').collect();
        let matches: Vec<usize> = entries
            .iter()
            .filter(|(_, name, version, source)| {
                *name == words[0]
                    && words.get(1).is_none_or(|word| version == word)
                    && words
                        .get(2)
                        .is_none_or(|word| *source == Some(trimmed(word, b"()")))
            })
            .map(|(at, ..)| *at)
            .collect();
        assert_eq!(matches.len(), 1, "{}: one entry", string.escape_ascii());
        matches[0]
    };
    let mut reached = BTreeSet::from([named(b"kestrike-tools")]);
    let mut pending: Vec<usize> = reached.iter().copied().collect();
    while let Some(at) = pending.pop() {
        let listed = blocks[at]
            .iter()
            .filter_map(|line| line.strip_prefix(b" \""));
        for mut string in listed {
            while let Some(shorter) = string.strip_suffix(b"\",") {
                string = shorter;
            }
            let next = named(string);
            if reached.insert(next) {
                pending.push(next);
            }
        }
    }
    let ahead = &lines[..starts.first().copied().unwrap_or(lines.len())];
    let version = ahead.iter().find(|line| line.starts_with(b"version = "));
    let mut text = [
        version.expect("the lock file's version line"),
        b"\n".as_slice(),
    ]
    .concat();
    let mut packages = Vec::new();
    for (at, name, version, _) in &entries {
        if reached.contains(at) {
            text.push(b'\n');
            text.extend_from_slice(&blocks[*at].join(&b'\n'));
            text.push(b'\n');
            let [name, version] = [name, version].map(|text| String::from_utf8_lossy(text));
            packages.push((name.into_owned(), version.into_owned()));
        }
    }
    (text, packages)
}

fn pin(line: &[u8]) -> Option<&[u8]> {
    let blank = |byte: &u8| matches!(byte, b' ' | b'\t');
    let start = line
        .iter()
        .position(|byte| !blank(byte))
        .unwrap_or(line.len());
    let value = line[start..].strip_prefix(b"STABLE: \"")?;
    let end = value.iter().position(|byte| *byte == b'"');
    Some(&value[..end.filter(|end| *end > 0)?])
}

fn pin_lines(workflow: &[u8]) -> Vec<&[u8]> {
    let ends = |byte: &u8| matches!(byte, b'\n' | b'\r');
    let lines = workflow.split(ends);
    lines.filter(|line| pin(line).is_some()).collect()
}

/// `pin_line_of` gives the workflow's line that starts, behind spaces and tabs, with
/// `STABLE: "`, and a line feed. It gives `None` where the pin, the text up to the next `"`,
/// holds a character outside `!` to `~`.
fn pin_line_of(workflow: &[u8]) -> Option<Vec<u8>> {
    let lines = pin_lines(workflow);
    let shown: Vec<_> = lines.iter().map(|line| displayed(line)).collect();
    assert_eq!(lines.len(), 1, "one line with a pin: {shown:?}");
    pin(lines[0])?
        .iter()
        .all(u8::is_ascii_graphic)
        .then(|| [lines[0], b"\n"].concat())
}

/// `projected` names the two build inputs a digest holds as a projection, by the case's own list.
fn projected(path: &str) -> Option<Input> {
    match path {
        "../../.github/workflows/agent-checks.yml" => Some(Input::Pin),
        "../../Cargo.lock" => Some(Input::Lock),
        _ => None,
    }
}

/// `hashed` gives the SHA-256 that a digest line holds for `path`: of `bytes`, or of what
/// `closure_of` or `pin_line_of` derives from them for a path `projected` names. It holds
/// `Input::sha256` to that derivation.
fn hashed(path: &str, bytes: &[u8]) -> String {
    let Some(input) = projected(path) else {
        return hexdigest(bytes);
    };
    let derived = match input {
        Input::Lock => closure_of(bytes).0,
        Input::Pin => pin_line_of(bytes).unwrap_or_else(|| panic!("{path}: the pin's bytes")),
    };
    let digest = input
        .sha256(bytes)
        .unwrap_or_else(|refused| panic!("{path}: line {}: {}", refused.line(), refused.reason()));
    let shared: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    assert_eq!(shared, hexdigest(&derived), "{path}");
    shared
}

fn digest_of(files: &[(&str, Vec<u8>)]) -> String {
    let lines: String = files
        .iter()
        .map(|(path, bytes)| format!("{}  {path}\n", hashed(path, bytes)))
        .collect();
    hexdigest(lines.as_bytes())
}

#[test]
fn the_digest_of_two_files_is_what_sha256sum_printed() {
    let files = [
        ("src/j/a.rs", b"a\n".to_vec()),
        ("src/j/b.json", b"{}".to_vec()),
    ];
    assert_eq!(
        digest_of(&files),
        "7ac10900ed47b97725770e13ffa79a627df7b8083174982546755fdb6efd92d9"
    );
}

#[test]
fn each_digest_is_derived_again_from_the_checkout() {
    for judge in NAMES {
        rooted(&format!("src/{judge}")).unwrap_or_else(|fault| panic!("{fault}"));
        let files: Vec<(&str, Vec<u8>)> = judges::files(judge)
            .expect("each name of NAMES has files")
            .iter()
            .map(|path| {
                (
                    *path,
                    checkout(path).unwrap_or_else(|| panic!("{path} is a file")),
                )
            })
            .collect();
        assert_eq!(
            judges::digest(judge),
            Some(digest_of(&files).as_str()),
            "{judge}"
        );
    }
}

#[test]
fn the_table_names_each_judge_with_ordered_paths() {
    assert_eq!(
        NAMES,
        [
            "acceptance",
            "chaos_harness",
            "chaos_judges",
            "control_text",
            "hardware_lane",
            "hit_gate",
            "judge_quint",
            "kani",
            "measurement_frame",
            "readiness",
            "recovery_packages",
            "scan_barriers",
            "scan_tag_compare",
            "selector",
            "sizing_worksheet",
            "test_run",
            "tla_check",
            "verify_receipts",
        ]
    );
    for judge in NAMES {
        let digest = judges::digest(judge).expect("each name of NAMES has a digest");
        assert!(
            digest.len() == 64
                && digest
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)),
            "{judge}: {digest}"
        );
        let files = judges::files(judge).expect("each name of NAMES has files");
        let prefix = format!("src/{judge}/");
        let (directories, shared) =
            judges::shared(judge).expect("each name of NAMES shares or not");
        let inputs = judges::inputs(judge).expect("each name of NAMES has inputs or none");
        assert_eq!(
            directories.is_empty() && shared.is_empty() && inputs.is_empty(),
            !judges::SHARING.contains(&judge),
            "{judge}"
        );
        assert_eq!(
            inputs,
            if judges::SHARING.contains(&judge) {
                INPUTS.as_slice()
            } else {
                &[]
            },
            "{judge}"
        );
        assert!(
            files.iter().all(|path| path.starts_with(&prefix)
                || shared.contains(path)
                || inputs.contains(path)
                || directories
                    .iter()
                    .any(|directory| path.starts_with(&format!("{directory}/")))),
            "{judge}: {files:?}"
        );
        assert!(
            shared.iter().chain(inputs).all(|path| files.contains(path)),
            "{judge}: {files:?}"
        );
        assert!(
            files.iter().all(|path| !path.contains(['\\', '\n', '\r'])),
            "{judge}: {files:?}"
        );
        assert!(
            files
                .windows(2)
                .all(|pair| pair[0].as_bytes() < pair[1].as_bytes()),
            "{judge}: {files:?}"
        );
    }
    for other in [
        "",
        "gameday",
        "tools",
        "Selector",
        "selector/",
        "src/selector",
    ] {
        assert_eq!(judges::digest(other), None, "{other:?}");
        assert_eq!(judges::files(other), None, "{other:?}");
        assert_eq!(judges::inputs(other), None, "{other:?}");
        assert_eq!(judges::absent(other), None, "{other:?}");
    }
    for judge in NAMES {
        let absent = judges::absent(judge).expect("each name of NAMES has the list");
        if judges::SHARING.contains(&judge) {
            assert_eq!(absent, ["../../.cargo/config"], "{judge}");
            assert_eq!(judges::below_top(absent[0]), ".cargo/config");
        } else {
            assert!(absent.is_empty(), "{judge}");
        }
    }
}

/// `files` holds texts under `src/j/`; `outcome` holds the walked paths relative to that root, or the
/// refused file, line and form. A refusal's `control` names a row whose tree replaces the refused form with
/// one that `production` walks.
struct Row {
    name: &'static str,
    files: &'static [(&'static str, &'static [u8])],
    outcome: Result<&'static [&'static str], (&'static str, usize, Form)>,
    control: Option<&'static str>,
}

const ROWS: &[Row] = &[
    Row {
        name: "a module beside mod.rs as a file or a directory",
        files: &[("mod.rs", b"mod a;\npub mod b;\n"), ("a.rs", b""), ("b/mod.rs", b"")],
        outcome: Ok(&["mod.rs", "a.rs", "b/mod.rs"]),
        control: None,
    },
    Row {
        name: "a module declared in a file stands in the directory of that file's name",
        files: &[
            ("mod.rs", b"mod f;\n"),
            ("f.rs", b"mod x;\npub(crate) mod y;\n"),
            ("f/x.rs", b""),
            ("f/y/mod.rs", b""),
            ("x.rs", b""),
        ],
        outcome: Ok(&["mod.rs", "f.rs", "f/x.rs", "f/y/mod.rs"]),
        control: None,
    },
    Row {
        name: "a path literal stands beside the declaring file",
        files: &[
            ("mod.rs", b"mod f;\n"),
            ("f.rs", b"#[path = \"g.rs\"]\nmod x;\n/// y\n#[path = r\"./sub/../h.rs\"]\npub mod y;\n"),
            ("g.rs", b""),
            ("h.rs", b""),
            ("sub/kept.rs", b""),
        ],
        outcome: Ok(&["mod.rs", "f.rs", "g.rs", "h.rs"]),
        control: None,
    },
    Row {
        name: "a file that #[path] names declares its modules beside itself",
        files: &[
            ("mod.rs", b"#[path = \"g.rs\"]\nmod x;\n"),
            ("g.rs", b"mod y;\n"),
            ("y.rs", b""),
            ("g/y.rs", b""),
        ],
        outcome: Ok(&["mod.rs", "g.rs", "y.rs"]),
        control: None,
    },
    Row {
        name: "a mod.rs and a file below the root resolve against their own directory",
        files: &[
            ("mod.rs", b"mod b;\n"),
            ("b/mod.rs", b"mod c;\nmod x;\n"),
            ("b/c.rs", b""),
            ("b/x.rs", b"const D: &str = include_str!(\"d.json\");\n"),
            ("b/d.json", b""),
            ("c.rs", b""),
            ("d.json", b""),
        ],
        outcome: Ok(&["mod.rs", "b/mod.rs", "b/c.rs", "b/x.rs", "b/d.json"]),
        control: None,
    },
    Row {
        name: "a file reached by an include first is walked as the module it is declared as",
        files: &[
            ("mod.rs", b"const A: &str = include_str!(\"a.rs\");\nmod a;\n"),
            ("a.rs", b"mod b;\n"),
            ("a/b.rs", b""),
        ],
        outcome: Ok(&["mod.rs", "a.rs", "a/b.rs"]),
        control: None,
    },
    Row {
        name: "an = inside angle brackets ends no item under cfg(test) early",
        files: &[
            ("mod.rs", b"#[cfg(test)]\nfn t() -> impl Iterator<Item = u8> {}\nmod a;\n"),
            ("a.rs", b""),
        ],
        outcome: Ok(&["mod.rs", "a.rs"]),
        control: None,
    },
    Row {
        name: "a let under cfg(test) ends at its semicolon",
        files: &[
            ("mod.rs", b"fn f() {\n    #[cfg(test)]\n    let t = S {}.len() + include_str!(\"t.json\").len();\n}\n"),
            ("t.json", b""),
        ],
        outcome: Ok(&["mod.rs"]),
        control: None,
    },
    Row {
        name: "an if let under cfg(test) beside an include",
        files: &[
            ("mod.rs", b"fn f() {\n    #[cfg(test)]\n    if let Some(h) = HOOK.take() { h(); }\n    let rows = include_str!(\"rows_recorded.json\");\n}\n"),
            ("rows_recorded.json", b""),
        ],
        outcome: Err(("mod.rs", 4, Form::Undecided)),
        control: Some("the same if let without cfg(test)"),
    },
    Row {
        name: "the same if let without cfg(test)",
        files: &[
            ("mod.rs", b"fn f() {\n    if let Some(h) = HOOK.take() { h(); }\n    let rows = include_str!(\"rows_recorded.json\");\n}\n"),
            ("rows_recorded.json", b""),
        ],
        outcome: Ok(&["mod.rs", "rows_recorded.json"]),
        control: None,
    },
    Row {
        name: "an if and its else under cfg(test) beside an include",
        files: &[
            ("mod.rs", b"fn f() {\n    #[cfg(test)]\n    if a {} else if b {} else { include_str!(\"t.json\"); }\n    include_str!(\"a.json\");\n}\n"),
            ("a.json", b""),
            ("t.json", b""),
        ],
        outcome: Err(("mod.rs", 3, Form::Undecided)),
        control: Some("the same if and its else without cfg(test)"),
    },
    Row {
        name: "the same if and its else without cfg(test)",
        files: &[
            ("mod.rs", b"fn f() {\n    if a {} else if b {} else { include_str!(\"t.json\"); }\n    include_str!(\"a.json\");\n}\n"),
            ("a.json", b""),
            ("t.json", b""),
        ],
        outcome: Ok(&["mod.rs", "a.json", "t.json"]),
        control: None,
    },
    Row {
        name: "a field and a match arm under cfg(test) beside includes",
        files: &[
            ("mod.rs", b"fn f(k: K) -> usize {\n    let s = S {\n        #[cfg(test)]\n        t: include_bytes!(\"t.bin\"),\n        p: include_bytes!(\"p.bin\"),\n    };\n    match k {\n        #[cfg(test)]\n        K::A => include_str!(\"t.json\").len(),\n        K::B => include_str!(\"p.json\").len(),\n    }\n}\n"),
            ("p.bin", b""),
            ("p.json", b""),
            ("t.bin", b""),
            ("t.json", b""),
        ],
        outcome: Err(("mod.rs", 4, Form::Undecided)),
        control: Some("the same field and match arm without cfg(test)"),
    },
    Row {
        name: "the same field and match arm without cfg(test)",
        files: &[
            ("mod.rs", b"fn f(k: K) -> usize {\n    let s = S {\n        t: include_bytes!(\"t.bin\"),\n        p: include_bytes!(\"p.bin\"),\n    };\n    match k {\n        K::A => include_str!(\"t.json\").len(),\n        K::B => include_str!(\"p.json\").len(),\n    }\n}\n"),
            ("p.bin", b""),
            ("p.json", b""),
            ("t.bin", b""),
            ("t.json", b""),
        ],
        outcome: Ok(&["mod.rs", "p.bin", "p.json", "t.bin", "t.json"]),
        control: None,
    },
    Row {
        name: "a comma of a where clause ends no item under cfg(test)",
        files: &[
            ("mod.rs", b"#[cfg(test)]\nfn t<A>() where A: Copy, A: Clone { include_str!(\"t.json\"); }\nmod a;\n"),
            ("a.rs", b""),
            ("t.json", b""),
        ],
        outcome: Ok(&["mod.rs", "a.rs"]),
        control: None,
    },
    Row {
        name: "attributes around cfg(test), a restricted visibility and a path back to the root",
        files: &[
            ("mod.rs", b"#[path = \"t.rs\"]\n#[cfg(test)]\nmod t;\n#[cfg(test)]\n/// u\nmod u;\npub(in crate::x) mod a;\n#[path = \"mod.rs\"]\nmod again;\n"),
            ("a.rs", b""),
            ("t.rs", b""),
            ("u.rs", b""),
        ],
        outcome: Ok(&["mod.rs", "a.rs"]),
        control: None,
    },
    Row {
        name: "the same modules without cfg(test) are walked",
        files: &[
            ("mod.rs", b"#[path = \"t.rs\"]\nmod tests;\nmod a;\n"),
            ("a.rs", b""),
            ("t.rs", b""),
        ],
        outcome: Ok(&["mod.rs", "a.rs", "t.rs"]),
        control: None,
    },
    Row {
        name: "the targets of include_str and include_bytes",
        files: &[
            ("mod.rs", b"const A: &str = include_str!(\"a.json\");\nstatic B: &[u8] = ::core::include_bytes!(r\"d/b.bin\");\n"),
            ("a.json", b"{}"),
            ("d/b.bin", b"\xff"),
        ],
        outcome: Ok(&["mod.rs", "a.json", "d/b.bin"]),
        control: None,
    },
    Row {
        name: "an item under cfg(test) is passed over with its body, its path and its includes",
        files: &[
            ("mod.rs", b"#[cfg(test)]\n#[path = \"t.rs\"]\nmod tests;\n#[cfg(test)]\nmod inline {\n    const A: &str = include!(\"t.json\");\n}\nmod a;\n"),
            ("a.rs", b""),
            ("t.rs", b""),
            ("t.json", b""),
        ],
        outcome: Ok(&["mod.rs", "a.rs"]),
        control: None,
    },
    Row {
        name: "a statement and a method under cfg(test) are passed over and the next ones read",
        files: &[
            ("mod.rs", b"fn f() {\n    #[cfg(test)]\n    let t = include_str!(\"t.json\");\n    let a = include_str!(\"a.json\");\n}\nimpl S {\n    #[cfg(test)]\n    fn t() { include_bytes!(\"u.json\"); }\n    fn p() { include_bytes!(\"p.json\"); }\n}\n"),
            ("a.json", b""),
            ("p.json", b""),
            ("t.json", b""),
            ("u.json", b""),
        ],
        outcome: Ok(&["mod.rs", "a.json", "p.json"]),
        control: None,
    },
    Row {
        name: "a raw module name and words in comments and strings",
        files: &[
            ("mod.rs", b"//! mod gone;\n#![allow(dead_code)]\n// mod gone;\nconst S: &str = \"mod gone; include!(x)\";\nmod r#type;\n"),
            ("type.rs", b""),
        ],
        outcome: Ok(&["mod.rs", "type.rs"]),
        control: None,
    },
    Row {
        name: "an empty root",
        files: &[("mod.rs", b""), ("a.rs", b"")],
        outcome: Ok(&["mod.rs"]),
        control: None,
    },
    Row {
        name: "no root",
        files: &[("a.rs", b"")],
        outcome: Err(("mod.rs", 0, Form::Absent)),
        control: Some("an empty root"),
    },
    Row {
        name: "a root of no UTF-8",
        files: &[("mod.rs", b"\xff"), ("a.rs", b"")],
        outcome: Err(("mod.rs", 0, Form::Unread)),
        control: Some("an empty root"),
    },
    Row {
        name: "a closed function",
        files: &[("mod.rs", b"\nfn a() {}\n")],
        outcome: Ok(&["mod.rs"]),
        control: None,
    },
    Row {
        name: "an unclosed function",
        files: &[("mod.rs", b"\nfn a() {\n")],
        outcome: Err(("mod.rs", 2, Form::Unread)),
        control: Some("a closed function"),
    },
    Row {
        name: "a module with a body under cfg(test)",
        files: &[("mod.rs", b"#[cfg(test)]\nmod inner {}\n")],
        outcome: Ok(&["mod.rs"]),
        control: None,
    },
    Row {
        name: "a module with a body",
        files: &[("mod.rs", b"#[allow(dead_code)]\nmod inner {}\n")],
        outcome: Err(("mod.rs", 2, Form::Body)),
        control: Some("a module with a body under cfg(test)"),
    },
    Row {
        name: "a module under cfg(test)",
        files: &[("mod.rs", b"#[cfg(test)]\nmod a;\n"), ("a.rs", b"")],
        outcome: Ok(&["mod.rs"]),
        control: None,
    },
    Row {
        name: "a Linux module belongs to the production set",
        files: &[("mod.rs", b"#[cfg(target_os = \"linux\")]\npub mod a;\n"), ("a.rs", b"")],
        outcome: Ok(&["mod.rs", "a.rs"]),
        control: None,
    },
    Row {
        name: "a module under a different target_os",
        files: &[("mod.rs", b"#[cfg(target_os = \"macos\")]\npub mod a;\n"), ("a.rs", b"")],
        outcome: Err(("mod.rs", 2, Form::Cfg)),
        control: Some("a Linux module belongs to the production set"),
    },
    Row {
        name: "a module under another cfg",
        files: &[("mod.rs", b"#[cfg(unix)]\nmod a;\n"), ("a.rs", b"")],
        outcome: Err(("mod.rs", 2, Form::Cfg)),
        control: Some("a module under cfg(test)"),
    },
    Row {
        name: "a module under cfg(not(test))",
        files: &[("mod.rs", b"#[cfg(not(test))]\nmod a;\n"), ("a.rs", b"")],
        outcome: Err(("mod.rs", 2, Form::Cfg)),
        control: Some("a module under cfg(test)"),
    },
    Row {
        name: "a module under the Linux cfg is walked",
        files: &[("mod.rs", b"#[cfg(target_os = \"linux\")]\nmod a;\n"), ("a.rs", b"")],
        outcome: Ok(&["mod.rs", "a.rs"]),
        control: None,
    },
    Row {
        name: "a module under another target_os",
        files: &[("mod.rs", b"#[cfg(target_os = \"macos\")]\nmod a;\n"), ("a.rs", b"")],
        outcome: Err(("mod.rs", 2, Form::Cfg)),
        control: Some("a module under the Linux cfg is walked"),
    },
    Row {
        name: "a module under cfg(test) and the Linux cfg is passed over",
        files: &[("mod.rs", b"#[cfg(all(test, target_os = \"linux\"))]\nmod a;\n"), ("a.rs", b"")],
        outcome: Ok(&["mod.rs"]),
        control: None,
    },
    Row {
        name: "a module under all of the Linux cfg alone",
        files: &[("mod.rs", b"#[cfg(all(target_os = \"linux\"))]\nmod a;\n"), ("a.rs", b"")],
        outcome: Err(("mod.rs", 2, Form::Cfg)),
        control: Some("a module under cfg(test) and the Linux cfg is passed over"),
    },
    Row {
        name: "an item under the Linux cfg that holds an include is walked",
        files: &[
            ("mod.rs", b"#[cfg(target_os = \"linux\")]\nfn t() { include_str!(\"t.json\"); }\n"),
            ("t.json", b""),
        ],
        outcome: Ok(&["mod.rs", "t.json"]),
        control: None,
    },
    Row {
        name: "a path attribute on a module",
        files: &[("mod.rs", b"#[path = \"a.rs\"]\nmod a;\n"), ("a.rs", b"")],
        outcome: Ok(&["mod.rs", "a.rs"]),
        control: None,
    },
    Row {
        name: "a cfg_attr on a module",
        files: &[("mod.rs", b"#[cfg_attr(unix, path = \"a.rs\")]\nmod a;\n"), ("a.rs", b"")],
        outcome: Err(("mod.rs", 2, Form::CfgAttr)),
        control: Some("a path attribute on a module"),
    },
    Row {
        name: "a path attribute whose argument is a macro",
        files: &[("mod.rs", b"#[path = concat!(\"a.rs\")]\nmod a;\n"), ("a.rs", b"")],
        outcome: Err(("mod.rs", 2, Form::Argument)),
        control: Some("a path attribute on a module"),
    },
    Row {
        name: "include_str of a file",
        files: &[("mod.rs", b"const A: &str = include_str!(\"a.rs\");\n"), ("a.rs", b"")],
        outcome: Ok(&["mod.rs", "a.rs"]),
        control: None,
    },
    Row {
        name: "an include macro named other than in its call",
        files: &[("mod.rs", b"use std::include_str as load;\nconst A: &str = load!(\"a.rs\");\n"), ("a.rs", b"")],
        outcome: Err(("mod.rs", 1, Form::Include)),
        control: Some("include_str of a file"),
    },
    Row {
        name: "include! of a file",
        files: &[("mod.rs", b"const A: &str = include!(\"a.rs\");\n"), ("a.rs", b"")],
        outcome: Err(("mod.rs", 1, Form::Include)),
        control: Some("include_str of a file"),
    },
    Row {
        name: "include_str whose argument is a macro",
        files: &[("mod.rs", b"const A: &str = include_str!(concat!(\"a\", \".rs\"));\n"), ("a.rs", b"")],
        outcome: Err(("mod.rs", 1, Form::Argument)),
        control: Some("include_str of a file"),
    },
    Row {
        name: "include_bytes of a file",
        files: &[("mod.rs", b"static A: &[u8] = include_bytes!(\"a.rs\");\n"), ("a.rs", b"")],
        outcome: Ok(&["mod.rs", "a.rs"]),
        control: None,
    },
    Row {
        name: "include_bytes whose argument is a byte string",
        files: &[("mod.rs", b"static A: &[u8] = include_bytes!(b\"a.rs\");\n"), ("a.rs", b"")],
        outcome: Err(("mod.rs", 1, Form::Argument)),
        control: Some("include_bytes of a file"),
    },
    Row {
        name: "include_str of a.json",
        files: &[("mod.rs", b"const A: &str = include_str!(\"a.json\");\n"), ("a.json", b"")],
        outcome: Ok(&["mod.rs", "a.json"]),
        control: None,
    },
    Row {
        name: "an escape in an include's literal is read as it is written",
        files: &[("mod.rs", b"const A: &str = include_str!(\"a\\x2ejson\");\n"), ("a.json", b"")],
        outcome: Err(("mod.rs", 1, Form::Absent)),
        control: Some("include_str of a.json"),
    },
    Row {
        name: "an include of an absent file",
        files: &[("mod.rs", b"const A: &str = include_str!(\"a.rs\");\n")],
        outcome: Err(("mod.rs", 1, Form::Absent)),
        control: Some("include_str of a file"),
    },
    Row {
        name: "a declared module",
        files: &[("mod.rs", b"\nmod a;\n"), ("a/mod.rs", b"")],
        outcome: Ok(&["mod.rs", "a/mod.rs"]),
        control: None,
    },
    Row {
        name: "a declared module that is absent",
        files: &[("mod.rs", b"\nmod a;\n"), ("a/b.rs", b"")],
        outcome: Err(("mod.rs", 2, Form::Absent)),
        control: Some("a declared module"),
    },
    Row {
        name: "an inner allow heads the files",
        files: &[("mod.rs", b"#![allow(dead_code)]\nmod a;\n"), ("a.rs", b"#![allow(unused)]\n")],
        outcome: Ok(&["mod.rs", "a.rs"]),
        control: None,
    },
    Row {
        name: "an inner cfg heads the root",
        files: &[("mod.rs", b"#![cfg(unix)]\nmod a;\n"), ("a.rs", b"#![allow(unused)]\n")],
        outcome: Err(("mod.rs", 1, Form::Inner)),
        control: Some("an inner allow heads the files"),
    },
    Row {
        name: "an inner cfg_attr heads a declared file",
        files: &[("mod.rs", b"#![allow(dead_code)]\nmod a;\n"), ("a.rs", b"#![cfg_attr(test, allow(unused))]\n")],
        outcome: Err(("a.rs", 1, Form::Inner)),
        control: Some("an inner allow heads the files"),
    },
    Row {
        name: "one file reached plainly and through #[path] resolves its modules in both places",
        files: &[
            ("mod.rs", b"mod g;\n#[path = \"g.rs\"]\nmod h;\n"),
            ("g.rs", b"mod y;\n"),
            ("g/y.rs", b""),
            ("y.rs", b""),
        ],
        outcome: Ok(&["mod.rs", "g.rs", "g/y.rs", "y.rs"]),
        control: None,
    },
    Row {
        name: "one file reached through #[path] and then plainly resolves its modules in both places",
        files: &[
            ("mod.rs", b"#[path = \"g.rs\"]\nmod h;\nmod g;\n"),
            ("g.rs", b"mod y;\n"),
            ("g/y.rs", b""),
            ("y.rs", b""),
        ],
        outcome: Ok(&["mod.rs", "g.rs", "g/y.rs", "y.rs"]),
        control: None,
    },
    Row {
        name: "struct patterns of an if let, a match arm and a for under cfg(test) beside includes",
        files: &[
            ("mod.rs", b"fn f(k: K) {\n    #[cfg(test)]\n    if let S { a } = k { include_str!(\"t.json\"); }\n    #[cfg(test)]\n    for S { a } in k { include_str!(\"u.json\"); }\n    match k {\n        #[cfg(test)]\n        K::A { a } => include_str!(\"v.json\").len(),\n        K::B => include_str!(\"p_recorded.json\").len(),\n    };\n    include_str!(\"q_recorded.json\");\n}\n"),
            ("p_recorded.json", b""),
            ("q_recorded.json", b""),
            ("t.json", b""),
            ("u.json", b""),
            ("v.json", b""),
        ],
        outcome: Err(("mod.rs", 3, Form::Undecided)),
        control: Some("the same struct patterns without cfg(test)"),
    },
    Row {
        name: "the same struct patterns without cfg(test)",
        files: &[
            ("mod.rs", b"fn f(k: K) {\n    if let S { a } = k { include_str!(\"t.json\"); }\n    for S { a } in k { include_str!(\"u.json\"); }\n    match k {\n        K::A { a } => include_str!(\"v.json\").len(),\n        K::B => include_str!(\"p_recorded.json\").len(),\n    };\n    include_str!(\"q_recorded.json\");\n}\n"),
            ("p_recorded.json", b""),
            ("q_recorded.json", b""),
            ("t.json", b""),
            ("u.json", b""),
            ("v.json", b""),
        ],
        outcome: Ok(&["mod.rs", "p_recorded.json", "q_recorded.json", "t.json", "u.json", "v.json"]),
        control: None,
    },
    Row {
        name: "a spaced comparison in a match arm under cfg(test) beside includes",
        files: &[
            ("mod.rs", b"fn f(k: u8) -> usize {\n    match k {\n        #[cfg(test)]\n        0 if k < 2 => include_str!(\"t.json\").len(),\n        _ => include_str!(\"p_recorded.json\").len(),\n    }\n}\n"),
            ("p_recorded.json", b""),
            ("t.json", b""),
        ],
        outcome: Err(("mod.rs", 4, Form::Undecided)),
        control: Some("the same spaced comparison without cfg(test)"),
    },
    Row {
        name: "the same spaced comparison without cfg(test)",
        files: &[
            ("mod.rs", b"fn f(k: u8) -> usize {\n    match k {\n        0 if k < 2 => include_str!(\"t.json\").len(),\n        _ => include_str!(\"p_recorded.json\").len(),\n    }\n}\n"),
            ("p_recorded.json", b""),
            ("t.json", b""),
        ],
        outcome: Ok(&["mod.rs", "p_recorded.json", "t.json"]),
        control: None,
    },
    Row {
        name: "an unspaced comparison in a test-only match arm ahead of a production arm that holds an include",
        files: &[
            ("mod.rs", b"fn f(k: u8) -> usize {\n    match k {\n        #[cfg(test)]\n        0 if k<2 => 1,\n        _ => include_str!(\"p_recorded.json\").len(),\n    }\n}\n"),
            ("p_recorded.json", b""),
        ],
        outcome: Err(("mod.rs", 5, Form::Undecided)),
        control: Some("the same unspaced comparison without cfg(test)"),
    },
    Row {
        name: "the same unspaced comparison without cfg(test)",
        files: &[
            ("mod.rs", b"fn f(k: u8) -> usize {\n    match k {\n        0 if k<2 => 1,\n        _ => include_str!(\"p_recorded.json\").len(),\n    }\n}\n"),
            ("p_recorded.json", b""),
        ],
        outcome: Ok(&["mod.rs", "p_recorded.json"]),
        control: None,
    },
    Row {
        name: "a braced match pattern followed by an if guard in a test-only arm",
        files: &[
            ("mod.rs", b"fn f(k: K) -> usize {\n    match k {\n        #[cfg(test)]\n        K::A { a } if a => include_str!(\"t.json\").len(),\n        K::B => include_str!(\"p_recorded.json\").len(),\n    }\n}\n"),
            ("p_recorded.json", b""),
            ("t.json", b""),
        ],
        outcome: Err(("mod.rs", 4, Form::Undecided)),
        control: Some("the same braced pattern and if guard without cfg(test)"),
    },
    Row {
        name: "the same braced pattern and if guard without cfg(test)",
        files: &[
            ("mod.rs", b"fn f(k: K) -> usize {\n    match k {\n        K::A { a } if a => include_str!(\"t.json\").len(),\n        K::B => include_str!(\"p_recorded.json\").len(),\n    }\n}\n"),
            ("p_recorded.json", b""),
            ("t.json", b""),
        ],
        outcome: Ok(&["mod.rs", "p_recorded.json", "t.json"]),
        control: None,
    },
    Row {
        name: "a closure's parameters with a comma in a test-only field",
        files: &[
            ("mod.rs", b"fn f() -> S {\n    S {\n        #[cfg(test)]\n        t: |a: usize, b: usize| include_str!(\"t.json\").len() + a + b,\n        p: include_str!(\"p_recorded.json\").len(),\n    }\n}\n"),
            ("p_recorded.json", b""),
            ("t.json", b""),
        ],
        outcome: Err(("mod.rs", 4, Form::Undecided)),
        control: Some("the same closure's parameters without cfg(test)"),
    },
    Row {
        name: "the same closure's parameters without cfg(test)",
        files: &[
            ("mod.rs", b"fn f() -> S {\n    S {\n        t: |a: usize, b: usize| include_str!(\"t.json\").len() + a + b,\n        p: include_str!(\"p_recorded.json\").len(),\n    }\n}\n"),
            ("p_recorded.json", b""),
            ("t.json", b""),
        ],
        outcome: Ok(&["mod.rs", "p_recorded.json", "t.json"]),
        control: None,
    },
    Row {
        name: "a closure's last parameter under cfg(test)",
        files: &[
            ("mod.rs", b"fn f() -> usize {\n    let g = |a: usize, #[cfg(test)] b: usize| include_str!(\"p_recorded.json\").len() + a;\n    g(1)\n}\n"),
            ("p_recorded.json", b""),
        ],
        outcome: Err(("mod.rs", 2, Form::Undecided)),
        control: Some("the same closure's last parameter without cfg(test)"),
    },
    Row {
        name: "the same closure's last parameter without cfg(test)",
        files: &[
            ("mod.rs", b"fn f() -> usize {\n    let g = |a: usize, b: usize| include_str!(\"p_recorded.json\").len() + a;\n    g(1)\n}\n"),
            ("p_recorded.json", b""),
        ],
        outcome: Ok(&["mod.rs", "p_recorded.json"]),
        control: None,
    },
    Row {
        name: "a test-only match arm whose group holds no include or mod",
        files: &[
            ("mod.rs", b"fn f(k: u8) -> usize {\n    let n = match k {\n        #[cfg(test)]\n        0 if k<2 => 1,\n        _ => 2,\n    };\n    n + include_str!(\"p_recorded.json\").len()\n}\nmod a;\n"),
            ("a.rs", b""),
            ("p_recorded.json", b""),
        ],
        outcome: Ok(&["mod.rs", "a.rs", "p_recorded.json"]),
        control: None,
    },
    Row {
        name: "a test-only match arm inside a test-only function",
        files: &[
            ("mod.rs", b"#[cfg(test)]\nfn t(k: u8) -> usize {\n    match k {\n        #[cfg(test)]\n        0 => include_str!(\"t.json\").len(),\n        _ => 0,\n    }\n}\nmod a;\n"),
            ("a.rs", b""),
            ("t.json", b""),
        ],
        outcome: Ok(&["mod.rs", "a.rs"]),
        control: None,
    },
    Row {
        name: "a return and an expression statement under cfg(test) end at their semicolons",
        files: &[
            ("mod.rs", b"fn granted() -> bool {\n    #[cfg(test)]\n    return GRANTS.with(|grants| match grants.get() {\n        Some(0) => false,\n        _ => true,\n    });\n    #[cfg(not(test))]\n    include_str!(\"a_recorded.json\").is_empty()\n}\nimpl S {\n    fn read(&self) {\n        #[cfg(test)]\n        READS.lock().unwrap().push(include_str!(\"t.json\"));\n        include_str!(\"p_recorded.json\");\n    }\n}\n"),
            ("a_recorded.json", b""),
            ("p_recorded.json", b""),
            ("t.json", b""),
        ],
        outcome: Ok(&["mod.rs", "a_recorded.json", "p_recorded.json"]),
        control: None,
    },
    Row {
        name: "a test-only thread_local! ahead of a mod line",
        files: &[
            ("mod.rs", b"#[cfg(test)]\nthread_local! {\n    static GRANTS: u8 = 0;\n}\n#[cfg(test)]\n#[path = \"t_tests.rs\"]\nmod tests;\nmod a;\n"),
            ("a.rs", b""),
            ("t_tests.rs", b""),
        ],
        outcome: Ok(&["mod.rs", "a.rs"]),
        control: None,
    },
    Row {
        name: "a test-only macro invocation with a method call behind its brace group",
        files: &[
            ("mod.rs", b"fn f() -> usize {\n    #[cfg(test)]\n    m! { 1 }.len()\n        + include_str!(\"p_recorded.json\").len()\n}\n"),
            ("p_recorded.json", b""),
        ],
        outcome: Err(("mod.rs", 4, Form::Undecided)),
        control: Some("the same macro invocation and method call without cfg(test)"),
    },
    Row {
        name: "the same macro invocation and method call without cfg(test)",
        files: &[
            ("mod.rs", b"fn f() -> usize {\n    m! { 1 }.len()\n        + include_str!(\"p_recorded.json\").len()\n}\n"),
            ("p_recorded.json", b""),
        ],
        outcome: Ok(&["mod.rs", "p_recorded.json"]),
        control: None,
    },
    Row {
        name: "a test-only macro invocation named by a path",
        files: &[
            ("mod.rs", b"fn f() {\n    #[cfg(test)]\n    std::thread_local! { static G: u8 = 0; }\n    include_str!(\"p_recorded.json\");\n}\n"),
            ("p_recorded.json", b""),
        ],
        outcome: Err(("mod.rs", 4, Form::Undecided)),
        control: Some("the same macro invocation named by a path without cfg(test)"),
    },
    Row {
        name: "the same macro invocation named by a path without cfg(test)",
        files: &[
            ("mod.rs", b"fn f() {\n    std::thread_local! { static G: u8 = 0; }\n    include_str!(\"p_recorded.json\");\n}\n"),
            ("p_recorded.json", b""),
        ],
        outcome: Ok(&["mod.rs", "p_recorded.json"]),
        control: None,
    },
    Row {
        name: "a comma inside angle brackets ends no item under cfg(test)",
        files: &[
            ("mod.rs", b"#[cfg(test)]\nfn t() -> HashMap<K, V> { include_str!(\"t.json\"); }\nmod a;\n"),
            ("a.rs", b""),
            ("t.json", b""),
        ],
        outcome: Ok(&["mod.rs", "a.rs"]),
        control: None,
    },
    Row {
        name: "a const fn under cfg(test) ends at its body",
        files: &[
            ("mod.rs", b"#[cfg(test)]\nconst fn t() -> usize { include_str!(\"t.json\").len() }\nconst A: &str = include_str!(\"a.json\");\n"),
            ("a.json", b""),
            ("t.json", b""),
        ],
        outcome: Ok(&["mod.rs", "a.json"]),
        control: None,
    },
    Row {
        name: "an attribute ahead of cfg(test) is passed over with its item",
        files: &[
            ("mod.rs", b"#[doc = include_str!(\"t.json\")]\n/// t\n#[cfg(test)]\nfn t() {}\nconst A: &str = include_str!(\"a.json\");\n"),
            ("a.json", b""),
            ("t.json", b""),
        ],
        outcome: Ok(&["mod.rs", "a.json"]),
        control: None,
    },
    Row {
        name: "the same attribute without cfg(test) is walked",
        files: &[
            ("mod.rs", b"#[doc = include_str!(\"t.json\")]\n/// t\nfn t() {}\nconst A: &str = include_str!(\"a.json\");\n"),
            ("a.json", b""),
            ("t.json", b""),
        ],
        outcome: Ok(&["mod.rs", "a.json", "t.json"]),
        control: None,
    },
    Row {
        name: "an item under test is passed over with its includes",
        files: &[
            ("mod.rs", b"#[test]\nfn t() { include_str!(\"t.json\"); }\nconst A: &str = include_str!(\"a.json\");\n"),
            ("a.json", b""),
            ("t.json", b""),
        ],
        outcome: Ok(&["mod.rs", "a.json"]),
        control: None,
    },
    Row {
        name: "an item under cfg(test) that holds an include",
        files: &[
            ("mod.rs", b"#[cfg(test)]\nfn t() { include_str!(\"t.json\"); }\n"),
            ("t.json", b""),
        ],
        outcome: Ok(&["mod.rs"]),
        control: None,
    },
    Row {
        name: "an item under cfg(all(test, unix)) that holds an include",
        files: &[
            ("mod.rs", b"#[cfg(all(test, unix))]\nfn t() { include_str!(\"t.json\"); }\n"),
            ("t.json", b""),
        ],
        outcome: Err(("mod.rs", 2, Form::Cfg)),
        control: Some("an item under cfg(test) that holds an include"),
    },
    Row {
        name: "an item under cfg(not(test)) that holds an include is walked",
        files: &[
            ("mod.rs", b"#[cfg(not(test))]\nfn t() { include_str!(\"t.json\"); }\n"),
            ("t.json", b""),
        ],
        outcome: Ok(&["mod.rs", "t.json"]),
        control: None,
    },
    Row {
        name: "an item under an allow that holds an include",
        files: &[
            ("mod.rs", b"#[allow(dead_code)]\nfn t() { include_str!(\"t.json\"); }\n"),
            ("t.json", b""),
        ],
        outcome: Ok(&["mod.rs", "t.json"]),
        control: None,
    },
    Row {
        name: "an item under a cfg_attr that holds an include",
        files: &[
            ("mod.rs", b"#[cfg_attr(not(test), allow(dead_code))]\nfn t() { include_str!(\"t.json\"); }\n"),
            ("t.json", b""),
        ],
        outcome: Err(("mod.rs", 2, Form::CfgAttr)),
        control: Some("an item under an allow that holds an include"),
    },
    Row {
        name: "raw spellings of an include, a path and cfg(test)",
        files: &[
            ("mod.rs", b"const A: &str = r#include_str!(\"a_recorded.json\");\n#[r#path = \"g.rs\"]\nmod x;\n#[r#cfg(r#test)]\nmod t;\n"),
            ("a_recorded.json", b""),
            ("g.rs", b""),
            ("t.rs", b""),
            ("x.rs", b""),
        ],
        outcome: Ok(&["mod.rs", "a_recorded.json", "g.rs"]),
        control: None,
    },
    Row {
        name: "plain spellings of an include, a path and cfg(test)",
        files: &[
            ("mod.rs", b"const A: &str = include_str!(\"a_recorded.json\");\n#[path = \"g.rs\"]\nmod x;\n#[cfg(test)]\nmod t;\n"),
            ("a_recorded.json", b""),
            ("g.rs", b""),
            ("t.rs", b""),
            ("x.rs", b""),
        ],
        outcome: Ok(&["mod.rs", "a_recorded.json", "g.rs"]),
        control: None,
    },
    Row {
        name: "a module inside a function under a cfg that holds test among other predicates",
        files: &[
            ("mod.rs", b"#[cfg(all(test, unix))]\nfn f() {\n    #[path = \"h_tests.rs\"]\n    mod h;\n}\n"),
            ("h_tests.rs", b""),
        ],
        outcome: Ok(&["mod.rs", "h_tests.rs"]),
        control: None,
    },
    Row {
        name: "a raw include!",
        files: &[("mod.rs", b"const A: &str = r#include!(\"a.rs\");\n"), ("a.rs", b"")],
        outcome: Err(("mod.rs", 1, Form::Include)),
        control: Some("include_str of a file"),
    },
    Row {
        name: "a field named include",
        files: &[("mod.rs", b"struct S {\n    include: u8,\n}\n"), ("a.rs", b"")],
        outcome: Err(("mod.rs", 2, Form::Include)),
        control: Some("include_str of a file"),
    },
    Row {
        name: "a module declared in a macro's body",
        files: &[("mod.rs", b"macro_rules! m {\n    () => {\n        mod a;\n    };\n}\n"), ("a.rs", b"")],
        outcome: Ok(&["mod.rs", "a.rs"]),
        control: None,
    },
    Row {
        name: "a module named by a macro's variable",
        files: &[("mod.rs", b"macro_rules! m {\n    ($name:ident) => {\n        mod $name;\n    };\n}\n"), ("a.rs", b"")],
        outcome: Err(("mod.rs", 3, Form::Module)),
        control: Some("a module declared in a macro's body"),
    },
    Row {
        name: "a module name that ends a macro's argument",
        files: &[("mod.rs", b"m!(mod a);\n"), ("a.rs", b"")],
        outcome: Err(("mod.rs", 1, Form::Module)),
        control: Some("a module declared in a macro's body"),
    },
    Row {
        name: "a module behind a macro's visibility",
        files: &[("mod.rs", b"macro_rules! m {\n    ($v:vis) => {\n        $v mod a;\n    };\n}\n"), ("a.rs", b"")],
        outcome: Err(("mod.rs", 3, Form::Module)),
        control: Some("a module declared in a macro's body"),
    },
    Row {
        name: "a module behind a macro's attribute",
        files: &[("mod.rs", b"macro_rules! m {\n    ($m:meta) => {\n        #[$m]\n        mod a;\n    };\n}\n"), ("a.rs", b"")],
        outcome: Err(("mod.rs", 4, Form::Module)),
        control: Some("a module declared in a macro's body"),
    },
    Row {
        name: "a module behind a macro's repeated attributes",
        files: &[("mod.rs", b"macro_rules! m {\n    ($(#[$m:meta])*) => {\n        $(#[$m])*\n        mod a;\n    };\n}\n"), ("a.rs", b"")],
        outcome: Err(("mod.rs", 4, Form::Module)),
        control: Some("a module declared in a macro's body"),
    },
    Row {
        name: "an inline const block under cfg(test) beside an include",
        files: &[
            ("mod.rs", b"fn f() {\n    #[cfg(test)]\n    const { include_str!(\"t.json\") }\n    include_str!(\"a_recorded.json\");\n}\n"),
            ("a_recorded.json", b""),
            ("t.json", b""),
        ],
        outcome: Err(("mod.rs", 3, Form::Undecided)),
        control: Some("the same inline const block without cfg(test)"),
    },
    Row {
        name: "the same inline const block without cfg(test)",
        files: &[
            ("mod.rs", b"fn f() {\n    const { include_str!(\"t.json\") }\n    include_str!(\"a_recorded.json\");\n}\n"),
            ("a_recorded.json", b""),
            ("t.json", b""),
        ],
        outcome: Ok(&["mod.rs", "a_recorded.json", "t.json"]),
        control: None,
    },
    Row {
        name: "a generic parameter under cfg(test) beside an include",
        files: &[
            ("mod.rs", b"fn f<#[cfg(test)] T>() {\n    include_str!(\"a_recorded.json\");\n}\n"),
            ("a_recorded.json", b""),
        ],
        outcome: Err(("mod.rs", 2, Form::Undecided)),
        control: Some("the same generic parameter without cfg(test)"),
    },
    Row {
        name: "the same generic parameter without cfg(test)",
        files: &[
            ("mod.rs", b"fn f<T>() {\n    include_str!(\"a_recorded.json\");\n}\n"),
            ("a_recorded.json", b""),
        ],
        outcome: Ok(&["mod.rs", "a_recorded.json"]),
        control: None,
    },
    Row {
        name: "a generic parameter list with a space ahead of its closing angle bracket",
        files: &[
            ("mod.rs", b"fn f<#[cfg(test)] T >() {\n    include_str!(\"a_recorded.json\");\n}\n"),
            ("a_recorded.json", b""),
        ],
        outcome: Err(("mod.rs", 2, Form::Undecided)),
        control: Some("the same spaced generic parameter list without cfg(test)"),
    },
    Row {
        name: "the same spaced generic parameter list without cfg(test)",
        files: &[
            ("mod.rs", b"fn f<T >() {\n    include_str!(\"a_recorded.json\");\n}\n"),
            ("a_recorded.json", b""),
        ],
        outcome: Ok(&["mod.rs", "a_recorded.json"]),
        control: None,
    },
    Row {
        name: "a braced const argument behind a spaced angle bracket of a test-only function",
        files: &[
            ("mod.rs", b"#[cfg(test)]\nfn f() -> Pair <{1}, u8> { include_str!(\"t.json\"); loop {} }\nmod a;\n"),
            ("a.rs", b""),
            ("t.json", b""),
        ],
        outcome: Err(("mod.rs", 2, Form::Undecided)),
        control: Some("a braced const argument of a test-only function"),
    },
    Row {
        name: "a braced const argument of a test-only function",
        files: &[
            ("mod.rs", b"#[cfg(test)]\nfn f() -> Pair<{1}, u8> { include_str!(\"t.json\"); loop {} }\nmod a;\n"),
            ("a.rs", b""),
            ("t.json", b""),
        ],
        outcome: Ok(&["mod.rs", "a.rs"]),
        control: None,
    },
    Row {
        name: "a doc comment ahead of cfg(test) behind an item",
        files: &[
            ("mod.rs", b"mod b;\n/// t\n#[cfg(test)]\nfn t() { include_str!(\"t.json\"); }\nmod a;\n"),
            ("a.rs", b""),
            ("b.rs", b""),
            ("t.json", b""),
        ],
        outcome: Ok(&["mod.rs", "a.rs", "b.rs"]),
        control: None,
    },
    Row {
        name: "a generic argument list with a space ahead of its opening angle bracket",
        files: &[
            ("mod.rs", b"#[cfg(test)]\nfn t() -> HashMap <K, V> { include_str!(\"t.json\"); }\nmod a;\n"),
            ("a.rs", b""),
            ("t.json", b""),
        ],
        outcome: Err(("mod.rs", 2, Form::Undecided)),
        control: Some("a comma inside angle brackets ends no item under cfg(test)"),
    },
    Row {
        name: "an inner allow heads a function body",
        files: &[
            ("mod.rs", b"fn t() {\n    #![allow(unused)]\n    include_str!(\"t.json\");\n}\n"),
            ("t.json", b""),
        ],
        outcome: Ok(&["mod.rs", "t.json"]),
        control: None,
    },
    Row {
        name: "an inner cfg heads a function body",
        files: &[
            ("mod.rs", b"fn t() {\n    #![cfg(test)]\n    include_str!(\"t.json\");\n}\n"),
            ("t.json", b""),
        ],
        outcome: Err(("mod.rs", 2, Form::Inner)),
        control: Some("an inner allow heads a function body"),
    },
    Row {
        name: "plain spellings of an include_bytes, a path and cfg(test)",
        files: &[
            ("mod.rs", b"static A: &[u8] = include_bytes!(\"a_recorded.json\");\n#[path = \"g.rs\"]\nmod x;\n#[cfg(test)]\nmod t;\n"),
            ("a_recorded.json", b""),
            ("g.rs", b""),
            ("t.rs", b""),
            ("x.rs", b""),
        ],
        outcome: Ok(&["mod.rs", "a_recorded.json", "g.rs"]),
        control: None,
    },
    Row {
        name: "raw spellings of an include_bytes, a path and cfg(test)",
        files: &[
            ("mod.rs", b"static A: &[u8] = r#include_bytes!(\"a_recorded.json\");\n#[r#path = \"g.rs\"]\nmod x;\n#[r#cfg(r#test)]\nmod t;\n"),
            ("a_recorded.json", b""),
            ("g.rs", b""),
            ("t.rs", b""),
            ("x.rs", b""),
        ],
        outcome: Ok(&["mod.rs", "a_recorded.json", "g.rs"]),
        control: None,
    },
    Row {
        name: "a raw include macro named other than in its call",
        files: &[("mod.rs", b"use std::r#include_str as load;\nconst A: &str = load!(\"a.rs\");\n"), ("a.rs", b"")],
        outcome: Err(("mod.rs", 1, Form::Include)),
        control: Some("include_str of a file"),
    },
    Row {
        name: "a raw cfg_attr on a module",
        files: &[("mod.rs", b"#[r#cfg_attr(unix, path = \"a.rs\")]\nmod a;\n"), ("a.rs", b"")],
        outcome: Err(("mod.rs", 2, Form::CfgAttr)),
        control: Some("a path attribute on a module"),
    },
    Row {
        name: "a path that steps back through a hidden directory",
        files: &[("mod.rs", b"#[path = \".hidden/../a.rs\"]\nmod a;\n"), ("a.rs", b"")],
        outcome: Err(("mod.rs", 2, Form::Traversal)),
        control: Some("a path attribute on a module"),
    },
    Row {
        name: "a path that climbs out of the judge's directory and back",
        files: &[("mod.rs", b"#[path = \"../../src/j/a.rs\"]\nmod a;\n"), ("a.rs", b"")],
        outcome: Err(("mod.rs", 2, Form::Traversal)),
        control: Some("a path attribute on a module"),
    },
    Row {
        name: "an include that climbs out of the judge's directory and back",
        files: &[("mod.rs", b"const A: &str = include_str!(\"../j/a.json\");\n"), ("a.json", b"")],
        outcome: Err(("mod.rs", 1, Form::Traversal)),
        control: Some("include_str of a.json"),
    },
    Row {
        name: "an absolute path",
        files: &[("mod.rs", b"#[path = \"/a.rs\"]\nmod a;\n"), ("a.rs", b"")],
        outcome: Err(("mod.rs", 2, Form::Absent)),
        control: Some("a path attribute on a module"),
    },
    Row {
        name: "a path that climbs above the package's directory",
        files: &[("mod.rs", b"#[path = \"../../../../src/j/a.rs\"]\nmod a;\n"), ("a.rs", b"")],
        outcome: Err(("mod.rs", 2, Form::Absent)),
        control: Some("a path attribute on a module"),
    },
];

fn tree(row: &Row) -> impl Fn(&str) -> Option<Vec<u8>> + '_ {
    move |path| {
        let name = path.strip_prefix("src/j/")?;
        row.files
            .iter()
            .find(|(file, _)| *file == name)
            .map(|(_, bytes)| bytes.to_vec())
    }
}

#[test]
fn each_row_walks_or_refuses_as_it_states() {
    for row in ROWS {
        let expected = match row.outcome {
            Ok(paths) => Ok(paths.iter().map(|path| format!("src/j/{path}")).collect()),
            Err((file, line, form)) => Err(Refusal {
                file: format!("src/j/{file}"),
                line,
                form,
            }),
        };
        assert_eq!(production("j", &tree(row)), expected, "{}", row.name);
    }
}

#[test]
fn each_form_of_refusal_has_a_row_beside_a_control_that_walks() {
    for form in FORMS {
        assert!(
            ROWS.iter()
                .any(|row| matches!(row.outcome, Err((_, _, refused)) if refused == form)),
            "{form:?} has no row"
        );
    }
    let names: BTreeSet<&str> = ROWS.iter().map(|row| row.name).collect();
    assert_eq!(names.len(), ROWS.len(), "two rows share a name");
    for row in ROWS {
        match (row.outcome, row.control) {
            (Err(_), Some(name)) => {
                let control = ROWS
                    .iter()
                    .find(|other| other.name == name)
                    .unwrap_or_else(|| panic!("{}: no row is named {name}", row.name));
                assert!(
                    control.outcome.is_ok() && production("j", &tree(control)).is_ok(),
                    "{}: the control {name} is refused",
                    row.name
                );
            }
            (Err(_), None) => panic!("{} names no control", row.name),
            (Ok(_), Some(_)) => panic!("{} walks and names a control", row.name),
            (Ok(_), None) => {}
        }
    }
}

#[test]
fn a_module_inside_a_gated_function_fails_the_case_by_its_name() {
    let row = ROWS
        .iter()
        .find(|row| {
            row.name
                == "a module inside a function under a cfg that holds test among other predicates"
        })
        .expect("the row stands in ROWS");
    let walked = production("j", &tree(row)).expect("the row walks");
    let hashed: BTreeSet<String> = row
        .files
        .iter()
        .map(|(file, _)| format!("src/j/{file}"))
        .filter(|path| hashed_by_name(path))
        .collect();
    assert_eq!(
        faults("j", &walked, &hashed, &[], &[]),
        [
            "src/j/h_tests.rs: the declarations reach it and the build script leaves it out; put it on \
          PRODUCTION"
        ]
    );
}

/// `chaos_tools` returns the sorted root files of the entries of `src/tools/` whose names start with
/// `chaos_`.
fn chaos_tools() -> Vec<String> {
    let tools = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tools");
    let mut roots = Vec::new();
    for entry in fs::read_dir(&tools).unwrap_or_else(|error| panic!("src/tools: {error}")) {
        let entry = entry.unwrap_or_else(|error| panic!("src/tools: {error}"));
        let name = entry.file_name();
        let Some(name) = name.to_str().filter(|name| name.starts_with("chaos_")) else {
            continue;
        };
        let directory = entry
            .file_type()
            .unwrap_or_else(|error| panic!("src/tools/{name}: {error}"))
            .is_dir();
        if name.ends_with(".rs") {
            roots.push(format!("src/tools/{name}"));
        } else if directory {
            roots.push(format!("src/tools/{name}/mod.rs"));
        }
    }
    roots.sort_unstable();
    roots
}

#[test]
fn the_chaos_judges_hash_what_the_chaos_tools_reach() {
    let tools = chaos_tools();
    assert!(tools.len() >= 10, "{tools:?}");
    assert_eq!(judges::SHARING, ["chaos_harness", "chaos_judges"]);
    let mut reached = chaos_reach(&checkout, &tools).unwrap_or_else(|fault| panic!("{fault}"));
    reached.extend(INPUTS.map(str::to_owned));
    for judge in judges::SHARING {
        let hashed: BTreeSet<String> = judges::files(judge)
            .expect("a chaos judge has files")
            .iter()
            .map(|path| (*path).to_owned())
            .collect();
        let mut found = Vec::new();
        let lists = "the case's INPUTS, the build script's CHAOS_INPUTS and frozen_paths of \
                     chaos/project.yaml name the same build inputs";
        for path in reached.difference(&hashed) {
            found.push(if path.starts_with("../") {
                format!("{path}: INPUTS names it and CHAOS_INPUTS leaves it out; {lists}")
            } else {
                format!(
                    "{path}: a chaos tool reaches it and the build script leaves it out of {judge}; \
                     put it on CHAOS_FILES, or on PRODUCTION under a directory of \
                     CHAOS_DIRECTORIES, and add it to frozen_paths of chaos/project.yaml"
                )
            });
        }
        for path in hashed.difference(&reached) {
            found.push(if path.starts_with("../") {
                format!("{path}: CHAOS_INPUTS names it and INPUTS leaves it out; {lists}")
            } else {
                format!(
                    "{path}: the build script hashes it for {judge} and no chaos tool reaches it; \
                     take it off CHAOS_FILES, or put it on TEST_ONLY under a directory of \
                     CHAOS_DIRECTORIES"
                )
            });
        }
        assert!(found.is_empty(), "{}", found.join("\n"));
    }
    let bytes_of = |path: &str| checkout(path).unwrap_or_else(|| panic!("{path} is a file"));
    let read =
        |path: &str| String::from_utf8(bytes_of(path)).unwrap_or_else(|_| panic!("{path}: UTF-8"));
    let script = read("build.rs");
    let reader = "src/chaos_contract/projection.rs";
    assert!(
        script.contains(&format!("#[path = \"{reader}\"]\nmod projection;\n")),
        "the build script compiles the reader of the two projections from {reader}"
    );
    assert!(
        reached.contains(reader),
        "{reader}: the chaos judges hash the reader the build script compiles"
    );
    for judge in judges::SHARING {
        for path in judges::files(judge).expect("a chaos judge has files") {
            assert_eq!(
                Input::of(path),
                projected(path),
                "{path}: a digest holds the workflow and the lock file as projections and each \
                 other file whole"
            );
        }
    }
    let workflow = bytes_of("../../.github/workflows/agent-checks.yml");
    let line = pin_line_of(&workflow).expect("the checkout's pin holds `!` to `~` alone");
    let line = displayed(&line);
    hashed("../../.github/workflows/agent-checks.yml", &workflow);
    assert!(
        read("../../scripts/tool.sh").contains("STABLE: "),
        "the launcher reads its pin from the workflow's line \"{line}\""
    );
    let lock = bytes_of("../../Cargo.lock");
    hashed("../../Cargo.lock", &lock);
    let (_, packages) = closure_of(&lock);
    let held = |name: &str| packages.iter().any(|(package, _)| package == name);
    assert!(
        held("kestrike-tools"),
        "the closure starts at the tools package"
    );
    let manifest = read("Cargo.toml");
    let mut section = "";
    let mut named = 0;
    for line in manifest.lines() {
        if line.starts_with('[') {
            section = line;
        } else if let Some((name, _)) = line.split_once(" = ")
            && matches!(
                section,
                "[dependencies]" | "[build-dependencies]" | "[dev-dependencies]"
            )
        {
            named += 1;
            assert!(
                held(name),
                "{name}: {section} of the package's manifest names it and the closure leaves it out"
            );
        }
    }
    assert!(named >= 3, "the manifest names the package's dependencies");
    let listed = lines_of(&lock).contains(&b"name = \"kestrike\"".as_slice());
    assert!(
        listed && !held("kestrike"),
        "the closure leaves out the cache crate, which the tools package does not depend on"
    );
}

/// `frozen_in` reads the entries of `frozen_paths` from the text of a project file as the validator
/// reads them.
fn frozen_in(project: &str) -> Vec<String> {
    kestrike_tools::chaos_contract::yaml_list(&Text::from(project), "frozen_paths", None)
        .iter()
        .map(ToString::to_string)
        .collect()
}

/// `frozen_paths` returns the entries of `frozen_paths` in `chaos/project.yaml` of this checkout.
fn frozen_paths() -> Vec<String> {
    let project = top().join("chaos/project.yaml");
    let text =
        fs::read_to_string(&project).unwrap_or_else(|error| panic!("chaos/project.yaml: {error}"));
    let frozen = frozen_in(&text);
    assert!(frozen.len() >= 5, "{frozen:?}");
    frozen
}

/// `covers` applies the validator's rule: `entry` without its trailing slashes equals `below` or is a
/// directory above it.
fn covers(entry: &str, below: &str) -> bool {
    kestrike_tools::chaos_contract::under(&Text::from(below), &[Text::from(entry)])
}

#[test]
fn the_frozen_paths_are_read_and_matched_as_the_validator_does() {
    let project = "scope:\n  - a/\nfrozen_paths:\n  - a/\n\n  # a note\n  - b/c.rs\n  -  d \nfreeze: x\n  - e\n";
    assert_eq!(frozen_in(project), ["a/", "b/c.rs", "d"]);
    assert!(covers("a/", "a/b") && covers("a", "a/b") && covers("a/", "a"));
    assert!(!covers("a/", "ab") && !covers("a/b", "a") && !covers("b/c.rs", "b/c.rs.orig"));
}

/// `CONTRACT` exempts the contract's own files from the requirement that each `frozen_paths` entry
/// cover a hashed file.
const CONTRACT: [&str; 2] = ["chaos/approval-policy.md", "chaos/project.yaml"];

#[test]
fn the_frozen_paths_cover_each_hashed_file_of_the_chaos_judges() {
    let frozen = frozen_paths();
    let mut found = Vec::new();
    let mut hashed = BTreeSet::new();
    for judge in judges::SHARING {
        for path in judges::files(judge).expect("a chaos judge has files") {
            let below = judges::below_top(path);
            if !frozen.iter().any(|entry| covers(entry, &below)) {
                found.push(format!(
                    "{below}: {judge} hashes it and frozen_paths of chaos/project.yaml leaves it out"
                ));
            }
            hashed.insert(below);
        }
    }
    for input in INPUTS {
        let below = judges::below_top(input);
        assert!(
            !below.starts_with("..") && hashed.contains(&below),
            "{input}"
        );
    }
    for entry in &frozen {
        if CONTRACT.contains(&entry.as_str()) {
            continue;
        }
        if !hashed.iter().any(|below| covers(entry, below)) {
            found.push(format!(
                "{entry}: frozen_paths of chaos/project.yaml names it and no chaos judge hashes a file there"
            ));
        }
    }
    found.sort_unstable();
    found.dedup();
    assert!(found.is_empty(), "{}", found.join("\n"));
}

/// `chaos_reach` reads each reached module from its default file. This case holds the crate's root and
/// the package's manifest to that reading: each reached module has a plain declaration in the crate's
/// root, and the manifest leaves the library's root, the binary's root and the build script at Cargo's
/// default paths.
#[test]
fn the_crate_root_and_the_manifest_bind_each_reached_module_to_its_own_file() {
    let reached = chaos_reach(&checkout, &chaos_tools()).unwrap_or_else(|fault| panic!("{fault}"));
    let modules: BTreeSet<&str> = reached
        .iter()
        .filter_map(|file| file.strip_prefix("src/"))
        .filter_map(|below| below.split('/').next())
        .map(|first| first.strip_suffix(".rs").unwrap_or(first))
        .filter(|module| !["lib", "main"].contains(module))
        .collect();
    assert!(
        modules.contains("json") && modules.contains("chaos_judges"),
        "{modules:?}"
    );
    let text = String::from_utf8(checkout("src/lib.rs").expect("the crate's root is a file"))
        .expect("the crate's root is UTF-8");
    let tokens = rust_tokens::read(&text).expect("the crate's root lexes");
    let walk = Walk::new("src/lib.rs", false, &text, &tokens);
    let top = walk.siblings.get(&None).cloned().unwrap_or_default();
    let (mut found, mut declared, mut attributes) = (Vec::new(), BTreeSet::new(), Vec::new());
    let mut at = 0;
    while at < top.len() {
        let index = top[at];
        if walk.outer(&top, at) {
            attributes.push(top[at + 1]);
            at += 2;
            continue;
        }
        let name = top.get(at + 1).map_or("", |&name| walk.spelled(name));
        if walk.is(index, "mod") && modules.contains(name) {
            let line = walk.line(index);
            declared.insert(name);
            if !top.get(at + 2).is_some_and(|&end| walk.is(end, ";")) {
                found.push(format!(
                    "src/lib.rs:{line}: the reached module {name} is declared with a body or another form"
                ));
            }
            for &brackets in &attributes {
                let spelled: String = walk.spelled(brackets).split_whitespace().collect();
                let bound = matches!(walk.attribute(brackets), Some("path" | "cfg" | "cfg_attr"));
                if bound && spelled != "[cfg(target_os=\"linux\")]" {
                    found.push(format!(
                        "src/lib.rs:{line}: the reached module {name} is declared under {spelled}, which \
                         chaos_reach does not follow"
                    ));
                }
            }
        }
        if walk.is(index, ";") || walk.bracket(index) == Some(Bracket::Brace) {
            attributes.clear();
        }
        at += 1;
    }
    for module in modules.difference(&declared) {
        found.push(format!(
            "src/lib.rs: no declaration of the reached module {module}"
        ));
    }
    let manifest = String::from_utf8(checkout("Cargo.toml").expect("the manifest is a file"))
        .expect("the manifest is UTF-8");
    let mut section = "";
    for (number, line) in manifest.lines().enumerate() {
        let line = line.trim();
        if line.starts_with('[') {
            section = line;
            continue;
        }
        let key = line.split('=').next().unwrap_or_default().trim();
        let bound = matches!(
            (section, key),
            ("[lib]" | "[[bin]]", "path") | ("[package]", "build")
        ) || ["lib.path", "bin.path", "package.build"].contains(&key);
        if bound {
            found.push(format!(
                "Cargo.toml:{}: {key} of {section} names a root file, which chaos_reach takes at its \
                 default place",
                number + 1
            ));
        }
    }
    assert!(found.is_empty(), "{}", found.join("\n"));
}

fn top() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn the_tree_digest_of_this_checkout_is_the_builds_digest() {
    for judge in NAMES {
        let digest = judges::tree_digest(judge, &top()).unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(Some(digest.as_str()), judges::digest(judge), "{judge}");
    }
    for other in ["", "gameday", "tools", "selector/", "../selector"] {
        assert!(
            matches!(
                judges::tree_digest(other, &top()),
                Err(judges::TreeError::Name)
            ),
            "{other:?}"
        );
    }
}

/// `shared_above` returns each member of `parent`'s lineage, from `parent` up to the root, that a
/// user other than this one and root owns or that group or others can write, the rule of the
/// library's `shared_directories`. It takes a resolved path and reads each member's own status,
/// following no link and passing over no member, where the library's listing judges a link by its
/// target and passes over an absent member.
///
/// # Panics
///
/// `shared_above` panics, naming the member, where a member's status does not read and where a
/// member is no directory.
#[cfg(target_os = "linux")]
fn shared_above(parent: &Path) -> Vec<std::path::PathBuf> {
    use std::os::unix::fs::MetadataExt;
    let user = rustix::process::getuid().as_raw();
    let shared = parent.ancestors().filter(|member| {
        let status = fs::symlink_metadata(member)
            .unwrap_or_else(|error| panic!("{}: {error}", member.display()));
        assert!(status.is_dir(), "{} is no directory", member.display());
        ![user, 0].contains(&status.uid()) || status.mode() & kestrike_tools::ownership::SHARED != 0
    });
    shared.map(Path::to_path_buf).collect()
}

/// `scratch` makes a directory of the checked helper under the scratch root, where no user other
/// than this one and root can write a directory of the root's lineage.
#[cfg(target_os = "linux")]
fn scratch() -> Scratch {
    let root = crate::scratch_support::scratch_root();
    let parent = root
        .canonicalize()
        .unwrap_or_else(|error| panic!("{}: {error}", root.display()));
    let shared = shared_above(&parent);
    assert!(
        shared.is_empty(),
        "{shared:?}: another user can write a directory above the scratch root"
    );
    Scratch::within(&parent, "judge-digests")
}

/// The suite's look above the scratch root reads each member of the lineage as it stands. For a
/// path through a link to a private directory and for a path below an absent directory, which a
/// resolved path holds only where the lineage changes behind the resolution, it panics and names
/// the member.
#[cfg(target_os = "linux")]
#[test]
fn the_look_above_the_scratch_root_follows_no_link_and_passes_over_no_member() {
    use std::os::unix::fs::{DirBuilderExt, symlink};
    let scratch = scratch();
    let inner = scratch.0.join("private/inner");
    let mut private = fs::DirBuilder::new();
    private.mode(0o700).recursive(true);
    private.create(&inner).expect("the directories are made");
    symlink("private", scratch.0.join("link")).expect("the link is made");
    assert_eq!(shared_above(&inner), Vec::<std::path::PathBuf>::new());
    let refusal = |path: &Path| {
        let refused = std::panic::catch_unwind(|| shared_above(path));
        let panic = refused.expect_err("the member is refused");
        let said = panic.downcast_ref::<String>();
        said.expect("the refusal is a formatted text").clone()
    };
    let link = scratch.0.join("link");
    assert_eq!(
        refusal(&link.join("inner")),
        format!("{} is no directory", link.display())
    );
    let absent = scratch.0.join("absent/inner");
    let said = refusal(&absent);
    assert!(
        said.starts_with(&format!("{}: ", absent.display())),
        "{said}"
    );
}

/// `put` writes `bytes` to a new file at package-relative `path`, creating its directories.
#[cfg(target_os = "linux")]
fn put(scratch: &Scratch, path: &str, bytes: &[u8]) {
    use std::io::Write;
    let at = scratch.0.join(judges::below_top(path));
    let directory = at.parent().expect("a file has a directory");
    fs::create_dir_all(directory).unwrap_or_else(|error| panic!("{path}: {error}"));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&at)
        .unwrap_or_else(|error| panic!("{path}: {error}"));
    file.write_all(bytes)
        .unwrap_or_else(|error| panic!("{path}: {error}"));
}

#[cfg(target_os = "linux")]
fn digest_in(scratch: &Scratch, judge: &str) -> Result<String, judges::TreeError> {
    judges::tree_digest(judge, &scratch.0)
}

/// `planted` writes into a new scratch tree each path of `files(judge)` with its own path as its bytes.
#[cfg(target_os = "linux")]
fn planted(judge: &str) -> (Scratch, Vec<(&'static str, Vec<u8>)>) {
    let scratch = scratch();
    let files: Vec<(&str, Vec<u8>)> = judges::files(judge)
        .expect("a judge has files")
        .iter()
        .map(|path| {
            let bytes = match projected(path) {
                None => path.as_bytes(),
                Some(Input::Lock) => PLANTED_LOCK.as_bytes(),
                Some(Input::Pin) => PLANTED_WORKFLOW.as_bytes(),
            };
            (*path, bytes.to_vec())
        })
        .collect();
    for (path, bytes) in &files {
        put(&scratch, path, bytes);
    }
    (scratch, files)
}

/// The lock file of a planted tree: the tools package depends on `held`, and `beside` is an
/// entry no dependency list names.
const PLANTED_LOCK: &str = "\
version = 4

[[package]]
name = \"beside\"
version = \"0.1.0\"

[[package]]
name = \"held\"
version = \"1.0.0\"
source = \"registry+https://github.com/rust-lang/crates.io-index\"
checksum = \"0000000000000000000000000000000000000000000000000000000000000000\"

[[package]]
name = \"kestrike-tools\"
version = \"0.1.0\"
dependencies = [
 \"held\",
]
";

const PLANTED_WORKFLOW: &str = "name: checks\nenv:\n  STABLE: \"1.99.0\"\njobs:\n";

#[test]
fn the_case_s_readings_and_the_reader_agree_behind_blank_lines_and_beside_lines_like_a_pin() {
    let lock = "../../Cargo.lock";
    let beside = "[[package]]\nname = \"beside\"\nversion = \"0.1.0\"\n\n";
    let held = PLANTED_LOCK.replacen(beside, "", 1);
    assert_ne!(held, PLANTED_LOCK);
    let closure = hashed(lock, PLANTED_LOCK.as_bytes());
    assert_eq!(closure, hexdigest(held.as_bytes()));
    let entry = "\n\n[[package]]";
    let spaced = [
        (
            "two blank lines ahead of each entry",
            PLANTED_LOCK.replace(entry, "\n\n\n[[package]]"),
        ),
        (
            "three blank lines ahead of each entry",
            PLANTED_LOCK.replace(entry, "\n\n\n\n[[package]]"),
        ),
        (
            "two blank lines ahead of the last entry",
            PLANTED_LOCK.replace(
                "\n\n[[package]]\nname = \"k",
                "\n\n\n[[package]]\nname = \"k",
            ),
        ),
        ("blank lines at the head", format!("\n\n\n{PLANTED_LOCK}")),
        ("blank lines at the end", format!("{PLANTED_LOCK}\n\n\n")),
    ];
    for (row, text) in &spaced {
        assert_ne!(text, PLANTED_LOCK, "{row}");
        let (_, packages) = closure_of(text.as_bytes());
        let names: Vec<&str> = packages.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["held", "kestrike-tools"], "{row}");
        assert_eq!(hashed(lock, text.as_bytes()), closure, "{row}");
    }

    let workflow = "../../.github/workflows/agent-checks.yml";
    let pin = hashed(workflow, PLANTED_WORKFLOW.as_bytes());
    assert_eq!(pin, hexdigest(b"  STABLE: \"1.99.0\"\n"));
    let with = |from: &str, to: &str| PLANTED_WORKFLOW.replace(from, to);
    let alike = [
        (
            "an empty value on the line before",
            with("env:\n", "env:\n  STABLE: \"\"\n"),
        ),
        (
            "an unclosed value on the line before",
            with("env:\n", "env:\n  STABLE: \"x\n"),
        ),
        (
            "an unclosed value before a lone carriage return",
            with("env:\n", "env:\n  STABLE: \"x\r"),
        ),
        (
            "an empty value on the line behind",
            with("jobs:\n", "  STABLE: \"\"\njobs:\n"),
        ),
        (
            "an unclosed value on the last line",
            format!("{PLANTED_WORKFLOW}  STABLE: \"x"),
        ),
    ];
    for (row, text) in &alike {
        assert_ne!(text, PLANTED_WORKFLOW, "{row}");
        assert_eq!(hashed(workflow, text.as_bytes()), pin, "{row}");
    }
    let graphic = with("1.99.0", "!~");
    assert_eq!(
        hashed(workflow, graphic.as_bytes()),
        hexdigest(b"  STABLE: \"!~\"\n"),
        "the first and the last ASCII graphic byte"
    );
    let outside: [(&str, &[u8]); 7] = [
        ("a NUL byte", b"1.99\0.0"),
        ("a tab", b"1.99\t.0"),
        ("a space", b"1.99 .0"),
        ("the byte 0x7f", b"1.99.0\x7f"),
        ("U+00A0", "1.99\u{a0}.0".as_bytes()),
        ("U+2003", "1.99\u{2003}.0".as_bytes()),
        ("a byte that is no UTF-8", b"1.99\xff.0"),
    ];
    for (row, pin) in outside {
        let bytes = [b"env:\n  STABLE: \"", pin, b"\"\njobs:\n"].concat();
        assert_eq!(pin_line_of(&bytes), None, "{row}");
        let refusal = Input::Pin.sha256(&bytes).expect_err(row);
        assert!(refusal.reason().contains("no single STABLE"), "{row}");
    }
}

#[test]
fn the_case_s_readings_and_the_reader_agree_on_a_byte_outside_utf_8_off_the_lines_they_hash() {
    let workflow = "../../.github/workflows/agent-checks.yml";
    let (head, tail) = PLANTED_WORKFLOW
        .split_once("  STABLE: ")
        .expect("the planted pin");
    let marked = [head.as_bytes(), b"# \xff\n  STABLE: ", tail.as_bytes()].concat();
    assert!(std::str::from_utf8(&marked).is_err());
    let pin = hexdigest(b"  STABLE: \"1.99.0\"\n");
    assert_eq!(hashed(workflow, &marked), pin);

    let lock = "../../Cargo.lock";
    let marked = [b"# \xff\n".as_slice(), PLANTED_LOCK.as_bytes()].concat();
    let beside = "[[package]]\nname = \"beside\"\nversion = \"0.1.0\"\n\n";
    let held = PLANTED_LOCK.replacen(beside, "", 1);
    assert_eq!(hashed(lock, &marked), hexdigest(held.as_bytes()));
}

#[test]
fn the_case_s_reading_and_the_reader_hash_a_byte_outside_utf_8_behind_the_pin_as_it_stands() {
    let workflow = "../../.github/workflows/agent-checks.yml";
    let (head, tail) = PLANTED_WORKFLOW
        .split_once("\"1.99.0\"")
        .expect("the planted pin");
    let trailed = [head.as_bytes(), b"\"1.99.0\" # \xff", tail.as_bytes()].concat();
    let line = hexdigest(b"  STABLE: \"1.99.0\" # \xff\n");
    assert_eq!(hashed(workflow, &trailed), line);
}

#[test]
fn the_inventory_counts_whole_entry_lines_and_shows_each_byte_of_a_pin_line() {
    let beside = "[[package]]\nname = \"beside\"\nversion = \"0.1.0\"\n\n";
    let reached = PLANTED_LOCK.replacen(beside, "", 1);
    assert_ne!(reached, PLANTED_LOCK);
    let marked = [b"# \xff [[package]]\n".as_slice(), reached.as_bytes()].concat();
    let (_, packages) = closure_of(&marked);
    assert_eq!(
        entries_of(&marked),
        packages.len(),
        "a comment line that ends in `[[package]]` starts no entry, so the tools package reaches \
         each entry counted"
    );
    assert_eq!(
        displayed(b"  STABLE: \"1.99.0\" # \xff \t\n"),
        r#"  STABLE: \"1.99.0\" # \xff \t"#,
        "the display keeps each byte of the line and leaves out its line feed"
    );
}

#[test]
fn the_byte_readers_split_and_trim_as_the_string_methods_do() {
    let texts = [
        "",
        "\n",
        "a",
        "a\n",
        "a\r\n",
        "a\r",
        "a\rb\n",
        "a\r\r\n",
        "\r\n\r\n",
        "a\n\nb",
        "a\r\n\nb\r",
    ];
    for text in texts {
        let lines: Vec<&[u8]> = text.lines().map(str::as_bytes).collect();
        assert_eq!(lines_of(text.as_bytes()), lines, "{text:?}");
    }
    let texts = [
        "", "a", "\"", "\"\"", "\"a\"", "a\"", "\"a", "\"a\"b\"", "(a)", "((a) b))", ")(",
    ];
    for text in texts {
        for ends in ["\"", "()"] {
            let kept = text.trim_matches(|letter| ends.contains(letter));
            let row = format!("{text:?} trimmed of {ends:?}");
            assert_eq!(
                trimmed(text.as_bytes(), ends.as_bytes()),
                kept.as_bytes(),
                "{row}"
            );
        }
    }
}

/// The lock file of [`PLANTED_LOCK`] with `held`, which the tools package reaches, as the first
/// entry on the line behind the `version` line.
const HEADED_LOCK: &str = "\
version = 4
[[package]]
name = \"held\"
version = \"1.0.0\"
source = \"registry+https://github.com/rust-lang/crates.io-index\"
checksum = \"0000000000000000000000000000000000000000000000000000000000000000\"

[[package]]
name = \"beside\"
version = \"0.1.0\"

[[package]]
name = \"kestrike-tools\"
version = \"0.1.0\"
dependencies = [
 \"held\",
]
";

#[test]
fn the_case_s_reading_and_the_reader_take_a_reached_first_entry_on_the_line_behind_the_version() {
    let lock = "../../Cargo.lock";
    let beside = "[[package]]\nname = \"beside\"\nversion = \"0.1.0\"\n\n";
    let held = HEADED_LOCK
        .replacen(beside, "", 1)
        .replacen("version = 4\n", "version = 4\n\n", 1);
    assert_eq!(held.matches("[[package]]").count(), 2);
    let rows = [
        (
            "the entry on the line behind the version",
            HEADED_LOCK.to_owned(),
        ),
        (
            "a blank line between the version and the entry",
            HEADED_LOCK.replacen("version = 4\n", "version = 4\n\n", 1),
        ),
        (
            "a comment ahead of the version",
            format!("# This file is generated by Cargo.\n{HEADED_LOCK}"),
        ),
        ("blank lines at the end", format!("{HEADED_LOCK}\n\n")),
    ];
    for (row, text) in &rows {
        let (closure, packages) = closure_of(text.as_bytes());
        let names: Vec<&str> = packages.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["held", "kestrike-tools"], "{row}");
        assert_eq!(closure, held.as_bytes(), "{row}");
        assert_eq!(
            hashed(lock, text.as_bytes()),
            hexdigest(held.as_bytes()),
            "{row}"
        );
    }
    let whole = HEADED_LOCK.replace("version = \"1.0.0\"", "version = \"1.0.1\"");
    assert_ne!(
        hashed(lock, whole.as_bytes()),
        hexdigest(held.as_bytes()),
        "the first entry's bytes stand in the closure"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn a_tree_digest_changes_with_each_hashed_file_and_with_no_other() {
    for judge in NAMES {
        let (scratch, mut files) = planted(judge);
        let home = format!("src/{judge}");
        assert_eq!(
            digest_in(&scratch, judge).expect("the planted tree"),
            digest_of(&files),
            "{judge}"
        );
        for left_out in [
            "extra_tests.rs",
            "extra_support.rs",
            "rows_recorded.json",
            "recorded_rows.json",
            "notes.md",
            ".hidden.rs",
            ".gen/table.rs",
        ] {
            put(&scratch, &format!("{home}/{left_out}"), b"left out");
        }
        put(&scratch, "src/beside.rs", b"beside");
        for beside in [
            "../../Cargo.toml.orig",
            "../../.cargo/mutants.toml",
            "../../scripts/other.sh",
        ] {
            put(&scratch, beside, b"beside");
        }
        assert_eq!(
            digest_in(&scratch, judge).expect("left-out files"),
            digest_of(&files),
            "{judge}"
        );
        let mut seen = BTreeSet::from([digest_of(&files)]);
        for at in 0..files.len() {
            let path = files[at].0;
            let file = scratch.0.join(judges::below_top(path));
            let text = String::from_utf8(files[at].1.clone()).expect("a planted file is UTF-8");
            let (outside, inside) = match projected(path) {
                None => (None, format!("{text}\n")),
                Some(Input::Lock) => (
                    Some(text.replace(
                        "name = \"beside\"\nversion = \"0.1.0\"",
                        "name = \"beside\"\nversion = \"0.2.0\"\ndependencies = [\n \"held\",\n]",
                    )),
                    text.replace(
                        "name = \"held\"\nversion = \"1.0.0\"",
                        "name = \"held\"\nversion = \"1.0.1\"",
                    ),
                ),
                Some(Input::Pin) => (
                    Some(format!("# a line\n{text}  build:\n    run: cargo test\n")),
                    text.replace("1.99.0", "1.99.1"),
                ),
            };
            if let Some(outside) = outside {
                assert_ne!(outside, text, "{path}: the file changes");
                fs::write(&file, &outside).expect("the file is rewritten");
                let kept = digest_in(&scratch, judge).expect("a change outside the projection");
                assert!(seen.contains(&kept), "{path}: the digest moved");
                files[at].1 = outside.into_bytes();
                assert_eq!(kept, digest_of(&files), "{path}");
            }
            assert_ne!(inside, text, "{path}: the file changes");
            files[at].1 = inside.into_bytes();
            fs::write(&file, &files[at].1).expect("the file is rewritten");
            let changed = digest_in(&scratch, judge).expect("a changed file");
            assert_eq!(changed, digest_of(&files), "{path}");
            assert!(seen.insert(changed), "{path}: the digest stayed");
        }
        let added = format!("{home}/deeper/added.rs");
        put(&scratch, &added, b"added");
        files.push((added.as_str(), b"added".to_vec()));
        files.sort_unstable_by(|left, right| left.0.as_bytes().cmp(right.0.as_bytes()));
        assert_eq!(
            digest_in(&scratch, judge).expect("an added file"),
            digest_of(&files),
            "{judge}"
        );
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_tree_digest_stops_where_the_build_script_stops() {
    use judges::TreeError;
    use std::os::unix::fs::symlink;
    let judge = "chaos_judges";
    let entry_at = |result: Result<String, TreeError>, scratch: &Scratch, below: &str| match result
    {
        Err(TreeError::Entry { path, .. }) => assert_eq!(path, scratch.0.join(below)),
        other => panic!("{below}: {other:?}"),
    };
    let io_at =
        |result: Result<String, TreeError>, scratch: &Scratch, below: &str, code: i32| match result
        {
            Err(TreeError::Io { path, error }) => {
                assert_eq!(path, scratch.0.join(below));
                assert_eq!(error.raw_os_error(), Some(code), "{below}");
            }
            other => panic!("{below}: {other:?}"),
        };
    let package = judges::PACKAGE;
    let home = format!("{package}/src/{judge}");

    let plain = format!("{package}/src/selector");
    let empty = scratch();
    io_at(
        digest_in(&empty, "selector"),
        &empty,
        "crates",
        libc::ENOENT,
    );
    fs::create_dir_all(empty.0.join(&plain)).expect("directories");
    entry_at(digest_in(&empty, "selector"), &empty, &plain);
    put(&empty, "src/selector/only_tests.rs", b"");
    entry_at(digest_in(&empty, "selector"), &empty, &plain);

    let (hollow, _) = planted(judge);
    fs::remove_dir_all(hollow.0.join(&home)).expect("the judge's directory is removed");
    io_at(digest_in(&hollow, judge), &hollow, &home, libc::ENOENT);
    fs::create_dir(hollow.0.join(&home)).expect("a directory");
    entry_at(digest_in(&hollow, judge), &hollow, &home);

    let (linked, _) = planted(judge);
    symlink("mod.rs", linked.0.join(&home).join("link.rs")).expect("a link");
    entry_at(
        digest_in(&linked, judge),
        &linked,
        &format!("{home}/link.rs"),
    );

    let (hidden, files) = planted(judge);
    symlink("mod.rs", hidden.0.join(&home).join(".link.rs")).expect("a link");
    assert_eq!(
        digest_in(&hidden, judge).expect("a hidden link"),
        digest_of(&files)
    );

    let (spelled, _) = planted(judge);
    put(&spelled, &format!("src/{judge}/a\\b.rs"), b"");
    entry_at(
        digest_in(&spelled, judge),
        &spelled,
        &format!("{home}/a\\b.rs"),
    );

    let above = [
        "crates",
        package,
        &format!("{package}/src"),
        home.as_str(),
        ".cargo",
        ".github",
        ".github/workflows",
        "scripts",
    ];
    for above in above {
        let (moved, _) = planted(judge);
        let real = moved.0.join("real");
        fs::rename(moved.0.join(above), &real).expect("the directory moves");
        symlink(&real, moved.0.join(above)).expect("a link");
        entry_at(digest_in(&moved, judge), &moved, above);
    }

    let (directories, outside) = judges::shared(judge).expect("a judge shares or not");
    assert!(!directories.is_empty() && !outside.is_empty());
    for directory in directories {
        let (moved, _) = planted(judge);
        let below = format!("{package}/{directory}");
        let real = moved.0.join("real");
        fs::rename(moved.0.join(&below), &real).expect("the directory moves");
        symlink(&real, moved.0.join(&below)).expect("a link");
        entry_at(digest_in(&moved, judge), &moved, &below);
    }
    let inputs = judges::inputs(judge).expect("a judge has inputs or none");
    assert_eq!(inputs, INPUTS);
    for path in outside.iter().chain(inputs) {
        let below = judges::below_top(path);
        let (absent, _) = planted(judge);
        fs::remove_file(absent.0.join(&below)).expect("the file is removed");
        io_at(digest_in(&absent, judge), &absent, &below, libc::ENOENT);
        symlink("/dev/null", absent.0.join(&below)).expect("a link");
        io_at(digest_in(&absent, judge), &absent, &below, libc::ELOOP);
        fs::remove_file(absent.0.join(&below)).expect("the link is removed");
        fs::create_dir(absent.0.join(&below)).expect("a directory");
        entry_at(digest_in(&absent, judge), &absent, &below);
    }
    let refused: [(&str, String, &str); 6] = [
        (
            "Cargo.lock",
            PLANTED_LOCK.replace("source = ", "replaced = "),
            "none of the forms",
        ),
        (
            "Cargo.lock",
            PLANTED_LOCK.replace("checksum = \"0", "checksums = \"0"),
            "none of the forms",
        ),
        (
            "Cargo.lock",
            format!("{PLANTED_LOCK}\n[metadata]\n"),
            "[metadata]",
        ),
        (
            "Cargo.lock",
            PLANTED_LOCK.replace(" \"held\",", " \"held 2.0.0\","),
            "names no entry",
        ),
        (
            "Cargo.lock",
            PLANTED_LOCK.replace(
                "name = \"beside\"\nversion = \"0.1.0\"\n",
                "name = \"beside\"\nversion = \"0.1.0\"\ndependencies = [\n \"held 1.0.0 x\",\n]\n",
            ),
            "ambiguous",
        ),
        (
            ".github/workflows/agent-checks.yml",
            PLANTED_WORKFLOW.replace("STABLE", "UNSTABLE"),
            "no single STABLE",
        ),
    ];
    for (below, text, word) in refused {
        let (unread, _) = planted(judge);
        fs::write(unread.0.join(below), &text).expect("the input is rewritten");
        for result in [
            digest_in(&unread, judge),
            judges::tree_digest_reserving(judge, &unread.0),
        ] {
            match result {
                Err(TreeError::Entry { path, reason }) => {
                    assert_eq!(path, unread.0.join(below));
                    assert!(reason.contains(word), "{below}: {reason}");
                }
                other => panic!("{below}: {other:?}"),
            }
        }
    }
    let (lacking, _) = planted(judge);
    fs::remove_dir_all(lacking.0.join("scripts")).expect("the directory is removed");
    io_at(
        digest_in(&lacking, judge),
        &lacking,
        "scripts",
        libc::ENOENT,
    );

    let legacy = ".cargo/config";
    let (replaced, files) = planted(judge);
    let at = replaced.0.join(legacy);
    symlink("nowhere", &at).expect("a dangling link");
    entry_at(digest_in(&replaced, judge), &replaced, legacy);
    fs::remove_file(&at).expect("the link is removed");
    fs::create_dir(&at).expect("a directory");
    entry_at(digest_in(&replaced, judge), &replaced, legacy);
    fs::remove_dir(&at).expect("the directory is removed");
    assert_eq!(
        digest_in(&replaced, judge).expect("the planted tree again"),
        digest_of(&files)
    );
    fs::write(&at, b"[build]\n").expect("a file");
    entry_at(digest_in(&replaced, judge), &replaced, legacy);
    entry_at(digest_in(&replaced, "chaos_harness"), &replaced, legacy);
    let (plain, files) = planted("selector");
    put(&plain, "../../.cargo/config", b"[build]\n");
    assert_eq!(
        digest_in(&plain, "selector").expect("a judge with no build input"),
        digest_of(&files)
    );
}

/// `inventory` returns one row for each hashed file of `judge`, in the order of the digest's lines: the
/// file's path from the package's directory and the SHA-256 its digest line holds, which `hashed`
/// derives from the checkout's file.
fn inventory(judge: &str) -> Vec<(&'static str, String)> {
    judges::files(judge)
        .expect("a chaos judge has files")
        .iter()
        .map(|path| {
            let bytes = checkout(path).unwrap_or_else(|| panic!("{path} is a file"));
            (*path, hashed(path, &bytes))
        })
        .collect()
}

#[test]
fn a_listing_of_the_package_names_each_build_input() {
    let judge = "chaos_judges";
    let files = judges::files(judge).expect("a chaos judge has files");
    let package: Vec<(&[u8], bool)> = files
        .iter()
        .filter(|path| !path.starts_with("../"))
        .map(|path| (path.as_bytes(), true))
        .collect();
    assert_eq!(package.len() + INPUTS.len(), files.len());
    assert_eq!(
        judges::listed_files(judge, package.iter().copied()).expect("the package's listing"),
        files
    );
    let above = [
        (b"../../Cargo.lock".as_slice(), false),
        (b"../../scripts", false),
        (b"../../README.md", true),
    ];
    assert_eq!(
        judges::listed_files(judge, package.iter().copied().chain(above))
            .expect("entries above the package"),
        files
    );
    let selector = judges::files("selector").expect("a judge has files");
    let plain = selector.iter().map(|path| (path.as_bytes(), true));
    assert_eq!(
        judges::listed_files("selector", plain).expect("a judge with no inputs"),
        selector
    );
}

#[test]
fn the_build_script_watches_each_hashed_file() {
    let output = Path::new(env!("OUT_DIR"))
        .parent()
        .expect("the script's output directory stands in its build directory")
        .join("output");
    let text =
        fs::read_to_string(&output).unwrap_or_else(|error| panic!("{}: {error}", output.display()));
    let watched: BTreeSet<&str> = text
        .lines()
        .filter_map(|line| line.strip_prefix("cargo::rerun-if-changed="))
        .collect();
    let package = env!("CARGO_MANIFEST_DIR");
    for judge in NAMES {
        for path in judges::files(judge).expect("each name of NAMES has files") {
            assert!(
                watched.contains(format!("{package}/{path}").as_str()),
                "{path}: the build script hashes it for {judge} and prints no watch line for it"
            );
        }
    }
    let configuration = Path::new(package)
        .parent()
        .and_then(Path::parent)
        .expect("the package stands two levels below the top")
        .join(".cargo");
    assert!(
        watched.contains(configuration.to_str().expect("a UTF-8 path")),
        "the build script watches the directory where .cargo/config would stand"
    );
}

/// This case prints the inventory of the chaos judges' digests: one line for each file hashed whole
/// and for each file of `CONTRACT`, in ascending byte order of the paths below the repository's top,
/// as `sha256sum` prints it there; one line `projection` for the lock file and for the workflow, with
/// the SHA-256 of the closure or of the pin line; one line `closure` for each lock file entry the
/// closure holds; and then each judge's digest. Run with `--nocapture`, it shows the lines;
/// `sha256sum -c` at the repository's top checks a saved copy of the whole-file lines.
#[test]
fn the_inventory_of_the_chaos_digests_names_each_build_input_and_derives_each_digest() {
    let [harness, judged] = ["chaos_harness", "chaos_judges"].map(inventory);
    assert_eq!(judges::SHARING, ["chaos_harness", "chaos_judges"]);
    assert_eq!(harness, judged, "the two chaos judges hash one set");
    for judge in judges::SHARING {
        let lines: String = judged
            .iter()
            .map(|(path, digest)| format!("{digest}  {path}\n"))
            .collect();
        assert_eq!(
            judges::digest(judge),
            Some(hexdigest(lines.as_bytes()).as_str()),
            "{judge}"
        );
    }
    let mut rows: Vec<(String, String)> = judged
        .iter()
        .map(|(path, digest)| (judges::below_top(path), digest.clone()))
        .collect();
    let projections: Vec<String> = judged
        .iter()
        .filter(|(path, _)| Input::of(path).is_some())
        .map(|(path, _)| judges::below_top(path))
        .collect();
    assert_eq!(
        projections,
        [".github/workflows/agent-checks.yml", "Cargo.lock"],
        "the digests hold the workflow as its pin line and the lock file as its closure"
    );
    let bytes_at = |path: &str| {
        checkout(&format!("../../{path}")).unwrap_or_else(|| panic!("{path} is a file"))
    };
    for path in CONTRACT {
        rows.push((path.to_owned(), hexdigest(&bytes_at(path))));
    }
    rows.sort_unstable();
    assert!(
        rows.windows(2).all(|pair| pair[0].0 < pair[1].0),
        "a path stands twice"
    );
    assert!(
        rows.iter().all(|(path, _)| Path::new(path)
            .components()
            .all(|part| matches!(part, std::path::Component::Normal(_)))),
        "a path leaves the repository's top"
    );
    for named in [
        ".cargo/config.toml",
        ".github/workflows/agent-checks.yml",
        "Cargo.lock",
        "Cargo.toml",
        "crates/kestrike-tools/Cargo.toml",
        "crates/kestrike-tools/build.rs",
        "crates/kestrike-tools/src/lib.rs",
        "crates/kestrike-tools/src/main.rs",
        "scripts/tool.sh",
    ] {
        assert!(
            rows.iter().any(|(path, _)| path == named),
            "{named}: the chaos judges hash each build input"
        );
    }
    let workflow = ".github/workflows/agent-checks.yml";
    let row = |named: &str| {
        let found = rows.iter().find(|(path, _)| path == named);
        &found.expect("a path read twice has a row").1
    };
    let text = bytes_at(workflow);
    let launcher = bytes_at("scripts/tool.sh");
    assert_eq!(
        hexdigest(&launcher),
        *row("scripts/tool.sh"),
        "scripts/tool.sh: this read's bytes are the ones the inventory hashed"
    );
    let launcher =
        String::from_utf8(launcher).unwrap_or_else(|error| panic!("scripts/tool.sh: {error}"));
    let named: BTreeSet<&str> = launcher
        .split(".github/workflows/")
        .skip(1)
        .map(|rest| {
            let end = rest
                .find(|byte: char| !(byte.is_ascii_alphanumeric() || "._-".contains(byte)))
                .unwrap_or(rest.len());
            &rest[..end]
        })
        .collect();
    assert_eq!(
        named,
        BTreeSet::from(["agent-checks.yml"]),
        "scripts/tool.sh names one workflow, the hashed one; hash the file its pin stands in"
    );
    for (path, digest) in &rows {
        if !projections.contains(path) {
            println!("{digest}  {path}");
        }
    }
    let line = pin_line_of(&text).expect("the checkout's pin holds `!` to `~` alone");
    let pinned = hashed(&format!("../../{workflow}"), &text);
    assert_eq!(
        pinned,
        *row(workflow),
        "{workflow}: this read's pin line is the one the inventory hashed"
    );
    println!(
        "projection {pinned}  {workflow}: the line \"{}\"",
        displayed(&line)
    );
    let lock = bytes_at("Cargo.lock");
    let closed = hashed("../../Cargo.lock", &lock);
    assert_eq!(
        closed,
        *row("Cargo.lock"),
        "Cargo.lock: this read's closure is the one the inventory hashed"
    );
    let (_, packages) = closure_of(&lock);
    let entries = entries_of(&lock);
    assert!(
        packages.len() < entries,
        "the closure leaves out each entry the tools package does not reach"
    );
    println!(
        "projection {closed}  Cargo.lock: the closure of kestrike-tools, {} of {entries} entries",
        packages.len()
    );
    for (name, version) in &packages {
        println!("closure {name} {version}");
    }
    for judge in judges::SHARING {
        let digest = judges::digest(judge).expect("a chaos judge has a digest");
        println!("{judge} {digest}");
    }
}

/// `FROZEN_INPUTS` lists build-input entries from `frozen_paths` in the order of the fixture's
/// project file.
#[cfg(target_os = "linux")]
const FROZEN_INPUTS: [&str; 7] = [
    ".cargo/",
    ".github/workflows/agent-checks.yml",
    "Cargo.lock",
    "Cargo.toml",
    "crates/kestrike-tools/Cargo.toml",
    "crates/kestrike-tools/src/lib.rs",
    "scripts/tool.sh",
];

/// The commit of the fixture that `a_changed_build_input_is_reported_as_the_frozen_script_reports_it`
/// builds.
#[cfg(target_os = "linux")]
const FREEZE: &str = "c5d7af5236ba22b3fd1cda701ddb797c6e7753fb";

/// The standard output of `chaos/tools/validate_contract.py` at commit `7592e8ab22ec` for that
/// fixture, recorded under Python 3.9.25 started as `python3 -I -B`; the script wrote no byte to
/// standard error and returned 1.
#[cfg(target_os = "linux")]
const RECORDED: &str = "\
ledger: bad-schema: schema must be the integer 1
ledger: bad-schema: system must name the enrolled system
ledger: no-fences: fences must hold at least one row
ledger: no-invariants: invariants must hold at least one row
ledger: no-scenarios: scenarios must hold at least one row
excluded: bad-excluded: excluded is a list of entries, empty when no property was left out
project: no-scope: project.yaml needs at least one entry under scope
project: no-differences: project.yaml needs at least one entry under differs_from_production
project: no-tools: project.yaml needs at least one entry under tools
project: no-telemetry: project.yaml needs at least one entry under telemetry
project: no-budgets: project.yaml needs at least one entry under budgets
project: no-trusted-base: project.yaml needs at least one entry under trusted_base
project: policy-not-frozen: chaos/approval-policy.md must be listed under frozen_paths
.cargo/config: frozen-path-changed: the file differs from c5d7af5236ba22b3fd1cda701ddb797c6e7753fb
.cargo/config.toml: frozen-path-changed: the file differs from c5d7af5236ba22b3fd1cda701ddb797c6e7753fb
.github/workflows/agent-checks.yml: frozen-path-changed: the file differs from c5d7af5236ba22b3fd1cda701ddb797c6e7753fb
Cargo.lock: frozen-path-changed: the file differs from c5d7af5236ba22b3fd1cda701ddb797c6e7753fb
crates/kestrike-tools/src/lib.rs: frozen-path-changed: the file differs from c5d7af5236ba22b3fd1cda701ddb797c6e7753fb
crates/kestrike-tools/src/lib.rs/inner: frozen-path-changed: the file differs from c5d7af5236ba22b3fd1cda701ddb797c6e7753fb
scripts/tool.sh: frozen-path-changed: the file differs from c5d7af5236ba22b3fd1cda701ddb797c6e7753fb
";

#[cfg(target_os = "linux")]
#[test]
fn a_changed_build_input_is_reported_as_the_frozen_script_reports_it() {
    use std::ffi::OsString;
    use std::os::unix::fs::{PermissionsExt, symlink};
    let scratch = scratch();
    let root = scratch.0.as_path();
    let write = |path: &str, bytes: &[u8]| {
        let at = root.join(path);
        fs::create_dir_all(at.parent().expect("a file has a directory")).expect("directories");
        fs::write(&at, bytes).unwrap_or_else(|error| panic!("{path}: {error}"));
        fs::set_permissions(&at, fs::Permissions::from_mode(0o644))
            .unwrap_or_else(|error| panic!("{path}: {error}"));
    };
    let frozen = frozen_paths();
    let mut project = String::from("frozen_paths:\n");
    for entry in FROZEN_INPUTS {
        assert!(
            frozen.iter().any(|listed| listed == entry),
            "{entry}: chaos/project.yaml freezes each entry of the fixture"
        );
        let path = if entry == ".cargo/" {
            ".cargo/config.toml"
        } else {
            entry
        };
        write(path, format!("{path}\n").as_bytes());
        project.push_str(&format!("  - {entry}\n"));
    }
    project.push_str("  - chaos/project.yaml\n");
    write("chaos/ledger.json", b"{}\n");
    write("chaos/project.yaml", project.as_bytes());
    let git = |words: &[&str]| {
        let output = std::process::Command::new("git")
            .args(words)
            .current_dir(root)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", root)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_AUTHOR_NAME", "fixture")
            .env("GIT_AUTHOR_EMAIL", "fixture@example.invalid")
            .env("GIT_COMMITTER_NAME", "fixture")
            .env("GIT_COMMITTER_EMAIL", "fixture@example.invalid")
            .env("GIT_AUTHOR_DATE", "2026-12-09T00:00:00+00:00")
            .env("GIT_COMMITTER_DATE", "2026-12-09T00:00:00+00:00")
            .output()
            .unwrap_or_else(|error| panic!("git {words:?}: {error}"));
        assert!(
            output.status.success(),
            "git {words:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).expect("git writes UTF-8")
    };
    git(&[
        "init",
        "-q",
        "-b",
        "main",
        "--object-format=sha1",
        "--template=",
    ]);
    git(&["add", "-A"]);
    git(&["commit", "-q", "-m", "freeze"]);
    assert_eq!(
        git(&["rev-parse", "HEAD"]).trim_end(),
        FREEZE,
        "the fixture's commit is the one the frozen script read"
    );

    fs::remove_file(root.join(".cargo/config.toml")).expect("the configuration leaves");
    symlink("../Cargo.toml", root.join(".cargo/config.toml")).expect("a link");
    write(".cargo/config", b"legacy\n");
    write(".github/workflows/agent-checks.yml", b"another pin\n");
    fs::remove_file(root.join("Cargo.lock")).expect("the lock file leaves");
    fs::set_permissions(
        root.join("scripts/tool.sh"),
        fs::Permissions::from_mode(0o755),
    )
    .expect("the launcher's mode changes");
    let library = "crates/kestrike-tools/src/lib.rs";
    fs::remove_file(root.join(library)).expect("the crate's root leaves");
    write(&format!("{library}/inner"), b"inner\n");

    let args: Vec<OsString> = vec![
        root.join("chaos/ledger.json").into(),
        "--root".into(),
        root.into(),
        "--project".into(),
        root.join("chaos/project.yaml").into(),
        "--freeze-commit".into(),
        FREEZE.into(),
    ];
    let environ = vec![(OsString::from("PATH"), OsString::from("/usr/bin:/bin"))];
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = kestrike_tools::chaos_contract::entry::run(
        "chaos-validate-contract",
        &args,
        &environ,
        &mut out,
        &mut err,
    );
    assert_eq!(
        (
            String::from_utf8_lossy(&out).as_ref(),
            String::from_utf8_lossy(&err).as_ref(),
            code
        ),
        (RECORDED, "", 1)
    );
}
