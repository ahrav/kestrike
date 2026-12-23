//! For class `panic` and a key starting with `panic: `, `test_source_panic` recognizes `tests` and
//! `*_tests` directories anywhere in the path, checkout ancestors included, and the file names `tests.rs`
//! and `*_tests.rs`.

use std::fs;
use std::path::Path;

use sha2::{Digest, Sha256};

use super::{CATCH_CLASSES, PANIC, REPLAY_DIFFERS, test_source_panic};
use crate::json::{self, Value};
use crate::orderings::check_guard::KEYWORDS;
use crate::python::hex;
use crate::rust_tokens::{self, Bracket, Kind, LiteralKind, Tokens};
use crate::text::Text;

const ROWS: &[(&str, &str, bool)] = &[
    (
        "panic",
        "panic: crates/kestrike-tools/tests/plant_runner/fixture.rs:10:5",
        true,
    ),
    (
        "panic",
        "panic: crates/kestrike-tools/src/plant_runner/fixture.rs:10:5",
        false,
    ),
    (
        "panic",
        "panic: crates/kestrike/src/net/takeover_history_tests/fleet/cycles.rs:1631:9",
        true,
    ),
    (
        "panic",
        "panic: crates/kestrike/src/net/takeover_history/fleet/cycles.rs:1631:9",
        false,
    ),
    (
        "panic",
        "panic: crates/kestrike/src/sim/tests.rs:12:3",
        true,
    ),
    (
        "panic",
        "panic: crates/kestrike/src/sim/unwind.rs:12:3",
        false,
    ),
    (
        "panic",
        "panic: crates/kestrike/src/net/put_tests.rs:130:39",
        true,
    ),
    (
        "panic",
        "panic: crates/kestrike/src/net/put.rs:130:39",
        false,
    ),
    (
        "panic",
        "panic: crates/kestrike/src/storage/owner_fixture.rs:482:10",
        false,
    ),
    (
        "panic",
        "panic: /home/tests/checkout/crates/kestrike/src/net/put.rs:130:39",
        true,
    ),
    (
        "panic",
        "panic: /srv/a_tests/checkout/crates/kestrike/src/net/put.rs:130:39",
        true,
    ),
    ("panic", "panic: crates/kestrike/src/contests.rs:1:1", false),
    (
        "panic",
        "panic: crates/kestrike/src/contests/put.rs:1:1",
        false,
    ),
    (
        "panic",
        "panic: crates/kestrike/src/testsuite/put.rs:1:1",
        false,
    ),
    (
        "panic",
        "panic: crates/kestrike/src/tests_of/put.rs:1:1",
        false,
    ),
    (
        "panic",
        "panic: crates/kestrike/src/net/put_tests.rs.bak:1:1",
        false,
    ),
    (
        "panic",
        "panic: crates/kestrike/src/tests.rs.bak:1:1",
        false,
    ),
    ("panic", "panic: tests/put.rs:1:1", true),
    ("panic", "panic: a_tests/put.rs:1:1", true),
    ("panic", "panic: tests.rs:1:1", true),
    ("panic", "panic: put_tests.rs:1:1", true),
    (
        "panic",
        "panic: crates/kestrike/src/put_tests_data/put.rs:1:1",
        false,
    ),
    (
        "panic",
        "panic: crates/kestrike/src/tests.rs/put.rs:1:1",
        false,
    ),
    (
        "panic",
        "panic: crates/kestrike/src/put_tests.rs/put.rs:1:1",
        false,
    ),
    (
        "panic",
        "panic: crates/kestrike/src/net/put_test.rs:1:1",
        false,
    ),
    ("panic", "panic: crates/kestrike/src/test.rs:1:1", false),
    ("panic", "panic: crates/kestrike/test/put.rs:1:1", false),
    (
        "panic",
        "panic: crates/kestrike/src/put_test/put.rs:1:1",
        false,
    ),
    ("panic", "panic: crates/kestrike/Tests/put.rs:1:1", false),
    (
        "panic",
        "panic: crates/kestrike/src/Put_Tests/put.rs:1:1",
        false,
    ),
    ("panic", "panic: crates/kestrike/src/Tests.rs:1:1", false),
    (
        "panic",
        "panic: crates/kestrike/src/net/put_Tests.rs:1:1",
        false,
    ),
    (
        "panic",
        "crates/kestrike/src/net/put_tests.rs:130:39",
        false,
    ),
    ("panic", "tests/put.rs:1:1", false),
    ("panic", "panic: /build:ci/tests/check.rs:17:4", false),
    ("panic", "panic: an unknown location", false),
    ("panic", "panic: h", false),
    ("panic", "panic: ", false),
    ("panic", "panic: crates/kestrike/src/net/", false),
    ("panic", "panic: crates/kestrike-tools/", false),
    ("panic", "panic: crates/kestrike-tools/te", false),
    ("panic", "panic: crates/kestrike-tools/tests", false),
    ("panic", "panic: crates/kestrike-tools/tests/", true),
    ("panic", "panic: crates/kestrike/src/net/put_tests.rs", true),
    ("panic", "panic: crates/kestrike/src/net/put_te", false),
    ("panic", "panic: crates/kestrike/src/net/put_tests", false),
    ("panic", "panic: crates/kestrike/src/net/put_tests.r", false),
    ("panic", "panic: crates/kestrike/src/tests.r", false),
    ("panic", "other", false),
    (
        "panic",
        "violation: crates/kestrike/src/net/put_tests.rs:130:39",
        false,
    ),
    (
        "violation",
        "panic: crates/kestrike/src/net/put_tests.rs:130:39",
        false,
    ),
    (
        "violation",
        "violation: crates/kestrike-tools/tests/plants.rs",
        false,
    ),
    ("violation", "violation: reads stale bytes", false),
];

#[test]
fn each_key_reads_its_source() {
    for &(class, key, test_source) in ROWS {
        assert_eq!(
            test_source_panic(class.as_bytes(), key.as_bytes()),
            test_source,
            "{class} {key}"
        );
    }
}

fn caught_in_a_test_source(score: &str) -> Vec<Text> {
    let Ok(Value::Object(score)) = json::parse_unique(score) else {
        panic!("the score is one JSON object");
    };
    let Some(Value::Array(plants)) = score.get("plants") else {
        panic!("the score lists its plants");
    };
    let mut ids = Vec::new();
    for plant in plants {
        let Value::Object(plant) = plant else {
            panic!("each entry is an object");
        };
        if !matches!(plant.get("result"), Some(Value::String(result)) if *result == "caught") {
            continue;
        }
        let Some(Value::Object(suspect)) = plant.get("suspect") else {
            panic!("a caught entry holds its suspect");
        };
        let (Some(Value::String(id)), Some(Value::String(key))) =
            (plant.get("id"), suspect.get("key"))
        else {
            panic!("a caught entry holds its id and its suspect's key");
        };
        let class_ahead_of_colon = key
            .as_bytes()
            .split(|byte| *byte == b':')
            .next()
            .unwrap_or_default();
        if test_source_panic(class_ahead_of_colon, key.as_bytes()) {
            ids.push(id.clone());
        }
    }
    ids
}

/// The score of a run of the whole store at commit `508b308de5ebcc5e87c8d02d69bc76af37ef3c2c`, the
/// `commit` member of the document `score_recorded.json`.
const RECORDED: &str = include_str!("score_recorded.json");

/// The planted row shows that the classifier marks a test-source panic, so the empty result for the
/// recorded document cannot come from a classifier that marks nothing. The planted production panic
/// and the planted violation stay unmarked.
#[test]
fn no_stored_catch_is_a_panic_in_a_test_source() {
    assert!(
        RECORDED.starts_with("{\n  \"commit\": \"508b308de5ebcc5e87c8d02d69bc76af37ef3c2c\",\n"),
        "the recorded document is the score of the run at commit 508b308de5eb"
    );
    assert_eq!(caught_in_a_test_source(RECORDED), Vec::<Text>::new());
    let caught = |id: &str, key: &str| {
        format!(r#"{{"id": "{id}", "result": "caught", "suspect": {{"key": "{key}"}}}}"#)
    };
    let planted = format!(
        r#"{{"plants": [{}, {}, {}, {{"id": "missed", "result": "missed"}}]}}"#,
        caught(
            "fixture",
            "panic: crates/kestrike/src/net/put_tests.rs:130:39"
        ),
        caught("production", "panic: crates/kestrike/src/net/put.rs:130:39"),
        caught(
            "violation",
            "violation: crates/kestrike/src/net/put_tests.rs:130:39"
        ),
    );
    assert_eq!(caught_in_a_test_source(&planted), [Text::from("fixture")]);
}

const SEEDS: &str = "crates/campaign-supervisor/src/campaign/seeds.rs";
const SUSPECTS: &str = "crates/kestrike-tools/src/plants/suspects.rs";
const CASES: &str = "crates/kestrike-tools/src/plants/suspects_tests.rs";
const ROW: &str = "the row of crates/kestrike-tools/src/plants/suspects.rs under \"Rules held twice\" \
                   in docs/agents/tools.md names both files";
const PANICKED: &str = "Some(Run::Panicked(_))";
const VIOLATION: &str = "Outcome::Violation";
const REPLAYED: [(&str, &str); 2] = [
    ("Some(replayed)", "replayed"),
    ("None", "Block { code: Some(code), ..Block::default() }"),
];
/// `class_words` reads match arms from these supervisor functions.
const WATCHED: [&str; 2] = ["ending", "compared"];
/// `pinned` checks `DIGESTS` against [`Source::digest`] for each `WATCHED` supervisor function.
const DIGESTS: &[(&str, &str)] = &[
    (
        "ending",
        "32c1a8881eeb8a4559138fd09ea98016e9d2b9da6ad93494f378364fe772f034",
    ),
    (
        "compared",
        "8c3a78f3555e277bb41118d9618f3643e4e393383d7bc1dbaa423616b45f349d",
    ),
];

fn spelled(text: &str) -> Vec<&str> {
    let tokens = rust_tokens::read(text).expect("the text lexes");
    let source = Source { text, tokens };
    source.words(&source.inside(None))
}

/// Each range of `tokens` indexes `text`.
struct Source<'a> {
    text: &'a str,
    tokens: Tokens,
}

impl<'a> Source<'a> {
    /// A group's word runs from its open bracket to its close bracket.
    fn word(&self, at: usize) -> &'a str {
        &self.text[self.tokens.entries()[at].range()]
    }

    fn braced(&self, at: usize) -> bool {
        self.bracketed(at, Bracket::Brace)
    }

    fn bracketed(&self, at: usize, wanted: Bracket) -> bool {
        matches!(self.tokens.entries()[at].kind(), Kind::Group { bracket, .. } if *bracket == wanted)
    }

    fn gated(word: &str) -> bool {
        matches!(word.strip_prefix("r#").unwrap_or(word), "cfg" | "cfg_attr")
    }

    /// `inner_cfg` returns the `#` of the first inner attribute `#![..]` among the direct entries of
    /// `scope` (`None` selects the file) for which [`Self::gated`] accepts the attribute's first word.
    fn inner_cfg(&self, scope: Option<usize>) -> Option<usize> {
        let conditional = |group: usize| {
            let first = self.inside(Some(group)).first().map(|&at| self.word(at));
            first.is_some_and(Self::gated)
        };
        let parts = self.inside(scope);
        parts.windows(3).find_map(|three| {
            let &[pound, bang, group] = three else {
                return None;
            };
            let inner = self.word(pound) == "#"
                && self.word(bang) == "!"
                && self.bracketed(group, Bracket::Square);
            (inner && conditional(group)).then_some(pound)
        })
    }

    fn inside(&self, group: Option<usize>) -> Vec<usize> {
        let direct = self.tokens.direct_entries(group).into_iter().flatten();
        direct.map(|(at, _)| at).collect()
    }

    fn listed(&self, group: usize) -> Vec<usize> {
        let mut parts = self.inside(Some(group));
        if parts.last().is_some_and(|&last| self.word(last) == ",") {
            parts.pop();
        }
        parts
    }

    /// `words` emits each group's opening bracket, contents, and closing bracket in order, with each
    /// bracket as a separate word.
    fn words(&self, entries: &[usize]) -> Vec<&'a str> {
        let table = self.tokens.entries();
        let mut words = Vec::new();
        let mut closing = Vec::new();
        for &top in entries {
            let end = table[top].range().end;
            for at in (top..table.len()).take_while(|&at| table[at].range().start < end) {
                let start = table[at].range().start;
                while let Some(close) = closing.pop_if(|close| *close < start) {
                    words.push(&self.text[close..close + 1]);
                }
                match table[at].kind() {
                    Kind::Group { open, close, .. } => {
                        words.push(&self.text[*open..*open + 1]);
                        closing.push(*close);
                    }
                    _ => words.push(self.word(at)),
                }
            }
            while let Some(close) = closing.pop() {
                words.push(&self.text[close..close + 1]);
            }
        }
        words
    }

    fn literal(&self, entries: &[usize]) -> Option<&'a str> {
        let [at] = entries else { return None };
        match self.tokens.entries()[*at].kind() {
            Kind::Literal {
                kind: LiteralKind::Str | LiteralKind::RawStr,
                content: Some(content),
            } => Some(&self.text[content.clone()]),
            _ => None,
        }
    }

    /// `body` reads the siblings behind the name of `function` up to the first brace group or `;`
    /// and returns that sibling when it is a brace group. It requires that the words `fn` and
    /// `function` stand in sequence once in the file, a macro's input included, with the name
    /// directly in a group at file scope whose item starts with `impl` for `ending` and at file
    /// scope for every other name. It refuses the function when `expands` holds for that sibling
    /// or for a group that contains the name, when [`Self::inner_cfg`] finds an inner `cfg` or
    /// `cfg_attr` attribute among the direct entries of the group that holds the name or of the
    /// file, outside the function's item, and when a square group whose first word
    /// holds [`Self::gated`] stands between the first token of the function's item and the end of
    /// that brace group.
    fn body(&self, function: &str) -> Result<usize, String> {
        let entries = self.tokens.entries();
        let mut bodies = Vec::new();
        let named = |name: &usize| self.word(name - 1) == "fn" && self.word(*name) == function;
        let names: Vec<usize> = (1..entries.len()).filter(named).collect();
        let refused = |name: usize, fault: String| {
            let line = entries[name].line();
            format!(
                "line {line} of {SEEDS}: {fault}, another form than the one in which {SUSPECTS} \
                 reads its class words; {ROW}"
            )
        };
        if let [_, second, ..] = names[..] {
            let fault = format!(
                "the words fn {function} stand {} times in the file",
                names.len()
            );
            return Err(refused(second, fault));
        }
        for name in names {
            let siblings = self.inside(entries[name].group());
            let after = siblings.iter().skip_while(|&&at| at <= name);
            let closed = after
                .copied()
                .find(|&at| self.braced(at) || self.word(at) == ";");
            let around = std::iter::successors(entries[name].group(), |&at| entries[at].group());
            if closed.into_iter().chain(around).any(|at| self.expands(at)) {
                let fault = format!(
                    "the first brace group behind the name of fn {function}, or a group around \
                     that fn, holds the input of a macro"
                );
                return Err(refused(name, fault));
            }
            let (method, place) = match function {
                "ending" => (true, "directly in an impl block at file scope"),
                _ => (false, "at file scope"),
            };
            let cut = |&at: &usize| self.braced(at) || self.word(at) == ";";
            let scoped = match entries[name].group() {
                None => !method,
                Some(block) if method && entries[block].group().is_none() => {
                    let items = self.inside(None);
                    let ahead = &items[..entries[block].place()];
                    let start = ahead.iter().rposition(cut).map_or(0, |cut| cut + 1);
                    self.word(items[start]) == "impl"
                }
                Some(_) => false,
            };
            if !scoped {
                return Err(refused(
                    name,
                    format!("fn {function} stands elsewhere than {place}"),
                ));
            }
            let holders = entries[name]
                .group()
                .map(|block| (Some(block), "the impl block"));
            for (scope, holder) in holders.into_iter().chain([(None, "the file")]) {
                if let Some(pound) = self.inner_cfg(scope) {
                    let fault = format!(
                        "an inner attribute that starts with cfg or cfg_attr stands in {holder} \
                         that holds fn {function}"
                    );
                    return Err(refused(pound, fault));
                }
            }
            let item = siblings[..entries[name].place()].iter().rposition(cut);
            let words = closed.filter(|&at| self.braced(at)).map(|body| {
                self.words(&siblings[item.map_or(0, |cut| cut + 1)..=entries[body].place()])
            });
            let conditional = |part: &[&str]| {
                let [open, word] = part else { return false };
                *open == "[" && Self::gated(word)
            };
            if words.is_some_and(|words| words.windows(2).any(conditional)) {
                let fault = format!(
                    "a square group that starts with cfg or cfg_attr, as an attribute of either \
                     name does, stands on fn {function} or inside its body"
                );
                return Err(refused(name, fault));
            }
            bodies.extend(closed.filter(|&at| self.braced(at)));
        }
        let [body] = bodies[..] else {
            return Err(format!(
                "{SEEDS} holds {} bodies of fn {function} where {SUSPECTS} reads the class words of \
                 one; {ROW}",
                bodies.len()
            ));
        };
        Ok(body)
    }

    /// `digest` returns the SHA-256 of `function`'s item as 64 lowercase hexadecimal digits.
    ///
    /// The item is the run of siblings from the first sibling after the nearest preceding
    /// brace group or `;`, or from the first sibling, through the brace group `body`
    /// returns.
    ///
    /// The digest hashes each word that `words` gives for the run, in order: the word's byte
    /// length as eight little-endian bytes, then its bytes.
    /// For each `Kind::Punct` entry that ends where the next `Kind::Punct` entry starts,
    /// the digest then hashes the entry's zero-based index relative to the run's first token
    /// entry as eight little-endian bytes, so `&&` and `& &` differ. An edit of white space or
    /// of a plain comment preserves the digest when it preserves the words and those adjacent
    /// pairs.
    fn digest(&self, function: &str) -> Result<String, String> {
        let entries = self.tokens.entries();
        let body = self.body(function)?;
        let siblings = self.inside(entries[body].group());
        let place = entries[body].place();
        let cut = |&at: &usize| self.braced(at) || self.word(at) == ";";
        let start = siblings[..place]
            .iter()
            .rposition(cut)
            .map_or(0, |cut| cut + 1);
        if let Some(&next) = siblings.get(place + 1)
            && matches!(self.word(next), ">" | ",")
        {
            return Err(format!(
                "line {} of {SEEDS}: a {} follows the first brace group behind the name of fn \
                 {function}, as one follows a braced const argument, so the group is no body and \
                 the item has no digest, another form than the one in which {SUSPECTS} reads its \
                 class words; {ROW}",
                entries[next].line(),
                self.word(next)
            ));
        }
        let mut hash = Sha256::new();
        for word in self.words(&siblings[start..=place]) {
            hash.update((word.len() as u64).to_le_bytes());
            hash.update(word);
        }
        let (first, end) = (siblings[start], entries[body].range().end);
        let sign = |at: usize| matches!(entries[at].kind(), Kind::Punct);
        for at in (first..entries.len()).take_while(|&at| entries[at].range().start < end) {
            let next = entries.get(at + 1).filter(|_| sign(at) && sign(at + 1));
            if next.is_some_and(|next| next.range().start == entries[at].range().end) {
                hash.update(((at - first) as u64).to_le_bytes());
            }
        }
        Ok(hex(&hash.finalize()))
    }

    fn written(&self, function: &str, word: &str) -> Result<usize, String> {
        let entries = self.tokens.entries();
        let body = self.body(function)?;
        let end = entries[body].range().end;
        let inside = (body + 1..entries.len()).take_while(|&at| entries[at].range().start < end);
        Ok(inside
            .filter(|&at| self.literal(&[at]) == Some(word))
            .count())
    }

    /// `plain` permits only `\n`, `\r`, `\t`, `\0`, `\\`, `\'`, and `\"` as escapes in `function`'s
    /// cooked string literals. A `\x` or `\u` escape can encode a class-word character; a line
    /// continuation can split the word in source.
    fn plain(&self, function: &str) -> Result<(), String> {
        let entries = self.tokens.entries();
        let body = self.body(function)?;
        let end = entries[body].range().end;
        for at in (body + 1..entries.len()).take_while(|&at| entries[at].range().start < end) {
            let Kind::Literal {
                kind: LiteralKind::Str,
                content: Some(content),
            } = entries[at].kind()
            else {
                continue;
            };
            let mut chars = self.text[content.clone()].chars();
            while let Some(char) = chars.next() {
                if char != '\\' {
                    continue;
                }
                if !matches!(
                    chars.next(),
                    Some('n' | 'r' | 't' | '0' | '\\' | '\'' | '"')
                ) {
                    return Err(format!(
                        "line {} of {SEEDS}: a string literal of fn {function} holds an escape \
                         other than \\n, \\r, \\t, \\0, \\\\, \\' or \\\", another form than the text \
                         in which {SUSPECTS} reads and counts its class words; {ROW}",
                        entries[at].line()
                    ));
                }
            }
        }
        Ok(())
    }

    /// `returned` requires exactly one body for `function` and exactly one arm matching `pattern`
    /// within that body. It returns the line of `=>` and the arm's result token indices. The result
    /// holds the tokens inside an initial block that ends the arm, or the sibling tokens up to the
    /// first comma or group end. A `.` or `?` behind an initial block continues the arm's
    /// expression, so the result includes the block and all following sibling tokens up to the
    /// first comma or group end. `returned` strips a leading `return`, and the final `;` of a block
    /// whose first token is `return`. A block with another first token keeps its final `;` in the
    /// result.
    /// It refuses an arm when `exits(body, arrow)` is false. For an empty result or one starting
    /// with a token other than `return`, `returned` also requires that `closes(body, arrow)` hold.
    ///
    /// `exits` also refuses two forms whose `return` leaves `function`. One is a statement with a
    /// binary `|` sibling before a group on the arm's path, as in `a | b`. The other is a comma
    /// list whose earlier element contributes a closure's `|` to the siblings ahead of such a
    /// group in its statement.
    fn returned(&self, function: &str, pattern: &str) -> Result<(usize, Vec<usize>), String> {
        let entries = self.tokens.entries();
        let body = self.body(function)?;
        let shape = spelled(pattern);
        let end = entries[body].range().end;
        let mut arms = Vec::new();
        for arrow in (body + 1..entries.len()).take_while(|&at| entries[at].range().start < end) {
            if self.word(arrow) != "=>" {
                continue;
            }
            let siblings = self.inside(entries[arrow].group());
            let place = entries[arrow].place();
            let ahead = &siblings[..place];
            let start = ahead
                .iter()
                .rposition(|&at| self.braced(at) || self.word(at) == ",")
                .map_or(0, |closed| closed + 1);
            if self.words(&ahead[start..]) == shape {
                arms.push((arrow, siblings[place + 1..].to_vec()));
            }
        }
        let [(arrow, behind)] = &arms[..] else {
            return Err(format!(
                "{SEEDS} holds the arm {pattern} in fn {function} {} times where {SUSPECTS} reads \
                 the class word of one; {ROW}",
                arms.len()
            ));
        };
        let continued = behind
            .get(1)
            .is_some_and(|&next| matches!(self.word(next), "." | "?"));
        let mut result = match behind.first() {
            Some(&block) if self.braced(block) && !continued => {
                let mut braced = self.inside(Some(block));
                let ended = braced.last().is_some_and(|&last| self.word(last) == ";");
                if ended && self.word(braced[0]) == "return" {
                    braced.pop();
                }
                braced
            }
            _ => {
                let comma = behind.iter().position(|&at| self.word(at) == ",");
                behind[..comma.unwrap_or(behind.len())].to_vec()
            }
        };
        let line = entries[*arrow].line();
        let led = result
            .first()
            .is_some_and(|&first| self.word(first) == "return");
        if !self.exits(body, *arrow) {
            let stands = if led { "behind a return" } else { "in a match" };
            return Err(format!(
                "line {line} of {SEEDS}: the arm {pattern} of fn {function} stands {stands} whose \
                 path to the body of fn {function} passes a |, an async or an fn of a statement, \
                 as a closure, an async block or a nested fn does, or the input of a macro, whose \
                 expansion can make one, another form than the one in which {SUSPECTS} reads its \
                 class word; {ROW}"
            ));
        }
        if led {
            result.remove(0);
        } else if !self.closes(body, *arrow) {
            return Err(format!(
                "line {line} of {SEEDS}: the arm {pattern} of fn {function} stands in a match whose \
                 value is not the function's, another form than the one in which {SUSPECTS} reads \
                 its class word; {ROW}"
            ));
        }
        Ok((line, result))
    }

    /// `walks` applies `rule` to each group on the path from the group containing `arrow` to
    /// `body`, `body` excluded, with the group, its siblings and its place among them. It returns
    /// true when every such group passes `rule` and the path reaches `body`.
    fn walks(
        &self,
        body: usize,
        arrow: usize,
        rule: impl Fn(usize, &[usize], usize) -> bool,
    ) -> bool {
        let entries = self.tokens.entries();
        let mut block = entries[arrow].group();
        while let Some(at) = block {
            if at == body {
                return true;
            }
            let siblings = self.inside(entries[at].group());
            if !rule(at, &siblings, entries[at].place()) {
                return false;
            }
            block = entries[at].group();
        }
        false
    }

    /// `closes` accepts a tail path from the group containing `arrow` to `body`. Each intervening
    /// group must be a brace group and must end its parent or immediately precede an
    /// arm-separating comma. The statement prefix before the group is empty, starts with `match`,
    /// or consists of a `Kind::Lifetime` token followed by `:`.
    fn closes(&self, body: usize, arrow: usize) -> bool {
        let entries = self.tokens.entries();
        self.walks(body, arrow, |at, siblings, place| {
            let ahead = &siblings[..place];
            let ends =
                |&other: &usize| self.braced(other) || matches!(self.word(other), ";" | "," | "=>");
            let cut = ahead.iter().rposition(ends);
            let led = match &ahead[cut.map_or(0, |cut| cut + 1)..] {
                [] => true,
                [first, ..] if self.word(*first) == "match" => true,
                [label, colon] => {
                    matches!(entries[*label].kind(), Kind::Lifetime) && self.word(*colon) == ":"
                }
                _ => false,
            };
            let arm = cut.is_some_and(|cut| self.word(ahead[cut]) == "=>");
            let last = match siblings.get(place + 1) {
                Some(&next) => arm && self.word(next) == ",",
                None => true,
            };
            self.braced(at) && led && last
        })
    }

    /// `expands` holds for a group that is a macro call's input or a `macro_rules` body. A `!`
    /// after a keyword, as in `if !(..)`, is a unary operator.
    fn expands(&self, at: usize) -> bool {
        let entries = self.tokens.entries();
        let (siblings, place) = (self.inside(entries[at].group()), entries[at].place());
        let back = |by: usize| place.checked_sub(by).map(|at| siblings[at]);
        let word = |by: usize, word: &str| back(by).is_some_and(|at| self.word(at) == word);
        let named = back(2).is_some_and(|at| {
            matches!(entries[at].kind(), Kind::Ident { .. }) && !KEYWORDS.contains(&self.word(at))
        });
        word(1, "!") && named || word(2, "!") && word(3, "macro_rules")
    }

    /// `exits` rejects the arm of `arrow` when a group on the path from `arrow` to `body`,
    /// `body` excluded, has a sibling `|`, `async` or `fn` ahead of it in its own statement, or
    /// holds the input of a macro. Reaching `body` accepts the arm. A statement starts behind a
    /// sibling `;` or `=>`, or behind a brace group followed by a `Kind::Lifetime` token or by an
    /// identifier other than `else`, `as`, `in` and `where`; otherwise it starts at the group's
    /// first sibling. A sibling `,` continues the statement, since a nested fn's generic list or a
    /// closure's return type can put one between the `fn` or `|` and its body.
    fn exits(&self, body: usize, arrow: usize) -> bool {
        let entries = self.tokens.entries();
        self.walks(body, arrow, |at, siblings, place| {
            let ahead = &siblings[..place];
            let ends = |cut: usize| {
                let follower = siblings[cut + 1];
                let named = match entries[follower].kind() {
                    Kind::Ident { .. } => {
                        !matches!(self.word(follower), "else" | "as" | "in" | "where")
                    }
                    Kind::Lifetime => true,
                    _ => false,
                };
                matches!(self.word(ahead[cut]), ";" | "=>") || (self.braced(ahead[cut]) && named)
            };
            let start = (0..place).rposition(ends).map_or(0, |cut| cut + 1);
            let opened = |&other: &usize| matches!(self.word(other), "|" | "async" | "fn");
            !self.expands(at) && !ahead[start..].iter().any(opened)
        })
    }

    fn suspect(&self, pattern: &str) -> Result<&'a str, String> {
        let (line, result) = self.returned("ending", pattern)?;
        let class = match &result[..] {
            [path @ .., call] if self.words(path) == ["Ending", "::", "Suspect"] => {
                match &self.inside(Some(*call))[..] {
                    [head, into @ ..] if self.words(into) == [".", "into", "(", ")"] => {
                        self.literal(&[*head])
                    }
                    _ => None,
                }
            }
            _ => None,
        };
        class.ok_or_else(|| {
            format!(
                "line {line} of {SEEDS}: the arm {pattern} of fn ending returns another form than \
                 Ending::Suspect(\"..\".into()), the form in which {SUSPECTS} reads its class \
                 word; {ROW}"
            )
        })
    }

    fn replay(&self, pattern: &str, payload: &str) -> Result<&'a str, String> {
        let (line, result) = self.returned("compared", pattern)?;
        let class = match &result[..] {
            [some, call] if self.word(*some) == "Some" && self.word(*call).starts_with('(') => {
                match &self.listed(*call)[..] {
                    [tuple] if self.word(*tuple).starts_with('(') => match &self.listed(*tuple)[..]
                    {
                        [head, comma, inner, held]
                            if self.words(&[*comma, *inner]) == [",", "Some"]
                                && self.word(*held).starts_with('(')
                                && self.words(&self.listed(*held)) == spelled(payload) =>
                        {
                            self.literal(&[*head])
                        }
                        _ => None,
                    },
                    _ => None,
                }
            }
            _ => None,
        };
        class.ok_or_else(|| {
            format!(
                "line {line} of {SEEDS}: the arm {pattern} of fn compared returns another form \
                 than Some((\"..\", Some({payload}))), the form in which {SUSPECTS} reads its class \
                 word; {ROW}"
            )
        })
    }
}

/// `class_words` checks the caller's class words against literals in the supervisor source. The arm
/// `Some(Run::Panicked(_))` of `fn ending` makes `panic`, that arm and `Outcome::Violation` make the
/// two words of `catch` in either order, and `Some(replayed)` and `None` of `fn compared` make
/// `replay`.
fn class_words(seeds: &str, catch: [&str; 2], panic: &str, replay: &str) -> Result<(), String> {
    let source = source(seeds)?;
    source.plain("ending")?;
    source.plain("compared")?;
    let made = [
        (source.suspect(PANICKED)?, PANICKED),
        (source.suspect(VIOLATION)?, VIOLATION),
    ];
    let differs = |class: &str, arm: &str, function: &str, held: String| {
        format!(
            "{SEEDS} makes the class {class:?} at the arm {arm} of fn {function} where {SUSPECTS} \
             holds {held}; {ROW}"
        )
    };
    if made[0].0 != panic {
        let held = format!("{panic:?} as PANIC");
        return Err(differs(made[0].0, PANICKED, "ending", held));
    }
    for class in catch {
        if made.iter().all(|(word, _)| *word != class) {
            return Err(format!(
                "{class:?} stands in CATCH_CLASSES of {SUSPECTS} and {SEEDS} makes it at neither \
                 arm, {PANICKED} or {VIOLATION}, of fn ending; {ROW}"
            ));
        }
    }
    for (class, arm) in made {
        if !catch.contains(&class) {
            let held = format!("{catch:?} as CATCH_CLASSES");
            return Err(differs(class, arm, "ending", held));
        }
    }
    for (arm, payload) in REPLAYED {
        let class = source.replay(arm, payload)?;
        if class != replay {
            let held = format!("{replay:?} as REPLAY_DIFFERS");
            return Err(differs(class, arm, "compared", held));
        }
    }
    for (word, function, arms) in [
        (made[0].0, "ending", 1),
        (made[1].0, "ending", 1),
        (replay, "ending", 0),
        (made[0].0, "compared", 0),
        (made[1].0, "compared", 0),
        (replay, "compared", 2),
    ] {
        let written = source.written(function, word)?;
        if written != arms {
            let times = match written {
                1 => "1 time".to_owned(),
                written => format!("{written} times"),
            };
            let read = match arms {
                0 => "no arm of that function".to_owned(),
                arms => format!("{arms} of that function's arms"),
            };
            return Err(format!(
                "{SEEDS} writes the literal {word:?} {times} in fn {function} where {SUSPECTS} \
                 reads it at {read}; {ROW}"
            ));
        }
    }
    Ok(())
}

fn source(seeds: &str) -> Result<Source<'_>, String> {
    let tokens = rust_tokens::read(seeds)
        .map_err(|refusal| format!("{SEEDS} does not lex at line {}; {ROW}", refusal.line()))?;
    Ok(Source {
        text: seeds,
        tokens,
    })
}

/// `pinned` requires the record names to match `WATCHED` exactly, with each name appearing once
/// and paired with its function's digest in `seeds`. It reports a record name outside `WATCHED`
/// first.
fn pinned(seeds: &str, records: &[(&str, &str)]) -> Result<(), String> {
    let seeds = seeds.replace("\r\n", "\n");
    let source = source(&seeds)?;
    if let Some((name, _)) = records.iter().find(|(name, _)| !WATCHED.contains(name)) {
        return Err(format!(
            "DIGESTS of {CASES} records a digest of fn {name}, a function of {SEEDS} whose class \
             words {SUSPECTS} does not read; {ROW}"
        ));
    }
    for function in WATCHED {
        let digest = source.digest(function)?;
        let named = records.iter().filter(|(name, _)| *name == function);
        let held = match named.map(|(_, record)| *record).collect::<Vec<&str>>()[..] {
            [record] if record == digest => continue,
            [record] => format!("records {record}"),
            ref records => format!("holds {} records of that function", records.len()),
        };
        return Err(format!(
            "{SEEDS}: the tokens of fn {function} have the digest {digest} where DIGESTS of \
             {CASES} {held}. Read the reader's rules in the row against fn {function} as it now \
             stands, bring the reader's rows to it where the pairing changed, and only then \
             record the printed digest; {ROW}"
        ));
    }
    Ok(())
}

fn seeds() -> String {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    fs::read_to_string(top.join(SEEDS))
        .unwrap_or_else(|error| panic!("{SEEDS} does not read: {error}; {ROW}"))
}

type Plant = (&'static str, &'static str);

fn plant(live: &str, plants: &[(&str, &str)]) -> String {
    let mut text = live.to_owned();
    for (from, to) in plants {
        assert_eq!(text.matches(from).count(), 1, "{from:?} in {SEEDS}");
        text = text.replacen(from, to, 1);
    }
    text
}

const PANIC_ARM: &str = "Some(Run::Panicked(_)) => return Ending::Suspect(\"panic\".into()),";
const SOME_ARM: &str = "Some(replayed) => Some((\"replay differs\", Some(replayed))),";
const MATCHED: &str = "match self::block(&mut rest, seed, listing) {";
const COMPARED_END: &str = "..Block::default()\n            }),\n        )),\n    }";
const CALLED: &str = "..Block::default()\n            }),\n        )),\n    })()\n    \
                      .map(|(_, block)| (\"other class\", block))";
const RETURN_NONE: (&str, &str) = ("        None => Some((", "        None => return Some((");
const SUMMARY: &str = "let summary = match &self.run {";
const SUMMARY_END: &str = "None => return Ending::Suspect(\"no terminal\".into()),\n        };";
const LEFT_COMPARED: &str = "the arm Some(replayed) of fn compared stands behind a return whose \
                             path to the body of fn compared passes a |, an async or an fn of a \
                             statement, as a closure, an async block or a nested fn does, or the \
                             input of a macro, whose expansion can make one";
const LEFT_ENDING: &str = "the arm Some(Run::Panicked(_)) of fn ending stands behind a return \
                           whose path to the body of fn ending passes a |, an async or an fn of \
                           a statement, as a closure, an async block or a nested fn does, or the \
                           input of a macro, whose expansion can make one";

#[test]
fn each_class_word_stands_as_the_literal_by_which_the_supervisor_makes_its_class() {
    let live = seeds();
    let held = class_words(&live, CATCH_CLASSES, PANIC, REPLAY_DIFFERS);
    assert_eq!((held, pinned(&live, DIGESTS)), (Ok(()), Ok(())));
}

#[test]
fn a_word_or_a_form_changed_at_one_producing_arm_fails_the_class_word_reading() {
    const VIOLATION_ARM: &str = "Outcome::Violation => Ending::Suspect(\"violation\".into()),";
    const NONE_HEAD: &str = "\"replay differs\",\n";
    const COMPLETE: &str = "Terminal::Complete { outcome, .. } => match outcome {";
    /// The block of the arm `Outcome::Violation` ends in `;`, so the arm's value is `()` and
    /// `fn ending` returns `Ending::Pass` for a violation. `ADDED` holds the `Add` impl that the
    /// sum takes.
    const DISCARDED: &str = "Terminal::Complete { outcome, .. } => { Ending::Pass + match { let o = \
                             outcome; o } { Outcome::Violation => { \
                             Ending::Suspect(\"violation\".into()); } _ => (), } }";
    const ADDED: (&str, &str) = (
        "mod tests;\n",
        "mod tests;\nimpl std::ops::Add<()> for Ending { type Output = Ending; fn add(self, _: ()) \
         -> Ending { self } }\n",
    );
    const BLOCK_CALLED: &str = "..Block::default()\n            }),\n        )),\n    } })()\n    \
                                .map(|(_, block)| (\"other class\", block))";
    const RETURN_SOME: (&str, &str) = (
        SOME_ARM,
        "Some(replayed) => return Some((\"replay differs\", Some(replayed))),",
    );
    const ELSEWHERE: &str = "fn elsewhere(run: Option<Run>) -> Ending {
        match run {
            Some(Run::Panicked(_)) => return Ending::Suspect(\"panic\".into()),
            Some((class, Some(block))) => Ending::Suspect(\"violation\".into()),
            Some(replayed) => Some((\"replay differs\", Some(replayed))),
            None => Some((\"replay differs\", Some(Block::default()))),
        }
    }";
    let live = seeds();
    let planted = |plants: &[(&str, &str)]| plant(&live, plants);
    let held = |text: &str| class_words(text, CATCH_CLASSES, PANIC, REPLAY_DIFFERS);
    let lookalike = format!("\n{ELSEWHERE}\nfn compared(");
    let lookalike = ("\nfn compared(", lookalike.as_str());
    let complete = {
        let from = live.find(COMPLETE).expect(COMPLETE);
        let last = format!("{VIOLATION_ARM}\n            }}");
        let to = from + live[from..].find(&last).expect(VIOLATION_ARM) + last.len();
        &live[from..to]
    };
    let deep = format!(
        "Some(replayed) => Some((\"replay differs\", Some({}replayed{}))),",
        "(".repeat(20_000),
        ")".repeat(20_000)
    );
    let passing: [&[(&str, &str)]; 9] = [
        &[(
            PANICKED,
            "Some(/* a run */ Run::Panicked(_ /* its text */))",
        )],
        &[(
            PANIC_ARM,
            "Some(Run::Panicked(_)) => { return Ending::Suspect(\"panic\".into()); }",
        )],
        &[(
            VIOLATION_ARM,
            "Outcome::Pass if late => { Ending::Pass }
             Outcome::Violation => { Ending::Suspect(r\"violation\".into()) }",
        )],
        &[(
            SOME_ARM,
            "Some(replayed) => Some((r#\"replay differs\"#, Some(replayed),),),",
        )],
        &[(NONE_HEAD, "r\"replay differs\",\n")],
        &[(
            SOME_ARM,
            "Some(replayed) => Some((\"replay differs\", Some(replayed,))),",
        )],
        &[lookalike],
        &[(
            SUMMARY,
            "let keep = |run: &Run| run;\n        let summary = match &self.run {",
        )],
        &[(
            SUMMARY,
            "fn keep(run: &Run) -> &Run {\n            run\n        }\n        let summary = match &self.run {",
        )],
    ];
    for plants in passing {
        assert_eq!(held(&planted(plants)), Ok(()), "{plants:?}");
    }
    let swapped = [
        (
            PANIC_ARM,
            "Some(Run::Panicked(_)) => return Ending::Suspect(\"violation\".into()),",
        ),
        (
            VIOLATION_ARM,
            "Outcome::Violation => Ending::Suspect(\"panic\".into()),",
        ),
    ];
    let refused: [(&[(&str, &str)], &str); 37] = [
        (
            &[
                (MATCHED, "(|| match self::block(&mut rest, seed, listing) {"),
                RETURN_SOME,
                RETURN_NONE,
                (COMPARED_END, CALLED),
            ],
            LEFT_COMPARED,
        ),
        (
            &[
                (
                    MATCHED,
                    "(|| { match self::block(&mut rest, seed, listing) {",
                ),
                RETURN_SOME,
                RETURN_NONE,
                (COMPARED_END, BLOCK_CALLED),
            ],
            LEFT_COMPARED,
        ),
        (
            &[
                (
                    MATCHED,
                    "(|| if left { None } else if code < 0 { None } else { \
                     match self::block(&mut rest, seed, listing) {",
                ),
                RETURN_SOME,
                RETURN_NONE,
                (COMPARED_END, BLOCK_CALLED),
            ],
            LEFT_COMPARED,
        ),
        (
            &[
                (SUMMARY, "let summary = async { match &self.run {"),
                (
                    SUMMARY_END,
                    "None => return Ending::Suspect(\"no terminal\".into()),\n        } };",
                ),
            ],
            LEFT_ENDING,
        ),
        (
            &[
                (
                    SUMMARY,
                    "fn run(seed: &Seed) -> &Summary { match &seed.run {",
                ),
                (
                    SUMMARY_END,
                    "None => return Ending::Suspect(\"no terminal\".into()),\n        } }\n        \
                     let summary = run(self);",
                ),
            ],
            LEFT_ENDING,
        ),
        (
            &[("Suspect(\"panic\".into())", "Suspect(\"panicked\".into())")],
            "makes the class \"panicked\" at the arm Some(Run::Panicked(_)) of fn ending",
        ),
        (
            &[(
                "Suspect(\"violation\".into())",
                "Suspect(\"no terminal\".into())",
            )],
            "\"violation\" stands in CATCH_CLASSES",
        ),
        (
            &swapped,
            "makes the class \"violation\" at the arm Some(Run::Panicked(_)) of fn ending",
        ),
        (
            &[
                ("Suspect(\"panic\".into())", "Suspect(\"panicked\".into())"),
                lookalike,
            ],
            "makes the class \"panicked\" at the arm Some(Run::Panicked(_)) of fn ending",
        ),
        (
            &[(PANICKED, "Some(Run::Panicked(..))")],
            "holds the arm Some(Run::Panicked(_)) in fn ending 0 times",
        ),
        (
            &[(
                VIOLATION_ARM,
                "Outcome::Violation if late => Ending::Suspect(\"violation\".into()),",
            )],
            "holds the arm Outcome::Violation in fn ending 0 times",
        ),
        (
            &[("Suspect(\"violation\".into())", "Suspect(VIOLATION.into())")],
            "the arm Outcome::Violation of fn ending returns another form",
        ),
        (
            &[(
                "Suspect(\"panic\".into())",
                "Suspect(\"panic\".into()).keyed()",
            )],
            "the arm Some(Run::Panicked(_)) of fn ending returns another form",
        ),
        (
            &[(
                VIOLATION_ARM,
                "Outcome::Violation => { Ending::Suspect(\"violation\".into()) }.keyed(),",
            )],
            "the arm Outcome::Violation of fn ending returns another form",
        ),
        (
            &[(complete, DISCARDED), ADDED],
            "the arm Outcome::Violation of fn ending returns another form",
        ),
        (
            &[("fn ending(", "fn ended(")],
            "holds 0 bodies of fn ending",
        ),
        (
            &[(
                SOME_ARM,
                "Some(replayed) => Some((r\"replay differed\", Some(replayed))),",
            )],
            "makes the class \"replay differed\" at the arm Some(replayed) of fn compared",
        ),
        (
            &[(NONE_HEAD, "\"replay differed\",\n")],
            "makes the class \"replay differed\" at the arm None of fn compared",
        ),
        (
            &[
                (
                    SOME_ARM,
                    "Some(replayed) => Some((DIFFERS, Some(replayed))),",
                ),
                lookalike,
            ],
            "the arm Some(replayed) of fn compared returns another form",
        ),
        (
            &[(
                SOME_ARM,
                "Some(replayed) => Some((\"replay differs\", Some(replayed))).map(keyed),",
            )],
            "the arm Some(replayed) of fn compared returns another form",
        ),
        (
            &[(
                SOME_ARM,
                "Some(replayed) => { Some((\"replay differs\", Some(replayed))) }.filter(kept),",
            )],
            "the arm Some(replayed) of fn compared returns another form",
        ),
        (
            &[(
                SOME_ARM,
                "Some(replayed) => { Some((\"replay differs\", Some(replayed))) }?,",
            )],
            "the arm Some(replayed) of fn compared returns another form",
        ),
        (
            &[(
                SOME_ARM,
                "Some(replayed) => Some((\"replay differs\", None)),",
            )],
            "the arm Some(replayed) of fn compared returns another form",
        ),
        (
            &[(
                SOME_ARM,
                "Some(replayed) => None,\n Some(replayed) => None,",
            )],
            "holds the arm Some(replayed) in fn compared 2 times",
        ),
        (
            &[("\nfn compared(", "\nfn contrasted(")],
            "holds 0 bodies of fn compared",
        ),
        (
            &[(
                "Suspect(\"no terminal\".into())",
                "Suspect(\"panic\".into())",
            )],
            "writes the literal \"panic\" 2 times in fn ending",
        ),
        (
            &[("(\"left a process\", None)", "(\"replay differs\", None)")],
            "writes the literal \"replay differs\" 3 times in fn compared",
        ),
        (
            &[(
                "Suspect(\"malformed summary\".into())",
                "Suspect(\"replay differs\".into())",
            )],
            "writes the literal \"replay differs\" 1 time in fn ending where \
             crates/kestrike-tools/src/plants/suspects.rs reads it at no arm of that function",
        ),
        (
            &[("(\"left a process\", None)", "(\"panic\", None)")],
            "writes the literal \"panic\" 1 time in fn compared where \
             crates/kestrike-tools/src/plants/suspects.rs reads it at no arm of that function",
        ),
        (
            &[(
                SOME_ARM,
                "Some(replayed) => Some((\"replay differs\", Some({ if left { return None; } \
                 replayed }))),",
            )],
            "the arm Some(replayed) of fn compared returns another form",
        ),
        (
            &[("code: Some(code),", "code: Some((!left).then_some(code)?),")],
            "the arm None of fn compared returns another form",
        ),
        (
            &[
                (
                    "match self::block(&mut rest, seed, listing) {",
                    "'out: { match self::block(&mut rest, seed, listing) {",
                ),
                (
                    SOME_ARM,
                    "Some(replayed) => Some((\"replay differs\", Some({ if left { break 'out None; } \
                     replayed }))),",
                ),
                (
                    "..Block::default()\n            }),\n        )),\n    }",
                    "..Block::default()\n            }),\n        )),\n    } }",
                ),
            ],
            "the arm Some(replayed) of fn compared returns another form",
        ),
        (
            &[("(\"left a process\", None)", "(\"violation\", None)")],
            "writes the literal \"violation\" 1 time in fn compared",
        ),
        (
            &[(
                "..Block::default()\n            }),\n        )),\n    }",
                "..Block::default()\n            }),\n        )),\n    }\n    .map(|(_, block)| \
                 (\"other class\", block))",
            )],
            "the arm Some(replayed) of fn compared stands in a match whose value is not the \
             function's",
        ),
        (
            &[("\"malformed summary\"", "\"pan\\x69c\"")],
            "a string literal of fn ending holds an escape other than",
        ),
        (
            &[(
                "(\"left a process\", None)",
                "(\"left a \\x70rocess\", None)",
            )],
            "a string literal of fn compared holds an escape other than",
        ),
        (
            &[(SOME_ARM, deep.as_str())],
            "the arm Some(replayed) of fn compared returns another form",
        ),
    ];
    for (plants, reason) in refused {
        let refusal = held(&planted(plants)).expect_err(reason);
        assert!(refusal.contains(reason), "{plants:?}: {refusal}");
        assert!(
            refusal.contains(SEEDS) && refusal.ends_with(ROW),
            "{refusal}"
        );
    }
    let words = |catch, panic, replay| class_words(&live, catch, panic, replay);
    assert_eq!(words([PANIC, "violation"], PANIC, REPLAY_DIFFERS), Ok(()));
    for (catch, panic, replay, reason) in [
        (
            ["no terminal", PANIC],
            PANIC,
            REPLAY_DIFFERS,
            "\"no terminal\" stands in CATCH_CLASSES",
        ),
        (
            [PANIC, PANIC],
            PANIC,
            REPLAY_DIFFERS,
            "makes the class \"violation\" at the arm Outcome::Violation",
        ),
        (
            ["violation", "panicked"],
            "panicked",
            REPLAY_DIFFERS,
            "holds \"panicked\" as PANIC",
        ),
        (
            ["violation", PANIC],
            "violation",
            REPLAY_DIFFERS,
            "holds \"violation\" as PANIC",
        ),
        (
            CATCH_CLASSES,
            PANIC,
            "replay differed",
            "holds \"replay differed\" as REPLAY_DIFFERS",
        ),
    ] {
        let refusal = words(catch, panic, replay).expect_err(reason);
        assert!(refusal.contains(reason), "{refusal}");
    }
}

/// The enclosing syntax determines whether an arm's `return` exits the function under test.
#[test]
fn each_clause_of_the_statement_rule_decides_whether_a_return_leaves_its_function() {
    const CLOSED: &str = "None => return Ending::Suspect(\"no terminal\".into()),\n        } };";
    const NESTED: &str = "None => return Ending::Suspect(\"no terminal\".into()),\n        } }\n        \
                          let summary = run(self);";
    let live = seeds();
    let held = |plants: &[(&str, &str)]| {
        class_words(&plant(&live, plants), CATCH_CLASSES, PANIC, REPLAY_DIFFERS)
    };
    let passing: [(&str, &[Plant]); 5] = [
        (
            "a group behind a ! that follows a sign is the operand of a unary !",
            &[
                (SUMMARY, "let summary = !(match &self.run {"),
                (
                    SUMMARY_END,
                    "None => return Ending::Suspect(\"no terminal\".into()),\n        })\n        \
                     .counts;",
                ),
            ],
        ),
        (
            "a group behind a ! that follows a keyword is the operand of a unary !",
            &[
                (SUMMARY, "let summary = if !(match &self.run {"),
                (
                    SUMMARY_END,
                    "None => return Ending::Suspect(\"no terminal\".into()),\n        })\n        \
                     .counts\n        {\n            return Ending::Pass;\n        };",
                ),
            ],
        ),
        (
            "a sibling => starts a statement",
            &[
                (
                    SUMMARY,
                    "let summary = match profile.is_empty() { true | false => match &self.run {",
                ),
                (SUMMARY_END, CLOSED),
            ],
        ),
        (
            "a brace group followed by a label starts a statement",
            &[
                (
                    SUMMARY,
                    "fn keep() {}\n        'read: { let summary = match &self.run {",
                ),
                (
                    SUMMARY_END,
                    "None => return Ending::Suspect(\"no terminal\".into()),\n        }; }",
                ),
            ],
        ),
        (
            "the last cut ahead of the group starts its statement",
            &[(
                SUMMARY,
                "fn keep() {}\n        let keep = |run: &Run| run;\n        let summary = match &self.run {",
            )],
        ),
    ];
    for (clause, plants) in passing {
        assert_eq!(held(plants), Ok(()), "{clause}");
    }
    let refused: [(&str, &[Plant], &str); 18] = [
        (
            "an fn right behind a cut is read in its statement",
            &[
                (
                    SUMMARY,
                    "let keep = 0;\n        fn run(seed: &Seed) -> &Summary { match &seed.run {",
                ),
                (SUMMARY_END, NESTED),
            ],
            LEFT_ENDING,
        ),
        (
            "an async ahead of move is read",
            &[
                (SUMMARY, "let summary = async move { match &self.run {"),
                (SUMMARY_END, CLOSED),
            ],
            LEFT_ENDING,
        ),
        (
            "a closure that takes a parameter is read by its one bar",
            &[
                (SUMMARY, "let summary = (|seed: &Seed| match &seed.run {"),
                (
                    SUMMARY_END,
                    "None => return Ending::Suspect(\"no terminal\".into()),\n        })(self);",
                ),
            ],
            LEFT_ENDING,
        ),
        (
            "a bracket group followed by an identifier starts no statement",
            &[(
                SUMMARY,
                "let summary = || #[allow(unused)] match &self.run {",
            )],
            LEFT_ENDING,
        ),
        (
            "a brace group followed by in starts no statement",
            &[
                (
                    SUMMARY,
                    "let summary = || for Seed { run } in seeds { match &self.run {",
                ),
                (SUMMARY_END, CLOSED),
            ],
            LEFT_ENDING,
        ),
        (
            "a brace group followed by where starts no statement",
            &[
                (
                    SUMMARY,
                    "fn run<T>(seed: &T) -> summary!{} where T: Seed { match &seed.run {",
                ),
                (SUMMARY_END, NESTED),
            ],
            LEFT_ENDING,
        ),
        (
            "a sibling , continues the statement",
            &[
                (
                    SUMMARY,
                    "fn run<T, U>(seed: &T) -> &Summary { match &seed.run {",
                ),
                (SUMMARY_END, NESTED),
            ],
            LEFT_ENDING,
        ),
        (
            "a comma list whose earlier element holds a closure is refused",
            &[
                (SUMMARY, "let summary = (|| 0, match &self.run {"),
                (
                    SUMMARY_END,
                    "None => return Ending::Suspect(\"no terminal\".into()),\n        })\n        .1;",
                ),
            ],
            LEFT_ENDING,
        ),
        (
            "a brace group followed by as starts no statement",
            &[(
                SUMMARY,
                "let summary = || { 0 } as usize + match &self.run {",
            )],
            LEFT_ENDING,
        ),
        (
            "a brace group followed by a sign starts no statement",
            &[(SUMMARY, "let summary = || { 0 } + match &self.run {")],
            LEFT_ENDING,
        ),
        (
            "the input of a macro's call is refused",
            &[
                (SUMMARY, "let summary = wrap! { match &self.run {"),
                (SUMMARY_END, CLOSED),
            ],
            LEFT_ENDING,
        ),
        (
            "the input of a macro's call in parentheses is refused",
            &[
                (SUMMARY, "let summary = wrap!(match &self.run {"),
                (
                    SUMMARY_END,
                    "None => return Ending::Suspect(\"no terminal\".into()),\n        });",
                ),
            ],
            LEFT_ENDING,
        ),
        (
            "a raw keyword ahead of a ! names a macro, whose input is refused",
            &[
                (SUMMARY, "let summary = r#if!(match &self.run {"),
                (
                    SUMMARY_END,
                    "None => return Ending::Suspect(\"no terminal\".into()),\n        });",
                ),
            ],
            LEFT_ENDING,
        ),
        (
            "the input of a macro's call in square brackets is refused",
            &[
                (SUMMARY, "let summary = wrap![match &self.run {"),
                (
                    SUMMARY_END,
                    "None => return Ending::Suspect(\"no terminal\".into()),\n        }];",
                ),
            ],
            LEFT_ENDING,
        ),
        (
            "the body of a macro_rules in parentheses is refused",
            &[
                (
                    SUMMARY,
                    "macro_rules! wrap ( () => { let summary = match &self.run {",
                ),
                (
                    SUMMARY_END,
                    "None => return Ending::Suspect(\"no terminal\".into()),\n        }; } );\n        \
                     let summary = wrap!();",
                ),
            ],
            LEFT_ENDING,
        ),
        (
            "the body of a macro_rules is refused",
            &[
                (
                    SUMMARY,
                    "macro_rules! wrap { () => { let summary = match &self.run {",
                ),
                (
                    SUMMARY_END,
                    "None => return Ending::Suspect(\"no terminal\".into()),\n        }; } }\n        \
                     let summary = wrap!();",
                ),
            ],
            LEFT_ENDING,
        ),
        (
            "the body of a macro_rules in square brackets is refused",
            &[
                (
                    SUMMARY,
                    "macro_rules! wrap [ () => { let summary = match &self.run {",
                ),
                (
                    SUMMARY_END,
                    "None => return Ending::Suspect(\"no terminal\".into()),\n        }; } ];\n        \
                     let summary = wrap!();",
                ),
            ],
            LEFT_ENDING,
        ),
        (
            "an arm block whose first word is return is read as a return",
            &[
                (MATCHED, "(|| match self::block(&mut rest, seed, listing) {"),
                (
                    SOME_ARM,
                    "Some(replayed) => { return Some((\"replay differs\", Some(replayed))); }",
                ),
                (COMPARED_END, CALLED),
            ],
            LEFT_COMPARED,
        ),
    ];
    for (clause, plants, reason) in refused {
        let refusal = held(plants).expect_err(clause);
        assert!(refusal.contains(reason), "{clause}: {refusal}");
    }
}

#[test]
fn a_watched_function_behind_a_macro_or_a_nested_fn_fails_the_class_word_reading() {
    const EXPANDED: &str = "holds the input of a macro";
    const ENDING_END: &str = "Ending::Suspect(terminal.to_string()),\n        }\n    }";
    const PASSED: &str = "Ending::Suspect(terminal.to_string()),\n        }\n    } {\n        \
                          Ending::Pass\n    }";
    const TAIL: &str = "the arm Some(replayed) of fn compared stands in a match";
    const WALKED: &str =
        "whose path to the body of fn compared passes a |, an async or an fn of a statement";
    const INNER_END: &str = "..Block::default()\n            }),\n        )),\n    }\n    }";
    const AROUND: &str =
        "the first brace group behind the name of fn compared, or a group around that fn";
    const TWICE: &str = "the words fn compared stand 2 times in the file";
    const NESTED: &str = "fn compared stands elsewhere than at file scope";
    const OUTSIDE: &str = "fn ending stands elsewhere than directly in an impl block at file scope";
    const FORM: &str = "another form than the one in which";
    const VALUE: &str = "whose value is not the function's";
    const CONDITIONAL: &str = "a square group that starts with cfg or cfg_attr";
    const INNER: &str = "an inner attribute that starts with cfg or cfg_attr";
    const FILE_START: &str = "use std::borrow::Cow;";
    let live = seeds();
    let held = |plants: &[(&str, &str)]| {
        class_words(&plant(&live, plants), CATCH_CLASSES, PANIC, REPLAY_DIFFERS)
    };
    let passing: [(&str, &[Plant]); 4] = [
        (
            "an inner attribute other than cfg or cfg_attr in the impl block of fn ending stands",
            &[(
                "impl Block {\n",
                "impl Block {\n    #![allow(clippy::cfg_not_test)]\n",
            )],
        ),
        (
            "an inner attribute other than cfg or cfg_attr of the file stands",
            &[(
                FILE_START,
                "#![allow(clippy::cfg_not_test)]\nuse std::borrow::Cow;",
            )],
        ),
        (
            "a nested fn item right ahead of the tail match ends its statement",
            &[(
                MATCHED,
                "fn keep() {}\n    match self::block(&mut rest, seed, listing) {",
            )],
        ),
        (
            "a nested fn item right ahead of a labeled tail block ends its statement",
            &[
                (
                    MATCHED,
                    "fn keep() {}\n    'read: { match self::block(&mut rest, seed, listing) {",
                ),
                (COMPARED_END, INNER_END),
            ],
        ),
    ];
    for (clause, plants) in passing {
        assert_eq!(held(plants), Ok(()), "{clause}");
    }
    let refused: [(&str, &[Plant], &str, &str); 31] = [
        (
            "an inner cfg attribute of the file is refused",
            &[(FILE_START, "#![cfg(any())]\nuse std::borrow::Cow;")],
            INNER,
            "the file that holds fn ending",
        ),
        (
            "an inner cfg_attr attribute of the file is refused",
            &[(
                FILE_START,
                "#![cfg_attr(any(), cfg(any()))]\nuse std::borrow::Cow;",
            )],
            INNER,
            "the file that holds fn ending",
        ),
        (
            "an inner cfg of the file spelled as a raw identifier is refused",
            &[(FILE_START, "#![r#cfg(any())]\nuse std::borrow::Cow;")],
            INNER,
            "the file that holds fn ending",
        ),
        (
            "an inner cfg attribute of the impl block that holds fn ending is refused",
            &[("impl Block {\n", "impl Block {\n    #![cfg(any())]\n")],
            INNER,
            "the impl block that holds fn ending",
        ),
        (
            "an inner cfg_attr attribute of the impl block that holds fn ending is refused",
            &[(
                "impl Block {\n",
                "impl Block {\n    #![cfg_attr(any(), cfg(any()))]\n",
            )],
            INNER,
            "the impl block that holds fn ending",
        ),
        (
            "an inner cfg spelled as a raw identifier in the impl block of fn ending is refused",
            &[("impl Block {\n", "impl Block {\n    #![r#cfg(any())]\n")],
            INNER,
            "the impl block that holds fn ending",
        ),
        (
            "a tail block led by a char literal and a sign is no labeled tail block",
            &[
                (
                    "match summary.terminal {",
                    "'x' + { match summary.terminal {",
                ),
                (
                    ENDING_END,
                    "Ending::Suspect(terminal.to_string()),\n        }\n        }\n    }",
                ),
            ],
            "the arm Outcome::Violation of fn ending stands in a match",
            VALUE,
        ),
        (
            "a labeled loop around the tail match is no labeled tail block",
            &[
                (
                    MATCHED,
                    "'a: loop { match self::block(&mut rest, seed, listing) {",
                ),
                (COMPARED_END, INNER_END),
            ],
            TAIL,
            VALUE,
        ),
        (
            "a char literal ahead of a colon is no label",
            &[
                (
                    "match summary.terminal {",
                    "'x': { match summary.terminal {",
                ),
                (
                    ENDING_END,
                    "Ending::Suspect(terminal.to_string()),\n        }\n        }\n    }",
                ),
            ],
            "the arm Outcome::Violation of fn ending stands in a match",
            VALUE,
        ),
        (
            "a lifetime ahead of a sign is no label",
            &[
                (
                    MATCHED,
                    "'a + { match self::block(&mut rest, seed, listing) {",
                ),
                (COMPARED_END, INNER_END),
            ],
            TAIL,
            VALUE,
        ),
        (
            "a braced macro's input in the return type is read as no body",
            &[
                (
                    "-> Ending {\n        let summary",
                    "-> ending_type! {\n        let summary",
                ),
                (ENDING_END, PASSED),
            ],
            "the first brace group behind the name of fn ending, or a group around that fn",
            EXPANDED,
        ),
        (
            "a braced macro's input in the where clause is read as no body",
            &[
                (
                    "-> Ending {\n        let summary",
                    "-> Ending where bound! {\n        let summary",
                ),
                (
                    ENDING_END,
                    "Ending::Suspect(terminal.to_string()),\n        }\n    }: Sized {\n        \
                     Ending::Pass\n    }",
                ),
            ],
            "the first brace group behind the name of fn ending, or a group around that fn",
            EXPANDED,
        ),
        (
            "a function inside a macro's input is read as no watched function",
            &[
                ("\nfn compared(", "\nmap_class! {\nfn compared("),
                (
                    COMPARED_END,
                    "..Block::default()\n            }),\n        )),\n    }\n}",
                ),
            ],
            "the first brace group behind the name of fn compared, or a group around that fn",
            EXPANDED,
        ),
        (
            "a macro above the group that holds the watched fn is read",
            &[
                ("\nfn compared(", "\nmap_class! {\n{\nfn compared("),
                (
                    COMPARED_END,
                    "..Block::default()\n            }),\n        )),\n    }\n}\n}",
                ),
            ],
            AROUND,
            EXPANDED,
        ),
        (
            "a macro's input that ends at the watched name is read from the name's own group",
            &[("\nfn compared(", "\nreplace!(fn compared);\nfn contrasted(")],
            AROUND,
            EXPANDED,
        ),
        (
            "a macro's input that ends at the watched name beside a disabled fn is a second fn",
            &[(
                "\nfn compared(",
                "\nreplace!(fn compared);\n#[cfg(any())]\nfn compared(",
            )],
            TWICE,
            FORM,
        ),
        (
            "a header in a macro's parentheses beside a fn of a nested module is a second fn",
            &[
                (
                    "\nfn compared(",
                    "\nreplace!(fn compared(block: &Block) -> Option<Block>);\nmod inner {\nfn compared(",
                ),
                (
                    COMPARED_END,
                    "..Block::default()\n            }),\n        )),\n    }\n}",
                ),
            ],
            TWICE,
            FORM,
        ),
        (
            "a trait's header without a body beside the method is a second fn",
            &[(
                "\nimpl Block {",
                "\ntrait Ends {\n    fn ending(&self, profile: &Text) -> Ending;\n}\nimpl Block {",
            )],
            "the words fn ending stand 2 times in the file",
            FORM,
        ),
        (
            "a watched fn inside a wrapper that the module names by an alias stands at no file scope",
            &[
                (
                    "\nfn compared(",
                    "\nuse self::compare_with_class as compared;\nfn compare_with_class(\n    \
                     block: &Block,\n    seed: u64,\n    code: Option<i32>,\n    printed: &str,\n    \
                     died: &'static str,\n    left: bool,\n    listing: &Listing,\n\
                     ) -> Option<(&'static str, Option<Block>)> {\nfn compared(",
                ),
                (
                    COMPARED_END,
                    "..Block::default()\n            }),\n        )),\n    }\n    }\n    \
                     compared(block, seed, code, printed, died, left, listing)\n        \
                     .map(|(_, block)| (\"other class\", block))",
                ),
            ],
            NESTED,
            FORM,
        ),
        (
            "a local fn of the watched name inside a renamed fn stands at no file scope",
            &[
                ("\nfn compared(", "\nfn contrasted("),
                (
                    MATCHED,
                    "fn compared(rest: &mut &[u8]) -> Option<(&'static str, Option<Block>)> {\n    \
                     match self::block(rest, seed, listing) {",
                ),
                (
                    COMPARED_END,
                    "..Block::default()\n            }),\n        )),\n    }\n    }\n    \
                     compared(&mut rest).map(|(_, block)| (\"other class\", block))",
                ),
            ],
            NESTED,
            FORM,
        ),
        (
            "a watched fn written as the arguments of an attribute stands at no file scope",
            &[
                ("\nfn compared(", "\n#[install_compared(fn compared("),
                (
                    "..Block::default()\n            }),\n        )),\n    }\n}",
                    "..Block::default()\n            }),\n        )),\n    }\n})]\nconst _: () = ();",
                ),
            ],
            NESTED,
            FORM,
        ),
        (
            "a method of an impl block inside a module stands in no impl block at file scope",
            &[
                ("\nimpl Block {", "\nmod inner {\nimpl Block {"),
                (
                    ENDING_END,
                    "Ending::Suspect(terminal.to_string()),\n        }\n    }\n}",
                ),
            ],
            OUTSIDE,
            FORM,
        ),
        (
            "a fn directly in a module's braces stands in no impl block",
            &[("\nimpl Block {", "\nmod block {")],
            OUTSIDE,
            FORM,
        ),
        (
            "a method's name on a fn at file scope stands in no impl block",
            &[
                (
                    "    fn ending(&self, profile: &Text) -> Ending {",
                    "}\nfn ending(block: &Block, profile: &Text) -> Ending {",
                ),
                (
                    ENDING_END,
                    "Ending::Suspect(terminal.to_string()),\n        }\n    }\nimpl Block {",
                ),
            ],
            OUTSIDE,
            FORM,
        ),
        (
            "a producing match under a disabled outer arm beside a live arm is refused by its cfg",
            &[
                (
                    MATCHED,
                    "match left {\n        #[cfg(any())]\n        \
                     true => match self::block(&mut rest, seed, listing) {",
                ),
                (
                    COMPARED_END,
                    "..Block::default()\n            }),\n        )),\n    },\n        \
                     true => Some((\"other class\", None)),\n        false => None,\n    }",
                ),
            ],
            CONDITIONAL,
            "stands on fn compared or inside its body",
        ),
        (
            "a cfg spelled as a raw identifier on a disabled outer arm is refused as a cfg",
            &[
                (
                    MATCHED,
                    "match left {\n        #[r#cfg(any())]\n        \
                     true => match self::block(&mut rest, seed, listing) {",
                ),
                (
                    COMPARED_END,
                    "..Block::default()\n            }),\n        )),\n    },\n        \
                     true => Some((\"other class\", None)),\n        false => None,\n    }",
                ),
            ],
            CONDITIONAL,
            "stands on fn compared or inside its body",
        ),
        (
            "a cfg attribute on the watched fn is refused",
            &[("\nfn compared(", "\n#[cfg(any())]\nfn compared(")],
            CONDITIONAL,
            "stands on fn compared or inside its body",
        ),
        (
            "an arm spelled in the tokens of a cfg_attr attribute is refused by that attribute",
            &[(
                PANIC_ARM,
                "#[cfg_attr(any(), ignored(match run {\n                \
                 Some(Run::Panicked(_)) => return Ending::Suspect(\"panic\".into()),\n            \
                 }))]\n            \
                 Some(Run::Panicked(..)) => return Ending::Suspect(\"other class\".into()),",
            )],
            CONDITIONAL,
            "stands on fn ending or inside its body",
        ),
        (
            "a nested fn whose return type is a braced macro holds no tail of its outer fn",
            &[
                (
                    MATCHED,
                    "return inner(&mut rest).map(|(_, block)| (\"other class\", block));\n    \
                     fn inner(rest: &mut &[u8]) -> replay_result! {} {\n    \
                     match self::block(rest, seed, listing) {",
                ),
                (COMPARED_END, INNER_END),
            ],
            TAIL,
            WALKED,
        ),
        (
            "a nested fn whose generic list holds lifetimes holds no tail of its outer fn",
            &[
                (
                    MATCHED,
                    "return inner(&mut rest).map(|(_, block)| (\"other class\", block));\n    \
                     fn inner<'a, 'b>(rest: &'a mut &'b [u8]) -> Option<(&'static str, Option<Block>)> {\n    \
                     match self::block(rest, seed, listing) {",
                ),
                (COMPARED_END, INNER_END),
            ],
            TAIL,
            WALKED,
        ),
        (
            "a nested fn whose where clause ends in a comma holds no tail of its outer fn",
            &[
                (
                    MATCHED,
                    "return inner::<u8>(&mut rest).map(|(_, block)| (\"other class\", block));\n    \
                     fn inner<T>(rest: &mut &[u8]) -> Option<(&'static str, Option<Block>)>\n    \
                     where\n        T: Copy,\n    {\n    match self::block(rest, seed, listing) {",
                ),
                (COMPARED_END, INNER_END),
            ],
            TAIL,
            WALKED,
        ),
    ];
    for (clause, plants, reason, form) in refused {
        let refusal = held(plants).expect_err(clause);
        assert!(
            refusal.contains(reason) && refusal.contains(form) && refusal.ends_with(ROW),
            "{clause}: {refusal}"
        );
    }
    for attribute in [
        "#![cfg(any())]",
        "#![cfg_attr(any(), cfg(any()))]",
        "#![r#cfg(any())]",
    ] {
        let planted = plant(
            &live,
            &[(FILE_START, &format!("{attribute}\n{FILE_START}"))],
        );
        let source = source(&planted).unwrap();
        for function in ["ending", "compared"] {
            let refusal = source.plain(function).expect_err(attribute);
            let holder = format!("{INNER} stands in the file that holds fn {function}");
            assert!(refusal.contains(&holder), "{attribute}: {refusal}");
        }
    }
}

#[test]
fn an_edit_of_a_watched_function_s_tokens_changes_the_digest_of_that_function_alone() {
    const VIOLATION_END: &str =
        "Outcome::Violation => Ending::Suspect(\"violation\".into()),\n            },";
    let live = seeds();
    let read = |text: &str| class_words(text, CATCH_CLASSES, PANIC, REPLAY_DIFFERS);
    let kept: [(&str, &[Plant]); 4] = [
        (
            "white space between the tokens of each function",
            &[
                (SUMMARY, "let summary\n=\tmatch & self . run {"),
                (
                    MATCHED,
                    "match self :: block ( & mut rest , seed , listing ) {",
                ),
            ],
        ),
        (
            "a plain comment, line or block, inside each function",
            &[
                (
                    SUMMARY,
                    "// a line\n        let summary = /* a block */ match &self.run {",
                ),
                (
                    MATCHED,
                    "/* a block */ match self::block(&mut rest, seed, listing) { // a line\n",
                ),
            ],
        ),
        (
            "an item planted ahead of each function and one behind fn compared",
            &[
                (
                    "    /// How the run of `profile` ended. A summary earns its ending only",
                    "    const AHEAD: u8 = 0;\n    /// How the run of `profile` ended. A summary \
                     earns its ending only",
                ),
                (
                    "/// The suspect class of a replay of the run of `seed` the sweep read as",
                    "fn ahead() {}\n/// The suspect class of a replay of the run of `seed` the \
                     sweep read as",
                ),
                (
                    "..Block::default()\n            }),\n        )),\n    }\n}",
                    "..Block::default()\n            }),\n        )),\n    }\n}\nconst BEHIND: u8 = 0;",
                ),
            ],
        ),
        (
            "a line of the doc comment ahead of each function ended by a carriage return too",
            &[
                (
                    "    /// rule of [`crate::sim::agrees`].\n",
                    "    /// rule of [`crate::sim::agrees`].\r\n",
                ),
                ("/// process`.\n", "/// process`.\r\n"),
            ],
        ),
    ];
    for (clause, plants) in kept {
        let text = plant(&live, plants);
        let held = (read(&text), pinned(&text, DIGESTS));
        assert_eq!(held, (Ok(()), Ok(())), "{clause}");
    }
    let changed: [(&str, &[Plant], &str); 9] = [
        (
            "a literal's text in fn ending",
            &[(
                "Suspect(\"no terminal\".into())",
                "Suspect(\"no end\".into())",
            )],
            "ending",
        ),
        (
            "a literal's text in fn compared",
            &[("(\"left a process\", None)", "(\"kept a process\", None)")],
            "compared",
        ),
        (
            "a word of the doc comment ahead of fn ending",
            &[(
                "    /// rule of [`crate::sim::agrees`].",
                "    /// rule of [`crate::sim::agreed`].",
            )],
            "ending",
        ),
        (
            "an attribute macro ahead of fn compared",
            &[("\nfn compared(", "\n#[class_map]\nfn compared(")],
            "compared",
        ),
        (
            "two signs of fn compared set apart",
            &[(
                "&& replayed.code == block.code",
                "& &replayed.code == block.code",
            )],
            "compared",
        ),
        (
            "a producing arm of fn ending in the tokens of an attribute other than cfg",
            &[(
                PANIC_ARM,
                "#[rustfmt::skip(Some(Run::Panicked(_)) => return Ending::Suspect(\"panic\".into()))]\n            \
                 Some(Run::Panicked(..)) => return Ending::Suspect(\"other class\".into()),",
            )],
            "ending",
        ),
        (
            "a producing arm of fn compared in the tokens of an attribute other than cfg",
            &[(
                SOME_ARM,
                "#[rustfmt::skip(Some(replayed) => return Some((\"replay differs\", Some(replayed))))]\n        \
                 Some(other) => Some((\"other class\", Some(other))),",
            )],
            "compared",
        ),
        (
            "a binary operator ahead of a match with a braced scrutinee",
            &[
                (
                    "Terminal::Complete { outcome, .. } => match outcome {",
                    "Terminal::Complete { outcome, .. } => { Ending::Pass + match { outcome } {",
                ),
                (
                    VIOLATION_END,
                    "Outcome::Violation => Ending::Suspect(\"violation\".into()),\n            } },",
                ),
            ],
            "ending",
        ),
        (
            "a unary operator ahead of the tail match with a braced scrutinee",
            &[("match summary.terminal {", "!match { summary.terminal } {")],
            "ending",
        ),
    ];
    for (clause, plants, function) in changed {
        let text = plant(&live, plants);
        assert_eq!(read(&text), Ok(()), "{clause}");
        let refusal = pinned(&text, DIGESTS).expect_err(clause);
        let named = format!("{SEEDS}: the tokens of fn {function} have the digest ");
        let printed = refusal
            .strip_prefix(named.as_str())
            .and_then(|rest| rest.get(..64));
        let printed = printed.unwrap_or_else(|| panic!("{clause}: {refusal}"));
        assert!(
            refusal.contains("and only then record the printed digest") && refusal.ends_with(ROW),
            "{clause}: {refusal}"
        );
        let records = DIGESTS
            .iter()
            .map(|&(name, record)| match name == function {
                true => (name, printed),
                false => (name, record),
            });
        let records: Vec<(&str, &str)> = records.collect();
        assert_eq!(pinned(&text, &records), Ok(()), "{clause}: {refusal}");
    }
    let compared: Vec<Plant> = DIGESTS
        .iter()
        .copied()
        .filter(|(name, _)| *name == "compared")
        .collect();
    let twice = [DIGESTS, &compared].concat();
    let unread = [DIGESTS, &[("ended", "")]].concat();
    const ENDING: &str = "fn ending(&self, profile: &Text) -> Ending {";
    let unbodied: [(&str, &[Plant], bool); 4] = [
        (
            "a const argument's brace group in the return type, read as the body",
            &[
                (
                    "Suspect(\"panic\".into())",
                    "Suspect(\"other class\".into())",
                ),
                (
                    "Suspect(\"violation\".into())",
                    "Suspect(\"another class\".into())",
                ),
                (
                    ENDING,
                    "fn ending(&self, profile: &Text) -> Ending<{ match run { \
                     Some(Run::Panicked(_)) => return Ending::Suspect(\"panic\".into()), \
                     Outcome::Violation => Ending::Suspect(\"violation\".into()), } }> {",
                ),
            ],
            true,
        ),
        (
            "a braced const argument ahead of a type",
            &[(
                ENDING,
                "fn ending(&self, profile: &Text) -> Ending<{ 0 }, u8> {",
            )],
            false,
        ),
        (
            "a braced const argument ahead of a braced type macro",
            &[(
                ENDING,
                "fn ending<T: Marker<{ 0 }>>(&self, profile: &Text) -> ending_type! {} {",
            )],
            false,
        ),
        (
            "a braced const argument in the signature of fn compared",
            &[(
                ") -> Option<(&'static str, Option<Block>)> {",
                ") -> Marked<{ 0 }, Option<(&'static str, Option<Block>)>> {",
            )],
            false,
        ),
    ];
    for (clause, plants, passes) in unbodied {
        let text = plant(&live, plants);
        if passes {
            assert_eq!(read(&text), Ok(()), "{clause}");
        }
        let refusal = pinned(&text, DIGESTS).expect_err(clause);
        assert!(
            refusal.contains("as one follows a braced const argument")
                && !refusal.contains("have the digest")
                && refusal.ends_with(ROW),
            "{clause}: {refusal}"
        );
    }
    let faults: [(&[Plant], &str, &str); 3] = [
        (
            &compared,
            "the tokens of fn ending have the digest",
            "holds 0 records of that function",
        ),
        (
            &twice,
            "the tokens of fn compared have the digest",
            "holds 2 records of that function",
        ),
        (&unread, "records a digest of fn ended", "does not read"),
    ];
    for (records, reason, held) in faults {
        let refusal = pinned(&live, records).expect_err(reason);
        assert!(
            refusal.contains(reason) && refusal.contains(held) && refusal.ends_with(ROW),
            "{refusal}"
        );
    }
}
