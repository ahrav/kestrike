//! The Loom lane's lines: the preemption bounds the module's source states, with the count of
//! sites at each, beside the selection's counts. The module's source is the one file named for
//! the module under its crate's `src`, or the one inline `mod <module> {` block there.

use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

use super::report::{Summary, line, read_text};
use super::suites::count;
use super::values::{members_of, shown};
use crate::json::Value;
use crate::python::{DIGIT, WORD, is_word, isdigit, truthy};
use crate::text::{Text, strip_str, text};
use crate::tools::json_field::document::{Stop, backslashed, join, member, members};

static CONSTANT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!("const PREEMPTION_BOUND: usize = ({}+);", *DIGIT)).expect("the pattern")
});

static BOUND: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(r"preemption_bound = Some\(({}+)\)", *WORD)).expect("the pattern")
});

static FUNCTION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"fn ({}+)\(([^)]*)\)", *WORD)).expect("the pattern"));

/// Every entry under `tree` that `named` takes by its name, read through directories and
/// through no link to one. A directory that is absent, is no directory or refuses its listing
/// by permission adds no entry.
///
/// # Errors
///
/// `entries` refuses a directory under `tree` whose listing fails another way.
fn entries(tree: &Path, named: &dyn Fn(&str) -> bool) -> Result<Vec<PathBuf>, Stop> {
    let mut found = Vec::new();
    let mut pending = vec![tree.to_path_buf()];
    while let Some(directory) = pending.pop() {
        let listing = match fs::read_dir(&directory) {
            Ok(listing) => listing,
            Err(error)
                if matches!(
                    error.kind(),
                    ErrorKind::NotFound | ErrorKind::NotADirectory | ErrorKind::PermissionDenied
                ) =>
            {
                continue;
            }
            Err(error) => {
                return Err(Stop::refused(format!("{}: {error}", directory.display())));
            }
        };
        for entry in listing {
            let entry = entry
                .map_err(|error| Stop::refused(format!("{}: {error}", directory.display())))?;
            if entry.file_name().to_str().is_some_and(named) {
                found.push(entry.path());
            }
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                pending.push(entry.path());
            }
        }
    }
    Ok(found)
}

/// Each inline block of the module `name` in `text`: from a line that holds, behind spaces and
/// tabs alone, `mod <name> {`, to the first later line that opens with the same indent and `}`.
fn blocks<'t>(text: &'t str, name: &str) -> Vec<&'t str> {
    let opening = format!("mod {name} {{\n");
    let mut found = Vec::new();
    let mut at = 0;
    loop {
        let rest = &text[at..];
        let indent = &rest[..rest.len() - rest.trim_start_matches([' ', '\t']).len()];
        let end = rest[indent.len()..]
            .starts_with(opening.as_str())
            .then(|| closed(text, at + indent.len() + opening.len(), indent))
            .flatten();
        let next = match end {
            Some(end) => {
                found.push(&text[at..end]);
                end
            }
            None => at,
        };
        match text[next..].find('\n') {
            Some(feed) => at = next + feed + 1,
            None => return found,
        }
    }
}

/// The end of the first line start at or behind `body` at which `indent` and `}` stand.
fn closed(text: &str, body: usize, indent: &str) -> Option<usize> {
    let closing = format!("{indent}}}");
    let mut line_at = body;
    loop {
        if text[line_at..].starts_with(&closing) {
            return Some(line_at + closing.len());
        }
        line_at += text[line_at..].find('\n')? + 1;
    }
}

/// The argument at `index` of each call of `name` in `source`, a definition `fn <name>(` aside.
/// A call is `name(` behind a character that is neither a word character nor `:`, and its
/// arguments end at the commas of its own nesting and at its closing bracket.
fn arguments(source: &str, name: &str, index: usize) -> Vec<String> {
    let opened = format!("{name}(");
    let mut values = Vec::new();
    let mut from = 0;
    while let Some(found) = source[from..].find(&opened) {
        let start = from + found;
        let end = start + opened.len();
        from = end;
        let before = source[..start].chars().next_back();
        if before.is_some_and(|c| is_word(c) || c == ':') || source[..start].ends_with("fn ") {
            continue;
        }
        let (mut depth, mut piece, mut args) = (1usize, end, Vec::new());
        for (offset, c) in source[end..].char_indices() {
            let at = end + offset;
            match c {
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' => depth -= 1,
                _ => {}
            }
            if (depth == 1 && c == ',') || depth == 0 {
                args.push(strip_str(&source[piece..at]).to_owned());
                piece = at + c.len_utf8();
            }
            if depth == 0 {
                break;
            }
        }
        if let Some(argument) = args.into_iter().nth(index) {
            values.push(argument);
        }
    }
    values
}

/// The count of sites at each preemption bound `source` states: a bound given as digits or as
/// the constant `PREEMPTION_BOUND`, a bound a helper function takes as a parameter, counted at
/// each call of the helper by the argument in the parameter's place, and each `loom::model(`
/// as an unbounded site.
///
/// # Errors
///
/// `bounds` refuses a bound named by a word where no function stands ahead of it or the last
/// function ahead of it has no such parameter.
fn bounds(source: &str) -> Result<BTreeMap<String, usize>, Stop> {
    let constant = CONSTANT.captures(source).map(|found| found[1].to_owned());
    let mut bounds: BTreeMap<String, usize> = BTreeMap::new();
    for found in BOUND.captures_iter(source) {
        let mut value = found[1].to_owned();
        if value == "PREEMPTION_BOUND"
            && let Some(constant) = &constant
        {
            value.clone_from(constant);
        }
        if isdigit(value.chars().map(u32::from)) {
            *bounds.entry(value).or_default() += 1;
            continue;
        }
        let ahead = &source[..found.get(0).expect("the whole match").start()];
        let helper = FUNCTION.captures_iter(ahead).last().ok_or_else(|| {
            Stop::refused(format!("no function stands ahead of the bound {value}"))
        })?;
        let index = helper[2]
            .split(',')
            .position(|parameter| {
                strip_str(parameter.split(':').next().unwrap_or_default()) == value
            })
            .ok_or_else(|| {
                Stop::refused(format!("the function {} takes no {value}", &helper[1]))
            })?;
        for argument in arguments(source, &helper[1], index) {
            *bounds.entry(argument).or_default() += 1;
        }
    }
    let unbounded = source.matches("loom::model(").count();
    if unbounded > 0 {
        bounds.insert("unbounded (loom::model)".to_owned(), unbounded);
    }
    Ok(bounds)
}

/// Prints the Loom module's three lines of bounds, counts and excluded fence controls and the
/// line of its coverage.
///
/// # Errors
///
/// `lines` refuses an inventory that declares no target for the module or whose target stands
/// in another count of crates than one, a module whose source is not exactly one file or
/// inline block, what [`bounds`] refuses, an environment without `LOOM`, and a module name
/// that holds `/` or one of `*?[`.
pub(super) fn lines(
    summary: &Summary<'_>,
    inventory: &Value,
    targets: &Value,
    out: &mut String,
) -> Result<(), Stop> {
    let module = &summary.module;
    let counts = members_of(targets, "the targets")?.get_text(module);
    let declared = member(members(inventory, &["loom"])?, module)?;
    let target = members(declared, &["target"])?;
    let mut crates = Vec::new();
    let ordinary = members(inventory, &["ordinary"])?;
    for (name, held) in members_of(ordinary, "the crates")?.iter() {
        let found = crate::genmc::input::contains(
            members(held, &["targets"])?,
            "a crate's targets",
            target,
            "the module's target",
        )
        .map_err(|error| Stop::refused(error.to_string()))?;
        if found {
            crates.push(name);
        }
    }
    let [name] = crates.as_slice() else {
        return Err(Stop::refused(format!(
            "expected one crate for Loom {}'s target {}, found {}",
            backslashed(module),
            backslashed(&shown(Some(target))),
            crates.len()
        )));
    };
    let module_name = module
        .to_str()
        .filter(|name| !name.contains(['/', '*', '?', '[']))
        .ok_or_else(|| {
            Stop::refused(format!(
                "the module name {} names no source",
                backslashed(module)
            ))
        })?;
    let crate_name = name.to_os().ok_or_else(|| {
        Stop::refused(format!(
            "the crate name {} names no directory",
            backslashed(name)
        ))
    })?;
    let tree = summary.host.top.join("crates").join(crate_name).join("src");
    let file = format!("{module_name}.rs");
    let mut sources = Vec::new();
    for path in entries(&tree, &|name| name == file)? {
        sources.push(read_text(&path)?);
    }
    for path in entries(&tree, &|name| name.ends_with(".rs"))? {
        let text = read_text(&path)?;
        sources.extend(blocks(&text, module_name).into_iter().map(str::to_owned));
    }
    let [source] = sources.as_slice() else {
        return Err(Stop::refused(format!(
            "expected one source for Loom {module_name}, found {}",
            sources.len()
        )));
    };
    let stated: Vec<String> = bounds(source)?
        .into_iter()
        .map(|(bound, count)| format!("{bound} at {count} sites"))
        .collect();
    let fences = members(declared, &["ignored"])?;
    let loom =
        (summary.host.env)("LOOM").ok_or_else(|| Stop::refused("the environment holds no LOOM"))?;
    let loom = Text::from_os(&loom);
    let stated = stated.join(", ");
    line(
        out,
        &text!(
            "- loom ",
            loom,
            ", LOOM_* cleared, preemption bounds: ",
            stated
        ),
    )?;
    let listed = text!(count(counts, "listed")?, " listed, ");
    let executed = text!(count(counts, "executed")?, " executed, ");
    line(
        out,
        &text!(
            "- ",
            listed,
            executed,
            count(counts, "observed_ignored")?,
            " ignored"
        ),
    )?;
    let excluded = if truthy(fences) {
        join(", ", fences, "the fence controls")?
    } else {
        Text::from("none")
    };
    line(out, &text!("- excluded fence controls: ", excluded))?;
    line(out, &Text::from("- covers the shimmed model only"))
}
