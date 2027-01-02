//! What Quint replays share, each part taken by the replays that need it: the loader for the ITF
//! traces that `quint run --mbt` writes, and the check of the model's `step` declaration.
//! [`fixtures!`] builds a replay's table of embedded traces, [`plain`] reads each number of a trace
//! as one integer type, [`opened`] checks a trace's model digest and length ahead of its first
//! state, and [`step_line`] holds a model's text to the choices that its replay drives. [`Unique`]
//! reads a JSON value and refuses an object that names a member twice; the replay of TLC's
//! behaviors in `storage::recovery_replay_tests` takes it too. Each replay interprets its own
//! model's steps.
//!
//! One reader, [`read`], tells the code of a model's text from its strings and comments, ends a
//! line where the reader of a model's file does, and counts the braces. The checks of a model, the
//! readers of a pinned `step` and every edit that a control makes take the text through it.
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
    /// That text, a string with its quotes, without the blanks at its end. A block comment leaves
    /// one blank where it closes.
    text: String,
    /// The line in the model's text: from its start, or from behind the mark that closes a block
    /// comment which an earlier line opened, to the end of `text`.
    raw: Range<usize>,
    /// The braces that stand open ahead of the line.
    depth: i32,
    /// The fewest braces that stand open at a place of the line.
    low: i32,
}

/// A model's text as [`read`] gives it.
struct Read {
    /// The text with a blank in the place of each byte of a comment and of each byte between two
    /// quotes. A place in it is the same place in the text.
    bare: String,
    /// The lines that hold text outside comments, in their order.
    lines: Vec<Live>,
}

/// `read` reads `model` once in order, as the lexer of Quint reads what the reader of a model's
/// file hands it. A string runs from a quote to the next one and a block comment from its mark to
/// the next closing mark, both over line ends; a line comment runs to the end of its line. A mark
/// inside a string or a comment opens nothing. A line ends at a line feed, at a carriage return
/// and at the two together. A brace counts outside strings and comments alone. A string or a
/// comment with no end runs to the end of the text.
///
/// The tool that lists a model's cases reads strings and comments by the same rules, in `bare` of
/// `crates/kestrike-tools/src/quint_check/standbys/reduce.rs`. No case holds the two readers to
/// each other.
fn read(model: &str) -> Read {
    #[derive(PartialEq)]
    enum Part {
        Code,
        Quoted,
        Line,
        Block,
    }
    let opened = |start: usize, depth: i32| Live {
        text: String::new(),
        raw: start..start,
        depth,
        low: depth,
    };
    let kept = |mut line: Live| {
        line.text.truncate(line.text.trim_end().len());
        (line.raw.end > line.raw.start).then_some(line)
    };
    let mut bare = String::with_capacity(model.len());
    let mut lines = Vec::new();
    let (mut part, mut depth, mut at) = (Part::Code, 0, 0);
    let (mut line, mut inside) = (opened(0, 0), false);
    while let Some(mark) = model[at..].chars().next() {
        let rest = &model[at..];
        let mut len = mark.len_utf8();
        if mark == '\n' || mark == '\r' {
            len += usize::from(rest.starts_with("\r\n"));
            if part == Part::Line {
                part = Part::Code;
            }
            lines.extend(kept(std::mem::replace(&mut line, opened(at + len, depth))));
            inside = part == Part::Block;
            bare.push_str(&rest[..len]);
            at += len;
            continue;
        }
        let quote = mark == '"';
        let shown = match part {
            Part::Code if rest.starts_with("//") => {
                (part, len) = (Part::Line, 2);
                None
            }
            Part::Code if rest.starts_with("/*") => {
                (part, len) = (Part::Block, 2);
                None
            }
            Part::Code => {
                if quote {
                    part = Part::Quoted;
                }
                depth += i32::from(mark == '{') - i32::from(mark == '}');
                line.low = line.low.min(depth);
                Some(true)
            }
            Part::Quoted => {
                if quote {
                    part = Part::Code;
                }
                Some(quote)
            }
            Part::Block if rest.starts_with("*/") => {
                (part, len) = (Part::Code, 2);
                if std::mem::take(&mut inside) {
                    line.raw = at + len..at + len;
                }
                line.text.push(' ');
                None
            }
            Part::Line | Part::Block => None,
        };
        if shown.is_some() {
            line.text.push(mark);
            if !mark.is_whitespace() {
                line.raw.end = at + len;
            }
        }
        match shown {
            Some(true) => bare.push(mark),
            _ => bare.extend(std::iter::repeat_n(' ', len)),
        }
        at += len;
    }
    lines.extend(kept(line));
    Read { bare, lines }
}

/// The texts of the lines of `model` outside comments.
fn live(model: &str) -> Vec<String> {
    let lines = read(model).lines.into_iter();
    lines.map(|line| line.text).collect()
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

/// The names, words and numbers of `bare` in their order.
fn words(bare: &str) -> Vec<&str> {
    let part = |c: char| !c.is_ascii_alphanumeric() && c != '_';
    bare.split(part).filter(|word| !word.is_empty()).collect()
}

/// `model` as [`read`] gives it, and `None` where it holds another count of modules than one.
fn module(model: &str) -> Option<Read> {
    let read = read(model);
    let words = words(&read.bare);
    let modules = words.iter().filter(|word| **word == "module").count();
    (modules == 1).then_some(read)
}

const OTHER_CHOICES: &str = "the model's step chooses among other actions than the replay drives";

/// `step_line` requires `step`, the declaration of the model's `step` whose choices a replay
/// drives, to stand in the one module of `model` as consecutive whole lines outside comments, and
/// as a declaration of that module: one brace deep, with another declaration or the end of the
/// module behind it at the same depth. The words `action step` have to stand outside comments and
/// quotes there alone. `step` itself has to be one declaration: no line behind its first opens
/// another, or closes the module, at the depth of the first.
///
/// # Errors
///
/// `step_line` returns `Err` for every other `model` and `step`.
pub(crate) fn step_line(model: &str, step: &str) -> Result<(), &'static str> {
    step_span(model, step).map(drop).ok_or(OTHER_CHOICES)
}

/// The range in `model` of the lines that [`step_line`] takes for `step`.
fn step_span(model: &str, step: &str) -> Option<Range<usize>> {
    let Read { bare, lines } = module(model)?;
    let words = words(&bare);
    let declared = words.windows(2).filter(|pair| *pair == ["action", "step"]);
    let at = *runs(&lines, step).first()?;
    let end = at + step.lines().count();
    let behind = lines.get(end)?;
    let own = lines[at].depth == 1 && behind.depth == 1 && ends(&behind.text);
    let single = |line: &Live| line.depth > 0 || !ends(&line.text);
    let single = read(step).lines.iter().skip(1).all(single);
    (declared.count() == 1 && own && single).then(|| lines[at].raw.start..lines[end - 1].raw.end)
}

/// `wrapped_choice` requires `choice`, the lines that `action` chooses among or calls, to stand in
/// the one module of `model` outside comments as the last lines in the body of `action`, and once in
/// that body. `action` is one that the replay's `step` names. The first line of the text that
/// reads `action <action> = {` has to open it as a declaration of the module, one brace deep.
/// The brace that closes it has to stand on a line of its own, with
/// another declaration or the end of the module behind it. The same lines in another action count
/// for nothing.
///
/// # Errors
///
/// `wrapped_choice` returns `Err` for every other `model`.
pub(crate) fn wrapped_choice(
    model: &str,
    (action, choice): (&str, &str),
) -> Result<(), &'static str> {
    let span = wrapped_span(model, (action, choice));
    span.map(drop).ok_or(OTHER_CHOICES)
}

/// The range in `model` of the line that opens `action`, and the range of the lines that
/// [`wrapped_choice`] takes for `choice`.
fn wrapped_span(
    model: &str,
    (action, choice): (&str, &str),
) -> Option<(Range<usize>, Range<usize>)> {
    let lines = module(model)?.lines;
    let opens = format!("action {action} = {{");
    let open = (lines.iter()).position(|line| line.text.trim_start() == opens)?;
    let body = &lines[open + 1..];
    let close = (body.iter()).position(|line| line.low <= lines[open].depth)?;
    let last = close.checked_sub(choice.lines().count())?;
    let whole = body[close].text.trim_start() == "}" && ends(&body.get(close + 1)?.text);
    let own = lines[open].depth == 1 && whole;
    let span = || body[last].raw.start..body[close - 1].raw.end;
    (own && runs(&body[..close], choice) == [last]).then(|| (lines[open].raw.clone(), span()))
}

/// The places in `bare` where the first item of each choice opens, an outer choice's ahead of those
/// inside it.
fn opened_choices(bare: &str) -> Vec<usize> {
    let choices = bare.match_indices("any {");
    choices.map(|(at, any)| at + any.len()).collect()
}

/// The ranges in `bare` of the items of the choice whose first item opens at `from`, and the place
/// of the brace that closes the choice; `None` where no brace closes it. A comma inside brackets
/// parts no items, and nothing but blanks between a last comma and the brace is no item.
fn items(bare: &str, mut from: usize) -> Option<(Vec<Range<usize>>, usize)> {
    let mut items = Vec::new();
    let mut depth = 0;
    let first = from;
    for (at, mark) in bare.char_indices().skip_while(|(at, _)| *at < first) {
        match mark {
            ',' | '}' if depth == 0 => {
                if !bare[from..at].trim().is_empty() {
                    items.push(from..at);
                }
                if mark == '}' {
                    return Some((items, at));
                }
                from = at + 1;
            }
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            _ => {}
        }
    }
    None
}

/// `bare` behind the draws that open it, each a `nondet` of one value of a set on one line. A
/// `nondet` that draws in another way stays.
fn behind_draws(mut bare: &str) -> &str {
    fn drawn(bare: &str) -> Option<&str> {
        let (draw, behind) = bare.split_once(".oneOf()")?;
        (draw.starts_with("nondet ") && !draw.contains('\n')).then_some(behind)
    }
    while let Some(behind) = drawn(bare) {
        bare = behind.trim_start();
    }
    bare
}

/// The name that `call` holds alone or calls, its arguments in one pair of parentheses that closes
/// at the end of `call`; `None` for every other text.
fn named(call: &str) -> Option<&str> {
    let part = |c: char| !c.is_ascii_alphanumeric() && c != '_';
    let (name, arguments) = call.split_at(call.find(part).unwrap_or(call.len()));
    let mut depth = 0;
    let closes = |mark: char| {
        depth += i32::from(mark == '(') - i32::from(mark == ')');
        depth == 0
    };
    let whole = arguments.is_empty()
        || arguments.starts_with('(')
            && arguments.chars().position(closes) == Some(arguments.chars().count() - 1);
    (!name.is_empty() && whole).then_some(name)
}

/// The names of the actions that `step` chooses among, in their order. `step` has to be the words
/// `action step =` and one choice `any {...}`, alone or in braces behind draws, and each item of
/// the choice a name or a call, alone, behind draws, or in braces behind draws. A comment counts
/// as blanks.
///
/// # Errors
///
/// For a `step` of another form, one that holds a condition or another action ahead of its choice
/// or behind it, or an item that is neither a name nor a call, `alternatives` returns a sentence
/// that ends in the number and the text of the line of `step` where that form begins.
pub(crate) fn alternatives(step: &str) -> Result<Vec<&str>, String> {
    let bare = read(step).bare;
    let place = |part: &str| part.as_ptr() as usize - bare.as_ptr() as usize;
    let other = |at: usize| {
        let line = bare[..at].matches('\n').count();
        let text = step.lines().nth(line).unwrap_or_default();
        let line = line + 1;
        format!(
            "`step` has another form than one choice among actions, from its line {line}: {text}"
        )
    };
    let from = *opened_choices(&bare).first().ok_or_else(|| other(0))?;
    let (items, close) = items(&bare, from).ok_or_else(|| other(from))?;
    let mut head = bare[..from - "any {".len()].trim();
    for word in ["action", "step", "="] {
        let behind = head.strip_prefix(word).ok_or_else(|| other(place(head)))?;
        head = behind.trim_start();
    }
    let (draws, closing) = match head.strip_prefix('{') {
        Some(draws) => (draws.trim_start(), "}"),
        None => (head, ""),
    };
    let ahead = behind_draws(draws);
    let behind = bare[close + 1..].trim();
    if !ahead.is_empty() || behind != closing {
        let at = if ahead.is_empty() { behind } else { ahead };
        return Err(other(place(at)));
    }
    let name = |item: Range<usize>| {
        let item = bare[item].trim();
        let braced = item
            .strip_prefix('{')
            .and_then(|item| item.strip_suffix('}'));
        let call = behind_draws(braced.unwrap_or(item).trim());
        let name = named(call).ok_or_else(|| other(place(call)))?;
        let at = place(name);
        Ok(&step[at..at + name.len()])
    };
    items.into_iter().map(name).collect()
}

/// The names of the actions that `step` chooses among.
///
/// # Panics
///
/// `choices` panics with the error of [`alternatives`] where that reads no names from `step`, and
/// where one name stands twice, since a step of that name would then stand for two choices.
pub(crate) fn choices(step: &str) -> BTreeSet<&str> {
    let mut names = BTreeSet::new();
    for name in alternatives(step).unwrap_or_else(|other| panic!("{other}")) {
        assert!(names.insert(name), "`step` names {name} twice");
    }
    names
}

/// `model` with `live` in the place of the text at `span`.
fn replaced(model: &str, span: &Range<usize>, live: &str) -> String {
    [&model[..span.start], live, &model[span.end..]].concat()
}

/// `model` with the lines `live` in the place of the lines at `span`, a range that [`read`] gave
/// for them. Where `span` starts behind the mark that closes a block comment, the blank that the
/// comment leaves there stands for the first blank of `live`.
fn placed(model: &str, span: &Range<usize>, live: &str) -> String {
    let marked = model[..span.start].ends_with("*/");
    let behind = live.strip_prefix(' ').filter(|_| marked);
    replaced(model, span, behind.unwrap_or(live))
}

/// Each text of `text` that holds `init` as one more item of one of its choices, ahead of the first
/// or behind the last. A choice is one that stands outside comments and quotes.
fn grown(text: &str) -> Vec<String> {
    let bare = read(text).bare;
    let mut texts = Vec::new();
    for from in opened_choices(&bare) {
        let close = items(&bare, from).expect("premise: the choice closes").1;
        let ends_in_comma = bare[..close].trim_end().ends_with(',');
        let last = if ends_in_comma { "init" } else { ", init" };
        texts.push(replaced(text, &(from..from), "init, "));
        texts.push(replaced(text, &(close..close), last));
    }
    texts
}

/// Each text of `text` that lacks one item of one of its choices. A choice is one that stands
/// outside comments and quotes.
fn lessened(text: &str) -> Vec<String> {
    let bare = read(text).bare;
    let items = |from| items(&bare, from).expect("premise: the choice closes").0;
    let items = opened_choices(&bare).into_iter().flat_map(items);
    let without = |item: Range<usize>| {
        let comma = usize::from(text[item.end..].starts_with(','));
        replaced(text, &(item.start..item.end + comma), "")
    };
    items.map(without).collect()
}

/// `text` with its first draw outside comments and quotes taken from another set, where it holds
/// a draw.
fn redrawn(text: &str) -> Option<String> {
    let at = read(text).bare.find(".oneOf()")?;
    Some(replaced(text, &(at..at), ".exclude(Set())"))
}

/// The lines of `text`, each in a line comment.
fn commented(text: &str) -> String {
    text.lines().map(|line| format!("//{line}\n")).collect()
}

/// `text` below a block comment that names a choice and closes in the place of the first blank of
/// `text`.
fn crossed(text: &str) -> String {
    let text = text.strip_prefix(' ');
    format!(
        "/* any {{init,\n*/{}",
        text.expect("premise: the lines open with a blank")
    )
}

/// `refuses_a_changed_wrapper` is the control of a replay's [`wrapped_choice`]. For each action and
/// its lines in `wrapped` it asserts that `wrapped_choice` refuses these texts of `model`, each of
/// which differs from `model` outside comments:
///
/// - the lines hold one more item of a choice, or lack one, or take their first draw from another
///   set;
/// - they stand in line comments or in a block comment alone, and the text reads outside comments
///   as the one without them;
/// - they stand twice, or as an inner choice behind which the outer one goes on;
/// - a line goes on behind them between two line comments that name the marks of a block, or behind
///   the action's closing brace, also behind a comment there that a lone carriage return ends;
/// - they stand in another action alone: at the end of the module, behind an action that closes on a
///   line of its body or on the line that opens the other, in an action of the same name in a
///   module ahead of the model's, or in a copy of the action inside a block comment that opens
///   behind a string of two slashes;
/// - the action stands whole in the body of another action, with a value and an expression behind
///   it there.
///
/// It asserts that `wrapped_choice` takes the text with a line comment that names the mark of a
/// block ahead of the lines, the text with a string of that mark there, and the text with another
/// action of the same body, which the control has first read by itself at the place where it
/// stands: ahead of the brace that closes the module. Each stands for `model`, for `model` below a
/// comment that holds the lines, and for `model` with a block comment that names a choice and
/// closes on the first of the lines. A text that needs a block comment around the lines or around
/// the action's body is left out where those hold the mark that closes one.
pub(crate) fn refuses_a_changed_wrapper(model: &[u8], wrapped: &[(&str, &str)]) {
    let model = std::str::from_utf8(model).unwrap();
    for &(action, choice) in wrapped {
        let held = |model: &str| {
            wrapped_span(model, (action, choice))
                .unwrap_or_else(|| panic!("premise: {action} holds {choice}"))
        };
        let below = placed(model, &held(model).1, &crossed(choice));
        for model in [model.to_owned(), commented(choice) + model, below] {
            let (opened, span) = held(&model);
            let with = |live: &str| placed(&model, &span, live);
            let body = &model[opened.end..span.end];
            let other = format!("  action otherWrapper = {{{body}");
            let beside = |text: &str| {
                let end = read(text)
                    .bare
                    .rfind('}')
                    .expect("premise: the module closes");
                let text = replaced(text, &(end..end), &format!("\n{other}\n  }}\n"));
                let read = wrapped_choice(&text, ("otherWrapper", choice));
                assert_eq!(read, Ok(()), "premise: {action}, the added action");
                text
            };
            let earlier = format!("module earlier {{\n  action {action} = {{{body}\n  }}\n}}\n");
            let nested = "    any {\n    any {\n    any {\n";
            let nested = format!("{nested}{choice}\n  }}\n}}\n    , init\n    }}");
            let inner = with(&format!("{choice}\n  }}\n  val ready = true\n  ready"));
            let inner = replaced(
                &inner,
                &(opened.start..opened.start),
                "  action helper = {\n",
            );
            let quoted = "\n  pure val marker = \"//\" /*\n";
            let quoted =
                format!("{quoted}  action {action} = {{{body}\n  }}\n  val unmarked = true */");
            let top = read(&model)
                .bare
                .find('{')
                .expect("premise: the module opens")
                + 1;
            let changed = grown(choice).into_iter().chain(lessened(choice));
            let changed = changed.chain(redrawn(choice));
            let mut refused: Vec<_> = changed
                .map(|live| ("another choice", with(&live)))
                .collect();
            refused.extend([
                ("twice", with(&format!("{choice}\n{choice}"))),
                ("an inner choice", with(&nested)),
                (
                    "a line between marks",
                    with(&format!("{choice}\n// /*\n    .then(init)\n// */")),
                ),
                (
                    "a line behind the brace",
                    with(&format!("{choice}\n  }}\n    .then(init)\n{other}")),
                ),
                (
                    "a line behind a carriage return",
                    with(&format!(
                        "{choice}\n  }} // a note\r    .then(init)\n{other}"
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
                ("inside another action", inner),
            ]);
            let mut hidden = vec![("line comments", with(&(commented(choice) + "    init")))];
            if !choice.contains("*/") {
                hidden.push(("a block", with(&format!("/*\n{choice}\n*/\n    init"))));
            }
            for (what, text) in &hidden {
                let alone = live(&with("    init"));
                assert_eq!(live(text), alone, "premise: {action}, {what}");
            }
            refused.extend(hidden);
            if !body.contains("*/") {
                let copy = replaced(&with("    init"), &(top..top), &quoted);
                refused.push(("a copy behind a string of two slashes", copy));
            }
            let lines = live(&model);
            for (what, text) in refused {
                assert_ne!(live(&text), lines, "premise: {action}, {what}");
                let checked = wrapped_choice(&text, (action, choice));
                assert_eq!(checked, Err(OTHER_CHOICES), "{action}, {what}");
            }
            for (what, text) in [
                ("a mark in a comment", with(&format!("// /*\n{choice}"))),
                (
                    "a mark in a string",
                    with(&format!("    val marked = \"/*\"\n{choice}")),
                ),
                ("another action as well", beside(&model)),
            ] {
                let checked = wrapped_choice(&text, (action, choice));
                assert_eq!(checked, Ok(()), "{action}, {what}");
            }
        }
    }
}

/// `refuses_a_grown_step` is the control of a replay's [`step_line`]. It asserts that `step_line`
/// refuses these texts of `model`, each of which differs from `model` outside comments:
///
/// - `step` holds the model's own `init` as one more item of one of its choices, whatever blanks or
///   comment part the declaration's two words, by itself and below a copy of `step` in line
///   comments or in a block comment;
/// - `step` lacks one item of one of its choices, or a comment parts the word `any`;
/// - a line goes on behind `step`, also between two line comments that name the marks of a block,
///   and behind a line comment that a lone carriage return ends;
/// - `step` stands whole below another `action step`, in the body of another action with a value
///   and an expression behind it there, or in a second module, alone or beside the first, where
///   the text holds two modules outside comments;
/// - `step` stands in a block comment that opens behind a string of two slashes, and the grown one
///   below a string of the mark that opens a block.
///
/// It asserts that `step_line` takes the text that keeps `step` below such a copy, below a
/// declaration whose longer name begins or ends with those words, below a line comment or a string
/// that names the mark of a block, and ahead of a declaration of each kind; that it takes the
/// second module by itself; and that it takes the text with each line end as a carriage return,
/// alone or ahead of the line feed. Each stands for `step` as `model` holds it, with a comment
/// inside the declaration, and with a block comment that names a choice and closes on the
/// declaration's first line; and each of these for `model` and for `model` below a copy of `step`
/// in line comments or in a block comment. A block comment around `step` is left out where
/// `step` holds the mark that closes one.
pub(crate) fn refuses_a_grown_step(model: &[u8], step: &str) {
    let model = std::str::from_utf8(model).unwrap();
    assert!(
        model.contains("\n  action init = ") && !step.contains("init"),
        "premise: the model defines `init`, which its step does not choose"
    );
    let block = (!step.contains("*/")).then(|| format!("/*\n{step}\n*/\n"));
    let copies = [Some(String::new()), Some(commented(step)), block.clone()];
    let copies: Vec<String> = copies.into_iter().flatten().collect();
    let noted = step.replacen("action step ", "action step/* its choices */", 1);
    let forms = [step, &noted, &crossed(step)];
    let held = |model: &str| step_span(model, step).expect("premise: the model holds `step`");
    for (above, declared) in copies
        .iter()
        .flat_map(|above| forms.map(|declared| (above, declared)))
    {
        let model = format!("{above}{model}");
        let model = placed(&model, &held(&model), declared);
        let span = held(&model);
        let with = |live: &str| placed(&model, &span, live);
        let lines = live(&model);
        let refused = |live: &str| {
            let text = with(live);
            assert_ne!(self::live(&text), lines, "premise: {live}");
            assert_eq!(step_line(&text, step), Err(OTHER_CHOICES), "{live}");
        };
        let taken = |text: &str| assert_eq!(step_line(text, step), Ok(()), "{text}");
        let grown = grown(declared);
        for grown in &grown {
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
        refused(&format!("{declared} // a note\r    .then(init)"));
        let any = opened_choices(&read(declared).bare)[0] - "ny {".len();
        refused(&replaced(declared, &(any..any), "/**/"));
        refused(&format!("  action step = init\n{declared}"));
        refused(&format!("  action /**/step = init\n{declared}"));
        refused(&format!(
            "  action helper = {{\n{declared}\n  val ready = true\n  ready\n  }}"
        ));
        if block.is_some() {
            let old = format!("  pure val marker = \"//\" /*\n{step}\n  val unmarked = true */");
            let grown = &grown[0];
            refused(&format!(
                "{old}\n  pure val opener = \"/*\"\n{grown}\n  // */"
            ));
        }
        let second = format!("\nmodule second {{\n{declared}\n  val other = true\n}}\n");
        taken(&second);
        for first in [model.clone(), with("  val other = true")] {
            let both = first + &second;
            let bare = read(&both).bare;
            let modules = words(&bare).into_iter().filter(|word| *word == "module");
            assert_eq!(modules.count(), 2, "premise: two modules outside comments");
            assert_eq!(step_line(&both, step), Err(OTHER_CHOICES), "{second}");
        }
        for copy in &copies {
            taken(&with(&format!("{copy}{declared}")));
        }
        taken(&with(&format!("  action stepped = init\n{declared}")));
        taken(&with(&format!(
            "  pure val transactionstep = 0\n{declared}"
        )));
        taken(&with(&format!("// /*\n{declared}")));
        taken(&with(&format!("  pure val marked = \"/*\"\n{declared}")));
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
            taken(&with(&format!("{declared}\n  {behind}")));
            taken(&with(&format!("{declared}\n{behind}")));
        }
        taken(&model.replace('\n', "\r"));
        taken(&model.replace('\n', "\r\n"));
    }
}

/// `refuses_a_choice_ahead` is the control of a replay that compares its traces with [`choices`]
/// of `step`. It asserts that [`alternatives`] reads no names from `step` with a condition and
/// another action ahead of its choice, or with another action behind it, and returns an error
/// that ends in the line which holds them, where `step_line` takes `model` with the same lines;
/// and that it reads the names of `step` as the replay pins it.
pub(crate) fn refuses_a_choice_ahead(model: &[u8], step: &str) {
    let model = std::str::from_utf8(model).unwrap();
    let span = step_span(model, step).expect("premise: the model holds `step`");
    let bare = read(step).bare;
    let any = opened_choices(&bare)[0];
    let close = items(&bare, any).expect("premise: the choice closes").1 + 1;
    let any = any - "any {".len();
    for (at, other) in [(any, "if (true) another else "), (close, ".then(another)")] {
        let pin = replaced(step, &(at..at), other);
        let grown = placed(model, &span, &pin);
        assert_eq!(step_line(&grown, &pin), Ok(()), "premise: {pin}");
        let line = pin.lines().find(|line| line.contains("another"));
        let refused = alternatives(&pin).expect_err(&pin);
        assert!(refused.ends_with(line.unwrap()), "{refused}");
    }
    assert!(alternatives(step).is_ok_and(|names| !names.is_empty()));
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
#[derive(PartialEq)]
pub(super) struct Unique(pub(super) Value);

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

#[cfg(test)]
mod tests {
    //! Cases of the reader of a model's text, of the check of a model's `step` and of the controls of
    //! that check, over texts that no committed model holds. Each text of a model is made from the
    //! committed extent model, and each expected value is written out here.

    use super::*;

    const MODEL: &[u8] = include_bytes!("../../../quint/extent.qnt");
    /// The `step` of the extent model and the lines under its first wrapper, as the replay of that
    /// model pins them.
    const STEP: &str = "  action step = any {someReserve, someRelease}";
    const RESERVE: (&str, &str) = (
        "someReserve",
        "    nondet n = Set(1, 2, 3).oneOf()\n    reserve(n)",
    );

    fn model() -> &'static str {
        std::str::from_utf8(MODEL).unwrap()
    }

    /// The model with `live` in the place of its `step`.
    fn stepped(live: &str) -> String {
        let span = step_span(model(), STEP).expect("premise: the model holds `step`");
        placed(model(), &span, live)
    }

    /// The text, the range, the depth and the lowest depth of each line that [`read`] gives.
    fn lines(text: &str) -> Vec<(String, Range<usize>, i32, i32)> {
        let lines = read(text).lines.into_iter();
        lines
            .map(|line| (line.text, line.raw, line.depth, line.low))
            .collect()
    }

    /// A mark inside quotes opens no comment, and a block comment leaves one blank on the line and as
    /// many blanks as it holds bytes in the bare text.
    #[test]
    fn the_reader_keeps_a_string_and_blanks_a_comment() {
        let text = "a \"//\" /* b */ c";
        assert_eq!(read(text).bare, "a \"  \"         c");
        assert_eq!(lines(text), [("a \"//\"   c".to_owned(), 0..16, 0, 0)]);
    }

    /// A line feed, a carriage return and the two together each end a line and a line comment.
    #[test]
    fn the_reader_ends_a_line_at_each_line_end() {
        let text = "x // n\ry\r\nz\n";
        assert_eq!(read(text).bare, "x     \ry\r\nz\n");
        let expected = [("x", 0..1), ("y", 7..8), ("z", 10..11)];
        let expected = expected.map(|(text, raw)| (text.to_owned(), raw, 0, 0));
        assert_eq!(lines(text), expected);
    }

    /// A brace counts outside strings and comments alone: each line has the depth ahead of it and the
    /// lowest inside it.
    #[test]
    fn the_reader_counts_the_braces_of_code() {
        let text = "m { \"}\" // }\n  a {\n  } {\n  }\n}";
        let expected = [
            ("m { \"}\"", 0..7, 0, 0),
            ("  a {", 13..18, 1, 1),
            ("  } {", 19..24, 2, 1),
            ("  }", 25..28, 2, 1),
            ("}", 29..30, 1, 0),
        ];
        let expected = expected.map(|(text, raw, depth, low)| (text.to_owned(), raw, depth, low));
        assert_eq!(lines(text), expected);
    }

    /// A line that a block comment of an earlier line crosses starts behind the mark that closes the
    /// comment, so an edit of the line keeps the mark.
    #[test]
    fn the_reader_starts_a_line_behind_a_crossing_comment() {
        let text = "a /* b\n*/ c";
        let expected = [("a", 0..1), ("  c", 9..11)];
        let expected = expected.map(|(text, raw)| (text.to_owned(), raw, 0, 0));
        assert_eq!(lines(text), expected);
    }

    /// [`alternatives`] reads the names of a `step` of one choice, alone or in braces behind draws,
    /// and for a `step` of another form returns the line where that form begins.
    #[test]
    fn the_alternatives_are_read_from_the_whole_form_of_a_step() {
        let names = |names: &[&'static str]| Ok(names.to_vec());
        let other = |line: usize, text: &str| {
            let form = "`step` has another form than one choice among actions";
            Err(format!("{form}, from its line {line}: {text}"))
        };
        for (step, expected) in [
            (
                "action step = any {a, b(x), nondet k = S.oneOf() c(k), {\n nondet k = S.oneOf()\n d(k)\n },}",
                names(&["a", "b", "c", "d"]),
            ),
            (
                "action step = {\n nondet k = S.oneOf()\n any {a(k), b}\n}",
                names(&["a", "b"]),
            ),
            (
                "action step = /* any {x} */ any {a(\"}\"), b}",
                names(&["a", "b"]),
            ),
            (
                "action step = if (c) x else any {a, b}",
                other(1, "action step = if (c) x else any {a, b}"),
            ),
            (
                "action step = {\n nondet k = S.oneOf()\n if (k > 0) x else any {a, b}\n}",
                other(3, " if (k > 0) x else any {a, b}"),
            ),
            (
                "action step = {\n nondet k = S.chooseSome()\n nondet j = T.oneOf()\n any {a, b}\n}",
                other(2, " nondet k = S.chooseSome()"),
            ),
            (
                "action step = any {a, b}\n  .then(x)",
                other(2, "  .then(x)"),
            ),
            ("action step = {\n any {a, b}\n}\n}", other(3, "}")),
            (
                "action step = any {a,\n if (c) x else b}",
                other(2, " if (c) x else b}"),
            ),
            (
                "action step = any {a, b.then(x)}",
                other(1, "action step = any {a, b.then(x)}"),
            ),
            (
                "action step = any {a, b(x)(y)}",
                other(1, "action step = any {a, b(x)(y)}"),
            ),
            (
                "action step = any {a,\n nondet k = S.chooseSome() b(k)}",
                other(2, " nondet k = S.chooseSome() b(k)}"),
            ),
            ("action step = any {a", other(1, "action step = any {a")),
            (
                "action step = all {a, b}",
                other(1, "action step = all {a, b}"),
            ),
            (
                "action other = any {a, b}",
                other(1, "action other = any {a, b}"),
            ),
        ] {
            assert_eq!(alternatives(step), expected, "{step}");
        }
    }

    /// [`step_line`] refuses a pin that holds `step` and a second declaration of the module, over a
    /// model that holds the two in that order.
    #[test]
    fn a_pin_of_two_declarations_is_refused() {
        let two = format!("{STEP}\n  val other = true");
        let model = stepped(&two);
        assert_eq!(step_line(&model, STEP), Ok(()));
        assert_eq!(step_line(&model, &two), Err(OTHER_CHOICES));
    }

    /// A bracket or a comma inside quotes parts no items, so the step control runs over a `step` whose
    /// items hold them; and a choice that no brace closes has no items.
    #[test]
    fn a_bracket_inside_quotes_parts_no_items() {
        let step = "  action step = any {someReserve(\"}\"), someRelease(\",\")}";
        assert_eq!(alternatives(step), Ok(vec!["someReserve", "someRelease"]));
        assert_eq!(items(&read("any {a(").bare, 5), None);
        refuses_a_grown_step(stepped(step).as_bytes(), step);
    }

    /// Where `step` holds the mark that closes a block comment, the step control leaves out the texts
    /// that need such a comment around `step`, and holds the others.
    #[test]
    fn the_step_control_runs_over_a_step_that_holds_a_closing_mark() {
        let step = "  action step = any {someReserve(\"*/\"), someRelease}";
        refuses_a_grown_step(stepped(step).as_bytes(), step);
    }

    /// Where the lines under a wrapper hold the mark that closes a block comment, the wrapper control
    /// leaves out the texts that need such a comment around them, and holds the others.
    #[test]
    fn the_wrapper_control_runs_over_lines_that_hold_a_closing_mark() {
        let lines = RESERVE.1.replacen("Set(1, 2, 3)", "Set(\"*/\")", 1);
        let span = wrapped_span(model(), RESERVE).expect("premise: the model holds the wrapper");
        let model = placed(model(), &span.1, &lines);
        refuses_a_changed_wrapper(model.as_bytes(), &[(RESERVE.0, &lines)]);
    }

    /// The wrapper control adds its second action ahead of the brace that closes the module: also
    /// where a comment behind the module holds a brace on a line of its own, and where the last
    /// declaration of the module holds a local value and no brace.
    #[test]
    fn the_wrapper_control_adds_its_action_inside_the_module() {
        let commented = format!("{}/*\n}}\n*/\n", model());
        refuses_a_changed_wrapper(commented.as_bytes(), &[RESERVE]);
        let end = read(model())
            .bare
            .rfind('}')
            .expect("premise: the module closes");
        let last = "  val last =\n    val local = true\n    local\n";
        let local = replaced(model(), &(end..end), last);
        refuses_a_changed_wrapper(local.as_bytes(), &[RESERVE]);
    }

    /// The step control appends its second module behind a line feed, so a model that ends in a line
    /// comment with no line end keeps that module outside the comment.
    #[test]
    fn the_step_control_appends_its_module_below_a_last_comment() {
        let model = format!("{}// a last note", model());
        refuses_a_grown_step(model.as_bytes(), STEP);
    }

    /// The draw that the wrapper control changes is the first outside comments and quotes.
    #[test]
    fn the_changed_draw_stands_outside_comments_and_quotes() {
        let lines =
            "    /* K.oneOf() */ val note = \".oneOf()\"\n    nondet n = Set(1, 2, 3).oneOf()";
        let changed = "    /* K.oneOf() */ val note = \".oneOf()\"\n    nondet n = Set(1, 2, 3).exclude(Set()).oneOf()";
        assert_eq!(redrawn(lines).as_deref(), Some(changed));
        assert_eq!(redrawn("    reserve(1)"), None);
    }
}
