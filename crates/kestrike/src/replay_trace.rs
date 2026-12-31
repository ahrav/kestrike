//! What Quint replays share, each part taken by the replays that need it: the loader for the ITF
//! traces that `quint run --mbt` writes, and the check of the model's `step` declaration.
//! [`fixtures!`] builds a replay's table of embedded traces, [`plain`] reads each number of a trace
//! as one integer type, [`opened`] checks a trace's model digest and length ahead of its first
//! state, and [`step_line`] holds a model's text to the choices that its replay drives. Each replay
//! interprets its own model's steps.
//!
//! A trace's number is a single-member `#bigint` object whose text parses as the replay's integer
//! type, or a JSON integer that type represents; [`plain`] refuses every other number as
//! `fixture number`.

use std::collections::BTreeSet;
use std::ops::Range;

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
    let digest: String = Sha256::digest(model)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    if trace["#meta"][family]["model_sha256"] != digest {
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

/// A line of a model's text that holds text outside comments: that text without the blanks at its
/// end, and the range from the line's start in the model's text to the end of that text.
struct Live {
    text: String,
    raw: Range<usize>,
}

/// The lines of `model` that hold text outside comments. The text is read once in order, so a
/// comment mark inside a comment opens and closes nothing. A block comment leaves one blank on the
/// line that closes it.
fn live_lines(model: &str) -> Vec<Live> {
    let mut lines = Vec::new();
    let mut in_block = false;
    let mut start = 0;
    for line in model.split('\n') {
        let mut text = String::new();
        let mut end = 0;
        let mut rest = line;
        loop {
            if in_block {
                let Some((_, behind)) = rest.split_once("*/") else {
                    break;
                };
                text.push(' ');
                rest = behind;
            }
            let marks = rest.find("//").into_iter().chain(rest.find("/*"));
            let mark = marks.min().unwrap_or(rest.len());
            let live = rest[..mark].trim_end();
            if !live.is_empty() {
                end = line.len() - rest.len() + live.len();
            }
            text.push_str(&rest[..mark]);
            in_block = rest[mark..].starts_with("/*");
            if !in_block {
                break;
            }
            rest = &rest[mark + 2..];
        }
        if end > 0 {
            let text = text.trim_end().to_owned();
            let raw = start..start + end;
            lines.push(Live { text, raw });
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

/// The names, words and numbers of `lines` in their order.
fn words(lines: &[Live]) -> Vec<&str> {
    let part = |c: char| !c.is_ascii_alphanumeric() && c != '_';
    let words = lines.iter().flat_map(|line| line.text.split(part));
    words.filter(|word| !word.is_empty()).collect()
}

/// The [`live_lines`] of `model`, and `None` where it holds another count of modules than one.
fn module_lines(model: &str) -> Option<Vec<Live>> {
    let lines = live_lines(model);
    let modules = words(&lines)
        .iter()
        .filter(|word| **word == "module")
        .count();
    (modules == 1).then_some(lines)
}

const OTHER_CHOICES: &str = "the model's step chooses among other actions than the replay drives";

/// `step_line` requires `step`, the declaration of the model's `step` whose choices a replay
/// drives, to stand in the one module of `model` as consecutive whole lines outside comments, with
/// another declaration or the end of the module behind it, and the words `action step` to stand
/// outside comments there alone.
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
    (declared.count() == 1 && ends(&lines.get(end)?.text))
        .then(|| lines[at].raw.start..lines[end - 1].raw.end)
}

/// `wrapped_choice` requires `choice`, the lines that `action` chooses among or calls, to stand in
/// the one module of `model` outside comments as the last lines in the body of `action`, and once in
/// that body. `action` is one that the replay's `step` names. It has to open on a line
/// `action <action> = {`, and the brace that closes it to stand on a line of its own, with another
/// declaration or the end of the module behind it. Between the two stand complete draws alone ahead
/// of `choice`, by [`draws`]. The same lines in another action count for nothing.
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

/// The place in `model` behind the brace that opens `action`, and the range of the lines that
/// [`wrapped_choice`] takes for `choice`.
fn wrapped_span(model: &str, (action, choice): (&str, &str)) -> Option<(usize, Range<usize>)> {
    let lines = module_lines(model)?;
    let opens = format!("action {action} = {{");
    let open = (lines.iter()).position(|line| line.text.trim_start() == opens)?;
    let body = &lines[open + 1..];
    let mut depth = 1;
    let mut closes = |mark: char| {
        depth += i32::from(mark == '{') - i32::from(mark == '}');
        depth == 0
    };
    let close = (body.iter()).position(|line| line.text.chars().any(&mut closes))?;
    let last = close.checked_sub(choice.lines().count())?;
    let whole = body[close].text.trim_start() == "}" && ends(&body.get(close + 1)?.text);
    let drawn = body[..last].iter().all(|line| draws(&line.text));
    let span = || body[last].raw.start..body[close - 1].raw.end;
    (whole && drawn && runs(&body[..close], choice) == [last])
        .then(|| (lines[open].raw.end, span()))
}

/// Whether `line` is one complete draw of an argument, `nondet NAME = EXPRESSION.oneOf()`, with
/// nothing behind it. A condition on that line, or on a line of its own, would stand ahead of what
/// follows the draws, and so would one that parts two draws of one line, whatever blanks part its words:
/// what stands ahead of the first `=` is one name, and what stands behind it draws once. A draw in
/// another layout is none here.
fn draws(line: &str) -> bool {
    let word = |mark: char| mark.is_ascii_alphanumeric() || mark == '_';
    let draw = line.trim_start().strip_prefix("nondet ");
    let draw = draw.and_then(|draw| draw.strip_suffix(".oneOf()")?.split_once(" = "));
    draw.is_some_and(|(name, drawn)| {
        name.chars().all(word) && !(drawn.contains("oneOf") || drawn.contains("nondet"))
    })
}

/// The name of the action that `item` of a choice takes: the item is that name, alone or with its
/// arguments in one pair of brackets behind it. `None` where the item goes on behind that, as by a
/// `.then`, or opens otherwise, and where it holds a quotation mark: a bracket in a text is none of the
/// item's own.
fn taken(item: &str) -> Option<&str> {
    let item = Some(item.trim()).filter(|item| !item.contains('"'))?;
    let (name, arguments) = item.split_at(item.find('(').unwrap_or(item.len()));
    let mut depth = 0;
    let close = arguments.find(|mark: char| {
        depth += i32::from(mark == '(') - i32::from(mark == ')');
        depth == 0
    });
    let whole = close.map_or(0, |close| close + 1) == arguments.len();
    let word = |mark: char| mark.is_alphanumeric() || mark == '_';
    (whole && !name.is_empty() && name.chars().all(word)).then_some(name)
}

/// The places in `text` where the first item of each choice opens, an outer choice's ahead of those
/// inside it.
fn opened_choices(text: &str) -> Vec<usize> {
    let choices = text.match_indices("any {");
    choices.map(|(at, any)| at + any.len()).collect()
}

/// The ranges in `text` of the items of the choice whose first item opens at `from`, and the place
/// of the brace that closes the choice. A comma inside brackets parts no items, and nothing but
/// blanks between a last comma and the brace is no item.
fn items(text: &str, mut from: usize) -> (Vec<Range<usize>>, usize) {
    let mut items = Vec::new();
    let mut depth = 0;
    let first = from;
    for (at, mark) in text.char_indices().skip_while(|(at, _)| *at < first) {
        match mark {
            ',' | '}' if depth == 0 => {
                if !text[from..at].trim().is_empty() {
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

/// The names of the actions that `step` chooses among, by [`taken`]. It returns `None` where one name
/// stands twice, since a step of that name would then stand for two choices, where a choice goes on
/// behind its action, and where `step` holds anything but complete draws, by [`draws`], ahead of its
/// one choice, or anything behind it: under a condition the names would no longer be all that `step`
/// can do.
pub(crate) fn choices(step: &str) -> Option<BTreeSet<&str>> {
    let from = *opened_choices(step).first()?;
    let (items, close) = items(step, from);
    let mut ahead = step[..from].lines();
    let alone = ahead.next().map(str::trim_start) == Some("action step = {")
        && ahead.next_back().map(str::trim_start) == Some("any {")
        && ahead.all(draws)
        && step[close..].split_whitespace().eq(["}", "}"]);
    let names = items.into_iter().map(|item| taken(&step[item]));
    let names = names.collect::<Option<Vec<&str>>>()?;
    let once: BTreeSet<&str> = names.iter().copied().collect();
    (alone && once.len() == names.len()).then_some(once)
}

/// `model` with `live` in the place of the text at `span`.
fn replaced(model: &str, span: &Range<usize>, live: &str) -> String {
    [&model[..span.start], live, &model[span.end..]].concat()
}

/// Each text of `text` that holds `init` as one more item of one of its choices, ahead of the first
/// or behind the last. A `text` with no choice is one call, which then stands beside `init` in one.
fn grown(text: &str) -> Vec<String> {
    let mut texts = Vec::new();
    for from in opened_choices(text) {
        let close = items(text, from).1;
        let ends_in_comma = text[..close].trim_end().ends_with(',');
        let last = if ends_in_comma { "init" } else { ", init" };
        texts.push(replaced(text, &(from..from), "init, "));
        texts.push(replaced(text, &(close..close), last));
    }
    if texts.is_empty() {
        texts.push(format!("    any {{{}, init}}", text.trim()));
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

/// The lines of `text` in one block comment.
fn blocked(text: &str) -> String {
    format!("/*\n{text}\n*/\n")
}

/// `refuses_a_changed_wrapper` is the control of a replay's [`wrapped_choice`]. For each action and
/// its lines in `wrapped` it asserts that `wrapped_choice` refuses these texts of `model`:
///
/// - the lines hold one more item of a choice, or lack one;
/// - a condition stands ahead of them, on a line of its own, behind the last draw or between two
///   draws of one line, whose words blanks part or tabs;
/// - they stand in line comments or in a block comment alone;
/// - they stand twice, or as an inner choice behind which the outer one goes on;
/// - a line goes on behind them between two line comments that name the marks of a block, or behind
///   the action's closing brace;
/// - they stand in another action alone: at the end of the module, behind an action that closes on a
///   line of its body or on the line that opens the other, or in an action of the same name in a
///   module ahead of the model's.
///
/// It asserts that `wrapped_choice` takes the text with a line comment that names the mark of a
/// block ahead of the lines, and the text with another action of the same body. Each stands for
/// `model`, and for `model` below a copy of the lines in line comments and below one in a block
/// comment, so an edit of the first equal text would leave the live lines as they are.
pub(crate) fn refuses_a_changed_wrapper(model: &[u8], wrapped: &[(&str, &str)]) {
    let model = std::str::from_utf8(model).unwrap();
    for &(action, choice) in wrapped {
        let copies = [String::new(), commented(choice), blocked(choice)];
        for model in copies.map(|copy| copy + model) {
            let (opened, span) = wrapped_span(&model, (action, choice))
                .unwrap_or_else(|| panic!("premise: {action} holds {choice}"));
            let with = |live: &str| replaced(&model, &span, live);
            let body = &model[opened..span.end];
            let other = format!("  action otherWrapper = {{{body}");
            let beside = |text: &str| {
                let end = text.rfind("\n}").expect("premise: the module ends") + 1;
                replaced(text, &(end..end), &format!("{other}\n  }}\n"))
            };
            let earlier = format!("module earlier {{\n  action {action} = {{{body}\n  }}\n}}\n");
            let nested = "    any {\n    any {\n    any {\n";
            let nested = format!("{nested}{choice}\n  }}\n}}\n    , init\n    }}");
            let changed = grown(choice).into_iter().chain(lessened(choice));
            let changed = changed.map(|live| ("another choice", with(&live)));
            let condition = "    if (true) init else\n";
            let branch = "    nondet reset = oneOf(Set(true, false)) if (reset) init else nondet other = Set(0).oneOf()\n";
            let tabbed = "    nondet reset=oneOf(Set(true,\tfalse))\tif\t(reset)\tinit\telse\tnondet\tother = Set(0).oneOf()\n";
            let drawn = span.start - 1..span.start;
            for (what, text) in changed.chain([
                ("a condition", with(&format!("{condition}{choice}"))),
                (
                    "a condition behind a draw",
                    replaced(&model, &drawn, condition),
                ),
                (
                    "a condition between two draws",
                    with(&format!("{branch}{choice}")),
                ),
                (
                    "a condition between two draws, parted by tabs",
                    with(&format!("{tabbed}{choice}")),
                ),
                ("line comments", with(&(commented(choice) + "    init"))),
                ("a block", with(&(blocked(choice) + "    init"))),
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
            ]) {
                let checked = wrapped_choice(&text, (action, choice));
                assert_eq!(checked, Err(OTHER_CHOICES), "{action}, {what}");
            }
            for (what, text) in [
                ("a mark in a comment", with(&format!("// /*\n{choice}"))),
                ("another action as well", beside(&model)),
            ] {
                let checked = wrapped_choice(&text, (action, choice));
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
/// - a line goes on behind `step`, also between two line comments that name the marks of a block;
/// - `step` stands whole below another `action step`, or in a second module alone.
///
/// It asserts that `step_line` takes the text that keeps `step` below such a copy, below a
/// declaration whose longer name begins or ends with those words, below a line comment that names
/// the mark of a block, and ahead of a declaration of each kind. Each stands for `step` as `model`
/// holds it and with a comment inside the declaration, in `model` and in `model` below a block
/// comment that holds the declaration, so an edit of the first equal text would leave the live one as
/// it is.
pub(crate) fn refuses_a_grown_step(model: &[u8], step: &str) {
    let model = std::str::from_utf8(model).unwrap();
    assert!(
        model.contains("\n  action init = ") && !step.contains("init"),
        "premise: the model defines `init`, which its step does not choose"
    );
    let copies = [String::new(), commented(step), blocked(step)];
    let noted = step.replacen("action step ", "action step/* its choices */", 1);
    let held = |model: &str| step_span(model, step).expect("premise: the model holds `step`");
    let models = [model.to_owned(), blocked(step) + model];
    for (model, declared) in (models.iter()).flat_map(|model| [(model, step), (model, &*noted)]) {
        let model = replaced(model, &held(model), declared);
        let span = held(&model);
        let checked = |live: &str| step_line(&replaced(&model, &span, live), step);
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
        refused(&declared.replacen("any {", "an/**/y {", 1));
        refused(&format!("  action step = init\n{declared}"));
        refused(&format!("  action /**/step = init\n{declared}"));
        let second = format!("\nmodule second {{\n{declared}\n  val other = true\n}}\n");
        let moved = replaced(&model, &span, "  val other = true") + &second;
        assert_eq!(step_line(&moved, step), Err(OTHER_CHOICES), "{second}");
        for copy in &copies {
            taken(&format!("{copy}{declared}"));
        }
        taken(&format!("  action stepped = init\n{declared}"));
        taken(&format!("  pure val transactionstep = 0\n{declared}"));
        taken(&format!("// /*\n{declared}"));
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
