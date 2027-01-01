//! What Quint replays share, each part taken by the replays that need it: the loader for the ITF
//! traces that `quint run --mbt` writes, and the check of the model's `step` declaration.
//! [`fixtures!`] builds a replay's table of embedded traces, [`plain`] reads each number of a trace
//! as one integer type, [`opened`] checks a trace's model digest and length ahead of its first
//! state, and [`step_line`] holds a model's text to the choices that its replay drives. Each replay
//! interprets its own model's steps.
//!
//! The check reads a model of this repository by its words and its brackets, and it is no parser of Quint. It refuses
//! some right forms, and the replay then fails: a model whose first line opens with `#!`, a model that holds a string
//! over several lines, a copy of the pinned lines inside quotes ahead of them, and another spacing of a draw or of the
//! last two braces of `step`. [`choices`] refuses each string, and a `step` with no braces of its own that holds a draw,
//! and it panics over a choice that does not close. A word that Quint takes for no name, as `1slot`, passes [`choices`].
//! The controls can misread an `any {` inside quotes.
//!
//! A trace's number is a single-member `#bigint` object whose text parses as the replay's integer
//! type, or a JSON integer that type represents; [`plain`] refuses every other number as
//! `fixture number`.

use std::collections::BTreeSet;
use std::ops::Range;
use std::path::Path;

use serde_json::Value;
use sha2::{Digest, Sha256};

/// The integer type in which a replay reads each number of its traces.
pub(crate) trait Number: Copy + Into<Value> + std::str::FromStr {
    /// `of` returns `value` as `Self` if `value` is a JSON number that `Self` represents.
    fn of(value: &Value) -> Option<Self>;
}

impl Number for u64 {
    fn of(value: &Value) -> Option<Self> {
        value.as_u64()
    }
}

impl Number for i64 {
    fn of(value: &Value) -> Option<Self> {
        value.as_i64()
    }
}

/// `fixtures!` embeds a replay's committed ITF traces at compile time, each under its name. The
/// directory is relative to the file that invokes the macro.
macro_rules! fixtures {
    ($directory:literal; $($name:literal),* $(,)?) => {
        [$(($name, include_str!(concat!($directory, "/", $name, ".itf.json")))),*]
    };
}
pub(crate) use fixtures;

/// `written` returns the name of each ITF trace that a tool left in `directory`.
pub(crate) fn written(directory: &Path) -> BTreeSet<String> {
    let entries = std::fs::read_dir(directory).unwrap();
    let names = entries.map(|entry| entry.unwrap().file_name().into_string().unwrap());
    names
        .filter_map(|name| Some(name.strip_suffix(".itf.json")?.to_owned()))
        .collect()
}

/// `plain` converts ITF big integers in `v` to JSON integers representable by `N`.
///
/// # Errors
///
/// `plain` returns `fixture number` if an object containing `#bigint` has additional members, if
/// the `#bigint` value is not a string that parses as `N`, or if a JSON number is not
/// representable by `N`.
pub(crate) fn plain<N: Number>(v: &mut Value) -> Result<(), String> {
    match v {
        Value::Object(map) if map.contains_key("#bigint") => {
            *v = map["#bigint"]
                .as_str()
                .filter(|_| map.len() == 1)
                .and_then(|text| text.parse::<N>().ok())
                .ok_or("fixture number")?
                .into();
        }
        Value::Number(_) if N::of(v).is_none() => return Err("fixture number".into()),
        Value::Object(map) => map.values_mut().try_for_each(plain::<N>)?,
        Value::Array(list) => list.iter_mut().try_for_each(plain::<N>)?,
        _ => {}
    }
    Ok(())
}

/// `n` panics if `v` has no member `key` or if that member is not a JSON number representable by
/// `N`.
pub(crate) fn n<N: Number>(v: &Value, key: &str) -> N {
    N::of(&v[key]).unwrap()
}

/// In a `Trace` returned by [`opened`], every number of a state is a JSON integer representable by
/// the replay's integer type; `meta` is the trace's metadata object `#meta.<family>`.
pub(crate) struct Trace {
    pub(crate) states: Vec<Value>,
    pub(crate) meta: Value,
}

/// The lowercase hexadecimal SHA-256 of `bytes`.
pub(crate) fn digest(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// `opened` parses the trace `json` of the model family `family` and requires
/// `#meta.<family>.model_sha256` to be the lowercase hexadecimal SHA-256 of `model`. It then uses
/// [`plain`] to convert `#bigint` objects and check JSON numbers for representability by `N`, and
/// requires `#meta.<family>.steps` to be one less than the number of states. The digest check
/// verifies only that the recorded model digest matches the SHA-256 of `model`.
///
/// # Errors
///
/// If `serde_json` rejects `json`, `opened` returns the parser's error before checking the digest.
/// It then returns `fixture model digest` for another digest, the error of [`plain`], `fixture
/// states` if `states` is not an array, and `fixture length` if the array is empty or `steps`
/// differs from its length minus one.
///
/// For a duplicate member named `<name>`, the parser error includes `fixture member <name> repeated`.
pub(crate) fn opened<N: Number>(json: &str, model: &[u8], family: &str) -> Result<Trace, String> {
    let mut trace = parsed(json)?;
    if trace["#meta"][family]["model_sha256"] != digest(model) {
        return Err("fixture model digest".into());
    }
    plain::<N>(&mut trace)?;
    let Value::Array(states) = trace["states"].take() else {
        return Err("fixture states".into());
    };
    let steps = states
        .len()
        .checked_sub(1)
        .and_then(|steps| u64::try_from(steps).ok());
    if steps.is_none() || steps != trace["#meta"][family]["steps"].as_u64() {
        return Err("fixture length".into());
    }
    let meta = trace["#meta"][family].take();
    Ok(Trace { states, meta })
}

/// `edited` panics before calling `edit` if `json` fails to parse or any object repeats a member
/// name.
pub(crate) fn edited(json: &str, edit: impl FnOnce(&mut Value)) -> String {
    let mut trace = parsed(json).unwrap();
    edit(&mut trace);
    trace.to_string()
}

/// A line of a model's text that holds text outside comments.
struct Live {
    /// That text without the blanks at its end.
    text: String,
    /// `text` with a blank for each character inside quotes, so its words and its braces are the model's own.
    code: String,
    /// The count of braces and other brackets that stand open ahead of the line, and the lowest count on it.
    depth: i32,
    least: i32,
    /// Whether a string goes on behind the line.
    quoted: bool,
    /// The place of that text in the model. It starts with the line, or behind the closing mark of a comment that stands
    /// on the line ahead of the text.
    raw: Range<usize>,
}

/// What `mark` adds to the count of open brackets.
fn turn(mark: char) -> i32 {
    i32::from("{([".contains(mark)) - i32::from("})]".contains(mark))
}

/// What a place in a model's text stands in.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Inside {
    Code,
    Quotes,
    Comment,
}

/// The lines of `model` that hold text outside comments. A line ends at each line end that the model's reader takes for
/// one: a line feed, a carriage return and the two together. The text is read once in order, so a mark inside a comment
/// or inside quotes opens and closes nothing. A block comment leaves one blank on the line that closes it.
fn live_lines(model: &str) -> Vec<Live> {
    let mut lines = Vec::new();
    let mut inside = Inside::Code;
    let (mut start, mut depth) = (0, 0);
    for line in model.split(['\n', '\r']) {
        let (mut text, mut code) = (String::new(), String::new());
        let (mut from, mut end, mut at) = (0, 0, 0);
        while let Some(mark) = line[at..].chars().next() {
            let rest = &line[at..];
            match inside {
                Inside::Comment => {
                    let Some(close) = rest.find("*/") else {
                        break;
                    };
                    at += close + 2;
                    text.push(' ');
                    code.push(' ');
                    if end == 0 {
                        from = at;
                    }
                    inside = Inside::Code;
                }
                Inside::Code if rest.starts_with("//") => break,
                Inside::Code if rest.starts_with("/*") => {
                    at += 2;
                    inside = Inside::Comment;
                }
                Inside::Code | Inside::Quotes => {
                    at += mark.len_utf8();
                    if !mark.is_whitespace() {
                        end = at;
                    }
                    text.push(mark);
                    let quoted = inside == Inside::Quotes && mark != '"';
                    code.push(if quoted { ' ' } else { mark });
                    inside = match (mark, inside) {
                        ('"', Inside::Code) => Inside::Quotes,
                        ('"', _) => Inside::Code,
                        _ => inside,
                    };
                }
            }
        }
        if end > 0 {
            let opened = depth;
            let mut least = depth;
            for mark in code.chars() {
                depth += turn(mark);
                least = least.min(depth);
            }
            lines.push(Live {
                text: text.trim_end().to_owned(),
                code: code.trim_end().to_owned(),
                depth: opened,
                least,
                quoted: inside == Inside::Quotes,
                raw: start + from..start + end,
            });
        }
        start += line.len() + 1;
    }
    lines
}

/// Each place in `lines` where the lines of `wanted` stand as consecutive whole lines.
fn runs(lines: &[Live], wanted: &str) -> Vec<usize> {
    let wanted: Vec<&str> = wanted.lines().collect();
    let runs = lines.windows(wanted.len()).enumerate();
    runs.filter(|(_, run)| run.iter().map(|line| &line.text).eq(&wanted))
        .map(|(at, _)| at)
        .collect()
}

/// The words that open a declaration of a Quint module.
const DECLARES: [&str; 12] = [
    "action", "assume", "const", "def", "export", "import", "pure", "run", "temporal", "type",
    "val", "var",
];

/// Whether a declaration ends ahead of `line`: at another declaration or at the end of the module.
fn ends(line: &str) -> bool {
    let word = line.split_whitespace().next();
    word.is_some_and(|word| word == "}" || DECLARES.contains(&word))
}

/// The names, words and numbers of `lines` outside quotes, in their order.
fn words(lines: &[Live]) -> Vec<&str> {
    let part = |c: char| !c.is_ascii_alphanumeric() && c != '_';
    let words = lines.iter().flat_map(|line| line.code.split(part));
    words.filter(|word| !word.is_empty()).collect()
}

/// The [`live_lines`] of `model`, and `None` where it holds another count of modules than one or a string over several
/// lines, or opens with `#!`, whose line is none of the module's.
fn module_lines(model: &str) -> Option<Vec<Live>> {
    let lines = live_lines(model);
    let modules = words(&lines)
        .iter()
        .filter(|word| **word == "module")
        .count();
    let read = !model.starts_with("#!") && lines.iter().all(|line| !line.quoted);
    (modules == 1 && read).then_some(lines)
}

/// Whether `mark` is a part of a name, a word or a number.
fn in_word(mark: char) -> bool {
    mark.is_alphanumeric() || mark == '_'
}

/// The words that stand between two parts of an expression.
const JOINS: [&str; 6] = ["and", "else", "iff", "implies", "match", "or"];

/// Whether the declaration that opens at `lines[at]` is the module's own: the module's brace alone stands open ahead of
/// it, and each declaration up to it opens behind a whole one. A declaration that opens behind a part of an expression,
/// as the second in `val a = val b = 0`, belongs to that expression. The expression may then end behind `lines[at]`,
/// and the check does not read where.
fn owned(lines: &[Live], at: usize) -> bool {
    let mut outer = String::new();
    let mut depth = 0;
    for line in &lines[..at] {
        for mark in line.code.chars().chain([' ']) {
            let turned = turn(mark);
            depth += turned;
            match (depth == 1 && turned < 1, in_word(mark)) {
                (true, true) => outer.push(mark),
                (true, false) => outer.extend([' ', mark, ' ']),
                _ => outer.push(' '),
            }
        }
    }
    let outer: Vec<&str> = outer.split_whitespace().collect();
    let opens = |at: &usize| outer[*at] == "nondet" || DECLARES.contains(&outer[*at]);
    let behind_whole = |at: usize| match &outer[..at] {
        [] => true,
        [.., "if", ")"] => false,
        [.., ".", "*"] => true,
        [.., last] => {
            let end = |mark: char| in_word(mark) || "\"})];".contains(mark);
            last.ends_with(end) && !JOINS.contains(last)
        }
    };
    let mut opened = (0..outer.len()).filter(opens).chain([outer.len()]);
    lines[at].depth == 1 && opened.all(behind_whole)
}

const OTHER_CHOICES: &str = "the model's step chooses among other actions than the replay drives";

/// `step_line` requires `step`, the declaration of the model's `step` whose choices a replay
/// drives, to stand in the one module of `model` as consecutive whole lines outside comments, as a
/// declaration of the module and of no other action, with another declaration of the module or its
/// end behind it. The words `action step` have to open it, and to stand outside comments and quotes
/// there alone.
///
/// # Errors
///
/// `step_line` returns `Err` for every other `model`.
pub(crate) fn step_line(model: &str, step: &str) -> Result<(), &'static str> {
    step_span(model, step).map(drop).ok_or(OTHER_CHOICES)
}

/// The range in `model` of the lines that [`step_line`] takes for `step`.
fn step_span(model: &str, step: &str) -> Option<Range<usize>> {
    let lines = module_lines(model)?;
    let words = words(&lines);
    let declared = words.windows(2).filter(|pair| *pair == ["action", "step"]);
    let at = *runs(&lines, step).first()?;
    let end = at + step.lines().count();
    let behind = lines.get(end)?;
    let opens = self::words(&lines[at..end]).starts_with(&["action", "step"]);
    let whole = opens && owned(&lines, at) && owned(&lines, end) && ends(&behind.code);
    (declared.count() == 1 && whole).then(|| lines[at].raw.start..lines[end - 1].raw.end)
}

/// `wrapped_choice` requires `body`, every line in the body of `action`, to stand in the one module
/// of `model` outside comments as that body: the draws of its arguments and then the actions that
/// it chooses among or calls. `action` is one that the replay's `step` names. It has to open on a
/// line `action <action> = {` of the module itself, and the brace that closes it to stand on a line
/// of its own, with another declaration or the end of the module behind it. The same lines in
/// another action count for nothing.
///
/// # Errors
///
/// `wrapped_choice` returns `Err` for every other `model`.
pub(crate) fn wrapped_choice(
    model: &str,
    (action, body): (&str, &str),
) -> Result<(), &'static str> {
    let span = wrapped_span(model, (action, body));
    span.map(drop).ok_or(OTHER_CHOICES)
}

/// Where [`wrapped_choice`] finds its lines in a model.
struct Wrapped {
    /// The line that opens the action, and the brace that closes it.
    opens: Range<usize>,
    closes: Range<usize>,
    body: Range<usize>,
}

fn wrapped_span(model: &str, (action, body): (&str, &str)) -> Option<Wrapped> {
    let lines = module_lines(model)?;
    let opens = format!("action {action} = {{");
    let open = (lines.iter()).position(|line| line.text.trim_start() == opens)?;
    let close = open + 1 + lines[open + 1..].iter().position(|line| line.least < 2)?;
    let whole = lines[close].text.trim_start() == "}" && ends(&lines.get(close + 1)?.code);
    let held = &lines[open + 1..close];
    let same = held.iter().map(|line| line.text.as_str()).eq(body.lines());
    let found = || Wrapped {
        opens: lines[open].raw.clone(),
        closes: lines[close].raw.clone(),
        body: held[0].raw.start..held[held.len() - 1].raw.end,
    };
    (owned(&lines, open) && whole && same).then(found)
}

/// The places in `text` where the first item of each choice opens, an outer choice's ahead of those
/// inside it.
fn opened_choices(text: &str) -> Vec<usize> {
    let choices = text.match_indices("any {");
    choices.map(|(at, any)| at + any.len()).collect()
}

/// The ranges in `text` of the items of the choice whose first item opens at `from`, and the place
/// of the brace that closes the choice. A comma inside brackets parts no items, and nothing but
/// blanks between a last comma and the brace is no item. Nothing but blanks ahead of a comma is one.
pub(crate) fn items(text: &str, mut from: usize) -> (Vec<Range<usize>>, usize) {
    let mut items = Vec::new();
    let mut depth = 0;
    let first = from;
    for (at, mark) in text.char_indices().skip_while(|(at, _)| *at < first) {
        match mark {
            ',' | '}' if depth == 0 => {
                if mark == ',' || !text[from..at].trim().is_empty() {
                    items.push(from..at);
                }
                if mark == '}' {
                    return (items, at);
                }
                from = at + 1;
            }
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            _ => {}
        }
    }
    panic!("premise: the choice closes: {text}")
}

/// Whether `text` is one name, word or number.
fn named(text: &str) -> bool {
    !text.is_empty() && text.chars().all(in_word)
}

/// Whether `line` draws one name from the set of another name and holds nothing else.
fn draws(line: &str) -> bool {
    let drawn = line.trim().strip_prefix("nondet ");
    let drawn = drawn.and_then(|draw| draw.strip_suffix(".oneOf()")?.split_once(" = "));
    drawn.is_some_and(|(name, set)| named(name) && named(set))
}

/// The name of the action that `item` is or calls. An argument of the call is a name or a number.
pub(crate) fn called(item: &str) -> Option<&str> {
    let Some((name, arguments)) = item.split_once('(') else {
        return named(item).then_some(item);
    };
    let mut arguments = arguments.strip_suffix(')')?.split(',');
    (named(name) && arguments.all(|argument| named(argument.trim()))).then_some(name)
}

/// The names of the actions that `step` chooses among. `step` holds one choice, and nothing ahead of it or behind it but
/// the draws and the braces of `action step = any { ... }` or of `action step = { ... any { ... } }` with a draw on each
/// line. Each alternative is the name of an action or one call of it.
///
/// # Errors
///
/// `choices` returns `Err` for every other form of `step` whose first choice closes: those names may not exhaust its
/// steps.
///
/// # Panics
///
/// `choices` panics where one name stands twice, since a step of that name would then stand for two
/// choices, and where the first choice of `step` does not close.
pub(crate) fn choices(step: &str) -> Result<BTreeSet<&str>, &'static str> {
    let opened = opened_choices(step);
    if step.contains('"') {
        return Err(OTHER_CHOICES);
    }
    let from = *opened.first().ok_or(OTHER_CHOICES)?;
    let (items, close) = items(step, from);
    let (ahead, behind) = (step[..from].trim_start(), step[close..].split_whitespace());
    let behind: Vec<&str> = behind.collect();
    let mut lines = ahead.lines();
    let whole = match (lines.next(), lines.next_back()) {
        (Some("action step = any {"), None) => behind == ["}"],
        (Some("action step = {"), Some(choice)) => {
            choice.trim() == "any {" && lines.all(draws) && behind == ["}", "}"]
        }
        _ => false,
    };
    if !whole || opened.len() != 1 {
        return Err(OTHER_CHOICES);
    }
    let mut names = BTreeSet::new();
    for item in items {
        let name = called(step[item].trim()).ok_or(OTHER_CHOICES)?;
        assert!(names.insert(name), "`step` names {name} twice");
    }
    Ok(names)
}

/// `model` with `live` in the place of the text at `span`.
fn replaced(model: &str, span: &Range<usize>, live: &str) -> String {
    [&model[..span.start], live, &model[span.end..]].concat()
}

/// `model` with the lines `live` in the place of the live text at `span`, which opens a line. Where the closing mark of a
/// comment stands ahead of that text, the mark stays and `live` starts on a line of its own.
fn relined(model: &str, span: &Range<usize>, live: &str) -> String {
    let opens = model[..span.start].is_empty() || model[..span.start].ends_with(['\n', '\r']);
    replaced(model, span, &[if opens { "" } else { "\n" }, live].concat())
}

/// `text` with the lines `more` ahead of the brace that ends its module.
fn lengthened(text: &str, more: &str) -> String {
    let lines = live_lines(text);
    let end = lines.last().filter(|line| line.code.trim() == "}");
    let end = end.expect("premise: the module ends on a line of its own");
    relined(text, &(end.raw.start..end.raw.start), &format!("{more}\n"))
}

/// Each text of `text` that holds `init` as one more item of one of its choices, ahead of the first
/// or behind the last.
fn grown(text: &str) -> Vec<String> {
    let mut texts = Vec::new();
    for from in opened_choices(text) {
        let close = items(text, from).1;
        let ends_in_comma = text[..close].trim_end().ends_with(',');
        let last = if ends_in_comma { "init" } else { ", init" };
        texts.push(replaced(text, &(from..from), "init, "));
        texts.push(replaced(text, &(close..close), last));
    }
    texts
}

/// Each text of `text` that lacks one item of one of its choices.
fn lessened(text: &str) -> Vec<String> {
    let opened = opened_choices(text).into_iter();
    let items = opened.flat_map(|from| items(text, from).0);
    let without = |item: Range<usize>| {
        let comma = usize::from(text[item.end..].starts_with(','));
        replaced(text, &(item.start..item.end + comma), "")
    };
    items.map(without).collect()
}

/// The lines of `text`, each in a line comment.
fn commented(text: &str) -> String {
    text.lines().map(|line| format!("//{line}\n")).collect()
}

/// The lines of `text` in a block comment, and `None` where `text` holds the mark that would close it.
fn blocked(text: &str) -> Option<String> {
    (!text.contains("*/")).then(|| format!("/*\n{text}\n*/\n"))
}

/// The texts of `model` that a control edits. `live`, which the model holds at `span`, is the live text of each:
///
/// - the model itself;
/// - the model below a copy of `live` in line comments, and below one in a block comment where [`blocked`] gives it;
/// - the model ahead of two comments that hold the brace of a module, the last one with no line end;
/// - where a blank opens `live`, the model whose live text opens behind the closing mark of a comment that began a line
///   ahead.
fn placed(model: &str, span: &Range<usize>, live: &str) -> Vec<String> {
    let crossing = live.strip_prefix(' ');
    let crossing = crossing.map(|inner| replaced(model, span, &format!("/* its\n*/{inner}")));
    let texts = [
        model.to_owned(),
        commented(live) + model,
        format!("{model}\n/*\n}}\n*/\n// }}"),
    ];
    let block = blocked(live).map(|block| block + model);
    texts.into_iter().chain(block).chain(crossing).collect()
}

/// `refuses_a_changed_wrapper` is the control of a replay's [`wrapped_choice`]. For each action and
/// its body in `wrapped` it asserts that `wrapped_choice` refuses these texts of `model`:
///
/// - the lines hold one more item of a choice, or lack one;
/// - another choice stands ahead of them in the action, or the first draw spells its set in other words;
/// - they stand in line comments or in a block comment alone;
/// - they stand twice, or as an inner choice behind which the outer one goes on;
/// - a line goes on behind them between two line comments that name the marks of a block, or behind
///   the action's closing brace, also where a lone carriage return ends the brace's own comment;
/// - they stand in another action alone: at the end of the module, behind an action that closes on a
///   line of its body or on the line that opens the other, or in an action of the same name in a
///   module ahead of the model's;
/// - the action stands inside another one, with a declaration behind it;
/// - the action stands whole in a comment that opens behind a comment's mark inside quotes, ahead of
///   the action without them.
///
/// It asserts that `wrapped_choice` takes the text with a line comment that names the mark of a
/// block ahead of the lines, the text with a comment's mark and a brace inside quotes ahead of the
/// action, the text with a declaration ahead of the action that a `;` ends, the text with another
/// action of the same body, and the text whose lines end in a carriage return and a line feed. Each
/// stands for every text that [`placed`] gives.
pub(crate) fn refuses_a_changed_wrapper(model: &[u8], wrapped: &[(&str, &str)]) {
    let model = std::str::from_utf8(model).unwrap();
    for &(action, body) in wrapped {
        let held = |model: &str| {
            let held = wrapped_span(model, (action, body));
            held.unwrap_or_else(|| panic!("premise: {action} holds {body}"))
        };
        for model in placed(model, &held(model).body, body) {
            let Wrapped {
                opens,
                closes,
                body: span,
            } = held(&model);
            let with = |live: &str| relined(&model, &span, live);
            let held_body = &model[opens.end..span.end];
            let other = format!("  action otherWrapper = {{{held_body}");
            let beside = |text: &str| lengthened(text, &format!("{other}\n  }}"));
            let landed = wrapped_choice(&beside(&model), ("otherWrapper", body));
            assert_eq!(landed, Ok(()), "premise: the other action stands");
            let live = &model[span.start..span.end];
            let drawn = live.replacen(".oneOf()", ".exclude(Set()).oneOf()", 1);
            assert_ne!(drawn, live, "premise: {action} draws an argument");
            let ahead = |text: &str, more: &str| {
                relined(text, &(opens.start..opens.start), &format!("{more}\n"))
            };
            let own = &model[opens.start..closes.end];
            let inside =
                format!("  action otherWrapper = {{\n{own}\n    val ready = true\n    init\n  }}");
            let close = "    val ready = true\n    init\n  else init";
            let unspaced = format!("  action otherWrapper=if(true)\n{own}\n{close}");
            let quoted = format!(
                "  pure val marker = \"//\" /*\n  action {action} = {{\n{body}\n  }}\n  val other = true\n*/"
            );
            let earlier =
                format!("module earlier {{\n  action {action} = {{{held_body}\n  }}\n}}\n");
            let nested = "    any {\n    any {\n    any {\n";
            let nested = format!("{nested}{body}\n  }}\n}}\n    , init\n    }}");
            let changed = grown(body).into_iter().chain(lessened(body));
            let changed = changed.map(|live| ("another choice", with(&live)));
            for (what, text) in changed.chain([
                ("line comments", with(&(commented(body) + "    init"))),
                ("another draw", replaced(&model, &span, &drawn)),
                (
                    "a choice ahead",
                    with(&format!("    if (true) init else\n{body}")),
                ),
                ("a block", with(&format!("/*\n{body}\n*/\n    init"))),
                ("twice", with(&format!("{body}\n{body}"))),
                ("an inner choice", with(&nested)),
                (
                    "a line between marks",
                    with(&format!("{body}\n// /*\n    .then(init)\n// */")),
                ),
                (
                    "a line behind the brace",
                    with(&format!("{body}\n  }}\n    .then(init)\n{other}")),
                ),
                (
                    "a line behind a carriage return",
                    with(&format!(
                        "{body}\n  }} // its end\r    .then(init)\n{other}"
                    )),
                ),
                ("another action alone", beside(&with("    init"))),
                (
                    "the next action alone",
                    with(&format!("    init }}\n{other}")),
                ),
                (
                    "an action behind the brace alone",
                    with(&format!("    init\n  }}{other}")),
                ),
                ("an earlier module alone", earlier + &with("    init")),
                (
                    "inside another action",
                    relined(&model, &(opens.start..closes.end), &inside),
                ),
                (
                    "inside another action with no blank",
                    relined(&model, &(opens.start..closes.end), &unspaced),
                ),
                (
                    "a comment behind a mark in quotes",
                    ahead(&with("    init"), &quoted),
                ),
            ]) {
                let checked = wrapped_choice(&text, (action, body));
                assert_eq!(checked, Err(OTHER_CHOICES), "{action}, {what}");
            }
            for (what, text) in [
                ("a mark in a comment", with(&format!("// /*\n{body}"))),
                (
                    "marks in quotes",
                    ahead(&model, "  pure val marker = \"/* {\""),
                ),
                (
                    "a mark behind a declaration",
                    ahead(&model, "  pure val ready = true;"),
                ),
                ("another action as well", beside(&model)),
                ("both marks of a line end", model.replace('\n', "\r\n")),
            ] {
                let checked = wrapped_choice(&text, (action, body));
                assert_eq!(checked, Ok(()), "{action}, {what}");
            }
        }
    }
}

/// `refuses_a_grown_step` is the control of a replay's [`step_line`]. It asserts that `step_line`
/// refuses these texts of `model`:
///
/// - `step` holds the model's own `init` as one more item of one of its choices, whatever blanks or
///   comment part the declaration's two words, by itself and below a copy of `step` in line
///   comments or in a block comment;
/// - `step` lacks one item of one of its choices, or a comment parts the word `any`;
/// - a line goes on behind `step`, also where the text ahead of that line stands as it stood, between two line comments
///   that name the marks of a block, or behind a comment that a lone carriage return ends;
/// - a string over several lines stands ahead of `step`, by each line end;
/// - `step` stands whole below another `action step`, or in a second module alone;
/// - `step` stands inside another action alone, with a declaration behind it, behind a bracket or another part of that
///   action's expression, or in a comment alone that opens behind a comment's mark inside quotes;
/// - `step` stands inside another action alone, below a first line that opens with `#!` and holds a closing bracket.
///
/// It asserts that `step_line` refuses the declaration of another action, whose name begins with `step`, in the place of
/// `step`, where the model holds both, the lines of a declaration up to a local one of its expression, and the lines of
/// another action from a `step` inside it to that action's end.
/// It asserts that `step_line` takes the text that keeps `step` below such a copy, below a
/// declaration whose longer name begins or ends with those words, below a line comment that names
/// the mark of a block, below a comment's mark and a brace inside quotes, below `module` and
/// `action step` inside quotes, below a declaration that a
/// `;` ends, and ahead of a declaration of each kind, and the text whose lines end in a carriage
/// return and a line feed. Each stands for every text that [`placed`] gives and for `step` with a
/// comment inside the declaration.
pub(crate) fn refuses_a_grown_step(model: &[u8], step: &str) {
    let model = std::str::from_utf8(model).unwrap();
    let held = |text: &str, wanted: &[&str]| {
        let lines = live_lines(text);
        words(&lines)
            .windows(wanted.len())
            .any(|words| words == wanted)
    };
    assert!(
        held(model, &["action", "init"]) && !held(step, &["init"]),
        "premise: the model defines `init`, which its step does not choose"
    );
    assert!(step.contains("any {"), "premise: `step` holds a choice");
    let copies = [String::new(), commented(step)];
    let copies: Vec<String> = copies.into_iter().chain(blocked(step)).collect();
    let noted = step.replacen("action step ", "action step/* its choices */", 1);
    let held = |model: &str| step_span(model, step).expect("premise: the model holds `step`");
    let span = held(model);
    let texts = placed(model, &span, step).into_iter();
    let texts = texts.map(|text| (text, step));
    let noted = [(relined(model, &span, &noted), &*noted)];
    for (model, declared) in texts.chain(noted) {
        let span = held(&model);
        let checked = |live: &str| step_line(&relined(&model, &span, live), step);
        let refused = |live: &str| assert_eq!(checked(live), Err(OTHER_CHOICES), "{live}");
        let taken = |live: &str| assert_eq!(checked(live), Ok(()), "{live}");
        for grown in grown(declared) {
            for between in [" ", "  ", "\t", "\n  ", " /**/ "] {
                let live = grown.replacen("action step", &format!("action{between}step"), 1);
                for copy in &copies {
                    refused(&format!("{copy}{live}"));
                }
            }
        }
        for lessened in lessened(declared) {
            refused(&lessened);
        }
        refused(&format!("{declared}\n    .then(init)"));
        refused(&format!("{declared}\n  .then(init)"));
        refused(&format!("{declared}\n// /*\n    .then(init)\n// */"));
        refused(&format!("{declared} // its end\r    .then(init)"));
        let behind = replaced(&model, &(span.end..span.end), "\n    .then(init)");
        assert_eq!(step_line(&behind, step), Err(OTHER_CHOICES), "{behind}");
        for end in ["\n", "\r", "\r\n"] {
            refused(&format!("  pure val label = \"a{end}b\"\n{declared}"));
        }
        refused(&declared.replacen("any {", "an/**/y {", 1));
        refused(&format!("  action step = init\n{declared}"));
        refused(&format!("  action /**/step = init\n{declared}"));
        let inner = format!("{declared}\n    val ready = true\n    init");
        for (ahead, close) in [
            (" = {", "}"),
            (" = (", ")"),
            (" =", ""),
            (" =\n    val ahead = true", ""),
            ("=val ahead = true", ""),
            (" = if (true)", "else init"),
            ("=if(true)", "else init"),
            (" = if (true) init else", ""),
            (" = true and", ""),
            (" = init.then(init)\n    .then(", ")"),
        ] {
            refused(&format!("  action other{ahead}\n{inner}\n  {close}"));
        }
        let nested = relined(
            &model,
            &span,
            &format!("  action other = {{\n{inner}\n  }}"),
        );
        for first in ["#!quint run # }", "#!quint run # ]"] {
            let marked = format!("{first}\n{nested}");
            assert_eq!(step_line(&marked, step), Err(OTHER_CHOICES), "{first}");
        }
        let quoted = "  pure val marker = \"//\" /*";
        refused(&format!("{quoted}\n{step}\n  val other = true\n*/"));
        let second = format!("\nmodule second {{\n{declared}\n  val other = true\n}}\n");
        let moved = relined(&model, &span, "  val other = true") + &second;
        let modules = live_lines(&moved);
        let modules = words(&modules).into_iter().filter(|word| *word == "module");
        assert_eq!(modules.count(), 2, "premise: the second module is live");
        assert_eq!(step_line(&moved, step), Err(OTHER_CHOICES), "{second}");
        for copy in &copies {
            taken(&format!("{copy}{declared}"));
        }
        taken(&format!("  action stepped = init\n{declared}"));
        let stepped = relined(
            &model,
            &span,
            &format!("  action stepped = init\n{declared}"),
        );
        let checked = step_line(&stepped, "  action stepped = init");
        assert_eq!(checked, Err(OTHER_CHOICES), "another action's declaration");
        let part = "  action step =\n    action pick = any {init}";
        let parted = format!("{part}\n    val ready = true\n    if (ready) init else pick");
        let checked = step_line(&relined(&model, &span, &parted), part);
        assert_eq!(checked, Err(OTHER_CHOICES), "a part of the declaration");
        let tail = format!("{step}\n    step\n  }}");
        let held = format!("  action other = {{\n{tail}");
        let checked = step_line(&relined(&model, &span, &held), &tail);
        assert_eq!(checked, Err(OTHER_CHOICES), "the end of another action");
        taken(&format!("  pure val label = \"module\"\n{declared}"));
        taken(&format!("  pure val label = \"action step\"\n{declared}"));
        taken(&format!("  pure val transactionstep = 0\n{declared}"));
        taken(&format!("  pure val ready = true;\n{declared}"));
        taken(&format!("// /*\n{declared}"));
        taken(&format!("  pure val marker = \"/* {{\"\n{declared}"));
        assert_eq!(step_line(&model.replace('\n', "\r\n"), step), Ok(()));
        for behind in [
            "action other = init",
            "assume other = true",
            "const OTHER: int",
            "def other(x) = x",
            "export other.*",
            "import other.*",
            "pure val OTHER = 1",
            "run otherTest = init",
            "temporal other = always(true)",
            "type Other = int",
            "val\tother = true",
            "var other: int",
        ] {
            taken(&format!("{declared}\n  {behind}"));
            taken(&format!("{declared}\n{behind}"));
        }
    }
}

/// `refuses_a_choice_ahead` is the control of a replay's [`choices`], over a `step` whose braces hold draws ahead of its
/// alternatives. It asserts that `choices` refuses `step` with another choice ahead of the alternatives, on their line,
/// on one of its own, behind a draw, between two draws of one line or ahead of the braces, with a line behind them, with
/// a choice as one of them, and with one that goes on behind its call, takes an expression or is empty, and with a draw of
/// no name. It asserts that `choices` takes the form with no braces around its choice, and refuses a call behind that and a
/// string in it.
pub(crate) fn refuses_a_choice_ahead(step: &str) {
    choices(step).expect("premise: `step` draws and then chooses");
    let plain = "action step = any {scan, load}";
    assert_eq!(choices(plain), Ok(BTreeSet::from(["scan", "load"])));
    assert_eq!(choices(&format!("{plain}.then(init)")), Err(OTHER_CHOICES));
    let quoted = "action step = any {emit(\"(\"), idle}";
    assert_eq!(choices(quoted), Err(OTHER_CHOICES));
    let other = "if (true) init else";
    for (from, to) in [
        ("any {", format!("{other} any {{")),
        ("any {", format!("{other}\n    any {{")),
        (".oneOf()\n", format!(".oneOf() {other}\n")),
        (
            ".oneOf()\n",
            format!(".oneOf( ) {other} nondet more = Set(1).oneOf()\n"),
        ),
        ("action step = ", format!("action step = {other} ")),
        ("),", ").then(init),".to_owned()),
        ("),", " or true),".to_owned()),
        ("),", "),,".to_owned()),
        ("    any {", "    nondet  = .oneOf()\n    any {".to_owned()),
        ("\n  }", "\n    .then(init)\n  }".to_owned()),
        ("any {", "any {any {init}, ".to_owned()),
    ] {
        let changed = step.replacen(from, &to, 1);
        assert_ne!(changed, step, "premise: `step` holds {from}");
        assert_eq!(choices(&changed), Err(OTHER_CHOICES), "{changed}");
    }
}

/// `refuses_a_partial_trace` is the control of a replay that opens its trace through [`opened`] with
/// `i64`s and refuses a first state other than `init`. `json` is a committed trace of the family
/// `family` with no recipe to compare, whose states hold the model's record under the name `state`.
/// It asserts that `replay` refuses the trace cut ahead of its first state at state 0, where the
/// recorded steps are lowered to match, and refuses for the length alone the same cut beside the
/// steps as recorded, a trace short of its last state, and steps of -1, of 0, of null and of no
/// member, each with every state kept, with the first alone and with none. The first state alone
/// fits steps of 0: `replay` returns `init` and no other action of it.
pub(crate) fn refuses_a_partial_trace(
    json: &str,
    (family, state): (&str, &str),
    replay: impl Fn(&str) -> Result<Vec<(String, String)>, String>,
) {
    let replayed = |edit: &dyn Fn(&mut Vec<Value>, &mut Value)| {
        replay(&edited(json, |trace| {
            let mut states = trace["states"].take();
            edit(states.as_array_mut().unwrap(), &mut trace["#meta"][family]);
            trace["states"] = states;
        }))
    };
    let length = || Err("fixture length".to_owned());
    let trace = parsed(json).unwrap();
    let second = trace["states"][1][state]["ev"]["act"].as_str().unwrap();
    assert_eq!(
        replayed(&|states, meta| {
            states.remove(0);
            meta["steps"] = (states.len() - 1).into();
        }),
        Err(format!(
            "action 0: the trace starts at {second}, not at init"
        ))
    );
    assert_eq!(replayed(&|states, _| drop(states.remove(0))), length());
    assert_eq!(replayed(&|states, _| drop(states.pop())), length());
    for steps in [Some((-1).into()), Some(0.into()), Some(Value::Null), None] {
        for kept in [usize::MAX, 1, 0] {
            let expected = match kept == 1 && steps == Some(0.into()) {
                true => Ok(vec![("init".to_owned(), String::new())]),
                false => length(),
            };
            assert_eq!(
                replayed(&|states, meta| {
                    states.truncate(kept);
                    let meta = meta.as_object_mut().unwrap();
                    match steps.clone() {
                        Some(steps) => meta.insert("steps".into(), steps),
                        None => meta.remove("steps"),
                    };
                }),
                expected,
                "steps {steps:?}, states kept: {kept}"
            );
        }
    }
}

fn parsed(json: &str) -> Result<Value, String> {
    let Unique(value) = serde_json::from_str(json).map_err(|e| e.to_string())?;
    Ok(value)
}

/// Each object in the JSON value has distinct member names.
struct Unique(Value);

impl<'de> serde::Deserialize<'de> for Unique {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(Values)
    }
}

struct Values;

impl<'de> serde::de::Visitor<'de> for Values {
    type Value = Unique;

    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("a JSON value")
    }

    fn visit_bool<E>(self, value: bool) -> Result<Unique, E> {
        Ok(Unique(value.into()))
    }

    fn visit_i64<E>(self, value: i64) -> Result<Unique, E> {
        Ok(Unique(value.into()))
    }

    fn visit_u64<E>(self, value: u64) -> Result<Unique, E> {
        Ok(Unique(value.into()))
    }

    fn visit_f64<E>(self, value: f64) -> Result<Unique, E> {
        Ok(Unique(value.into()))
    }

    fn visit_str<E>(self, value: &str) -> Result<Unique, E> {
        Ok(Unique(value.into()))
    }

    fn visit_unit<E>(self) -> Result<Unique, E> {
        Ok(Unique(Value::Null))
    }

    fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<Unique, A::Error> {
        let mut items = Vec::new();
        while let Some(Unique(item)) = seq.next_element()? {
            items.push(item);
        }
        Ok(Unique(Value::Array(items)))
    }

    fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<Unique, A::Error> {
        let mut members = serde_json::Map::new();
        while let Some(name) = map.next_key::<String>()? {
            let Unique(value) = map.next_value()?;
            if members.contains_key(&name) {
                let repeated = format!("fixture member {name} repeated");
                return Err(serde::de::Error::custom(repeated));
            }
            members.insert(name, value);
        }
        Ok(Unique(Value::Object(members)))
    }
}
