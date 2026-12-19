use std::cell::RefCell;
use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeSet, HashMap};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::hash::{Hash, Hasher};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::sync::LazyLock;

use regex::Regex;

use crate::classes::{SPACE, compiled};
use crate::control_text::{cfg_formula, cfg_truth, cfg_weigh, module_scopes, spliced};
use crate::json::Value;
use crate::paths::tests::Scratch;
use crate::rust_text::{Lexeme, lexemes};
use crate::selector::command::load_declared;
use crate::selector::other_crate_tests::{TOOL_TEST, WORD_CHECK, checkout_with_tools_lists};
use crate::selector::{
    custom_harnesses, judge_ordinary, parse_listing, runs_custom_harness, serve,
};
use crate::text::Text;

const ARCHES: [&str; 2] = ["x86_64", "aarch64"];

/// The cfg options the workspace lane's test build sets or leaves unset on a 64-bit Linux host of either
/// architecture. The dev profile enables `debug_assertions`; `miri` and `loom` are false; the target is
/// of the Unix family.
const LANE_OPTIONS: [(&str, bool); 6] = [
    ("test", true),
    ("debug_assertions", true),
    ("miri", false),
    ("loom", false),
    ("unix", true),
    ("windows", false),
];

/// Both lane architectures share these key-value `cfg` settings of the target `<arch>-unknown-linux-gnu`.
const LANE_VALUES: [(&str, &[&str]); 7] = [
    ("target_os", &["linux"]),
    ("target_family", &["unix"]),
    ("target_env", &["gnu"]),
    ("target_vendor", &["unknown"]),
    ("target_endian", &["little"]),
    ("target_pointer_width", &["64"]),
    ("target_has_atomic", &["8", "16", "32", "64", "ptr"]),
];

/// `lane_values` adds these architecture-specific values to `LANE_VALUES`.
const LANE_ARCH_VALUES: [(&str, &str, &[&str]); 1] = [("aarch64", "target_has_atomic", &["128"])];

#[derive(Debug, PartialEq, Eq)]
enum Fault {
    Value(String),
    Lookup(String),
}

fn lane_values(name: &str, arch: &str) -> BTreeSet<&'static str> {
    let mut values: BTreeSet<&str> = LANE_VALUES
        .iter()
        .filter(|(held, _)| *held == name)
        .flat_map(|(_, values)| values.iter().copied())
        .collect();
    for (at, held, more) in LANE_ARCH_VALUES {
        if at == arch && held == name {
            values.extend(more.iter().copied());
        }
    }
    values
}

fn cfg_holds(predicate: &str, arch: &str) -> Result<bool, Fault> {
    let formula = cfg_formula(predicate).map_err(|refusal| Fault::Value(refusal.to_string()))?;
    let known = |name: &str, value: Option<&str>| match value {
        None => LANE_OPTIONS
            .iter()
            .find(|(held, _)| *held == name)
            .map(|(_, set)| *set),
        Some(value) if name == "target_arch" => Some(value == arch),
        Some("measure") if name == "feature" => Some(false),
        Some(value) if LANE_VALUES.iter().any(|(held, _)| *held == name) => {
            Some(lane_values(name, arch).contains(value))
        }
        Some(_) => None,
    };
    // A part that decides the predicate decides it, whatever an option with no value adds.
    if let Some(held) = cfg_weigh(&formula, known) {
        return Ok(held);
    }
    cfg_truth(&formula, |name, value| {
        known(name, value).ok_or_else(|| Fault::Value(unvalued(predicate, name)))
    })
}

fn unvalued(predicate: &str, name: &str) -> String {
    format!("cfg({predicate}) names {name}, which the workspace lane's build declares no value for")
}

static CFG_ATTRIBUTE: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"#{SPACE}*!?{SPACE}*\[{SPACE}*cfg{SPACE}*\(")));
static CFG_CALL: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"(?:\A|[^\p{{L}}\p{{N}}_])cfg{SPACE}*\(")));

fn words(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `MASKED_PATH` matches a direct `path` attribute in masked code, where its literal is blank.
static MASKED_PATH: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"#\[{SPACE}*path{SPACE}*={SPACE}*\]")));

/// `attributes_hold` evaluates each `cfg` attribute of `attributes` on a host of `arch`; another
/// attribute that names `target_arch` or applies a `cfg`, as a `cfg_attr` can, is a fault, since its
/// condition falls outside direct `cfg` evaluation. A `cfg` attribute's opening is found on the
/// masked code, where each comment and each literal is blank, and its predicate runs to its
/// closing parenthesis there; the predicate is weighed as written, with each comment blank. The
/// search for another attribute reads each comment and each
/// direct `path` attribute, `#[path = "<file>"]`, as blank, since its literal names a file; the
/// search includes the same text inside another attribute's literal.
fn attributes_hold(attributes: &str, arch: &str) -> Result<bool, Fault> {
    // The masked code keeps byte offsets, so a span of `masked` is the same span of `searched`.
    let masked = crate::rust_text::code(attributes);
    let (live, _) = views(attributes);
    let mut searched = live.clone();
    for found in MASKED_PATH.find_iter(&masked) {
        let blank = crate::rust_text::blank(found.as_str());
        searched.replace_range(found.range(), &blank);
    }
    let (mut held, mut rest, mut at) = (true, String::new(), 0);
    for opened in CFG_ATTRIBUTE.find_iter(&masked) {
        if opened.start() < at {
            continue;
        }
        let bytes = masked.as_bytes();
        let (mut depth, mut end) = (1, opened.end());
        while depth > 0 && end < bytes.len() {
            depth += match bytes[end] {
                b'(' => 1,
                b')' => -1,
                _ => 0,
            };
            end += 1;
        }
        // The predicate ends ahead of the last byte read: its closing parenthesis, or the
        // text's last byte where the parenthesis never closes.
        let close = end.saturating_sub(1).max(opened.end());
        let close = (opened.end()..=close)
            .rev()
            .find(|&at| live.is_char_boundary(at))
            .unwrap_or(opened.end());
        held = cfg_holds(&live[opened.end()..close], arch)? && held;
        rest.push_str(&searched[at..opened.start()]);
        at = end;
    }
    rest.push_str(&searched[at.min(searched.len())..]);
    if rest.contains("target_arch") {
        return Err(Fault::Value(format!(
            "an attribute that is no cfg names target_arch: {}",
            words(attributes)
        )));
    }
    if CFG_CALL.is_match(&rest) {
        return Err(Fault::Value(format!(
            "an attribute that is no cfg applies one: {}",
            words(attributes)
        )));
    }
    Ok(held)
}

fn views(source: &str) -> (String, String) {
    let (mut code, mut masked, mut start) = (String::new(), String::new(), 0);
    for (kind, begin, end) in lexemes(source) {
        let span = &source[begin..end];
        code.push_str(&source[start..begin]);
        masked.push_str(&source[start..begin]);
        if matches!(kind, Lexeme::Comment | Lexeme::Unclosed) {
            code.push_str(&crate::rust_text::blank(span));
            masked.push_str(&crate::rust_text::blank(span));
        } else {
            code.push_str(span);
            let first = span.chars().next().map_or(0, char::len_utf8);
            masked.push_str(&span[..first]);
            masked.push_str(&crate::rust_text::blank(&span[first..]));
        }
        start = end;
    }
    code.push_str(&source[start..]);
    masked.push_str(&source[start..]);
    (code, masked)
}

/// Whether as many `{` as `}` stand ahead of `at` in the masked code. Parentheses and brackets
/// count toward no depth, so an item inside a macro call's parentheses or brackets is outside
/// every block.
fn outside_blocks(masked: &str, at: usize) -> bool {
    masked[..at].matches('{').count() == masked[..at].matches('}').count()
}

/// `closing` returns the offset past the brace that closes the one at `opened`, or `None`.
fn closing(masked: &str, opened: usize) -> Option<usize> {
    let mut depth = 0_i64;
    for (at, c) in masked[opened..].char_indices() {
        depth += match c {
            '{' => 1,
            '}' => -1,
            _ => continue,
        };
        if depth == 0 {
            return Some(opened + at + 1);
        }
    }
    None
}

const ATTRIBUTE: &str = r"#\[(?:[^\[\]]|\[(?:[^\[\]]|\[[^\[\]]*\])*\])*\]";

static MODULE_HEADER: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"(?m)^[ \t]*(?:#\[[^\n]*?\]{SPACE}*)*(?:pub(?:\([^)]*\))?{SPACE}+)?mod{SPACE}+[\p{{L}}\p{{N}}_]+{SPACE}*\{{"
    ))
});
static PATH_ATTRIBUTE: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r##"#\[{SPACE}*path{SPACE}*={SPACE}*(r#*)?"([^"]+)"#*{SPACE}*\]"##
    ))
});
static NEVER_COMPILED: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"#\[{SPACE}*cfg{SPACE}*\({SPACE}*any{SPACE}*\({SPACE}*\){SPACE}*\){SPACE}*\]"
    ))
});
static UNBUILT: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"#\[{SPACE}*cfg{SPACE}*\({SPACE}*(?:any{SPACE}*\({SPACE}*\)|false){SPACE}*\){SPACE}*\]"
    ))
});
static PATH_WORD: LazyLock<Regex> =
    LazyLock::new(|| compiled(r"(?:\A|[^\p{L}\p{N}_])path(?:\z|[^\p{L}\p{N}_])"));
static ITEM: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"(?m)^((?:[ \t]*(?:{ATTRIBUTE}[ \t]*)*\n)*)[ \t]*(?:pub(?:\([^)]*\))?{SPACE}+)?(?:(?:async{SPACE}+)?(fn)|(mod)){SPACE}+((?:r#)?[^\x00-\x2f\x3a-\x40\x5b-\x5e\x60\x7b-\x7f\s\u{{200e}}\u{{200f}}]+)"
    ))
});
static INNER_ATTRIBUTE: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"(?m)^[ \t]*({})",
        ATTRIBUTE.replacen('#', "#!", 1)
    ))
});
static TEST_ATTRIBUTE: LazyLock<Regex> = LazyLock::new(|| compiled(r"(?m)^[ \t]*#\[test\]"));

fn module_spans(text: &str) -> Vec<(usize, usize)> {
    let code = crate::rust_text::code(text);
    MODULE_HEADER
        .find_iter(&code)
        .filter_map(|found| closing(&code, found.end() - 1).map(|end| (found.start(), end)))
        .collect()
}

enum Declared {
    Unreadable,
    Inline(usize, usize, Option<String>),
    File(Option<String>),
}

/// `declarations` returns each declaration of the module `name` that stands directly in `text`,
/// outside every inline module, with the file its direct `#[path = "<file>"]` attribute names. It
/// leaves out a declaration under `#[cfg(any())]`. A declaration is [`Declared::Unreadable`] when
/// its attributes contain the word `path` and no direct `#[path = "<file>"]` matches, or when the
/// matched literal is cooked and contains a backslash: escape decoding changes the path text. A
/// raw literal preserves the path as written.
fn declarations(text: &str, name: &str) -> Vec<Declared> {
    let code = crate::rust_text::code(text);
    let header = compiled(&format!(
        r"(?m)^[ \t]*((?:#\[(?:[^\[\]]|\[[^\[\]]*\])*\]{SPACE}*)*)(?:pub(?:\([^)]*\))?{SPACE}+)?mod{SPACE}+{}{SPACE}*(;|\{{)",
        regex::escape(name)
    ));
    let modules = module_spans(text);
    let mut found = Vec::new();
    for declared in header.captures_iter(&code) {
        let whole = declared.get(0).expect("a match");
        if modules
            .iter()
            .any(|&(opened, closed)| opened < whole.start() && whole.start() < closed)
        {
            continue;
        }
        let span = declared.get(1).expect("the attributes");
        if NEVER_COMPILED.is_match(span.as_str()) {
            continue;
        }
        let attributes = &text[span.start()..span.end()];
        let direct = PATH_ATTRIBUTE.captures_iter(attributes).find(|found| {
            code.as_bytes()[span.start() + found.get(0).expect("a match").start()] == b'#'
        });
        let escaped = direct
            .as_ref()
            .is_some_and(|found| found.get(1).is_none() && found[2].contains('\\'));
        let path = direct.map(|found| found[2].to_owned());
        if escaped || path.is_none() && PATH_WORD.is_match(span.as_str()) {
            found.push(Declared::Unreadable);
            continue;
        }
        if &declared[2] == "{" {
            let opened = whole.end() - 1;
            let Some(&(_, closed)) = modules
                .iter()
                .find(|&&(start, end)| start <= opened && opened < end)
            else {
                continue;
            };
            found.push(Declared::Inline(opened, closed, path));
        } else {
            found.push(Declared::File(path));
        }
    }
    found
}

/// The text of the Rust file at `path`, with the declarations of [`spliced`] where the file
/// includes a module list of the tools crate's build script, or `None` for a path where no file
/// stands. A file that does not read or decode is no absent candidate: the reader fails with its
/// path, so a second declaration of the module is never judged as the only one.
/// `read_rust` panics with `path` and the line number of the first lone `\r`: Rust treats a lone
/// `\r` inside a line comment as part of the comment. Checking the original text catches the lone
/// `\r` in `\r\r\n`, which CRLF normalization would turn into `\r\n`.
fn read_rust(path: &Path) -> Option<String> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            return None;
        }
        Err(error) => panic!("{}: {error}", path.display()),
    };
    if let Some(line) = crate::text::lone_return(&text) {
        let words = crate::text::LONE_RETURN;
        panic!("{}: line {line}: {words}", path.display());
    }
    let text = text
        .strip_prefix('\u{feff}')
        .unwrap_or(&text)
        .replace("\r\n", "\n");
    Some(spliced(text, path).expect("the build script's rule lists the file's modules"))
}

/// `is_regular` follows symbolic links.
///
/// # Panics
///
/// `is_regular` panics with `path` for a failure of the status lookup other than `NotFound` and
/// `NotADirectory`: the failure stops module resolution before the resolver selects another
/// declaration.
fn is_regular(path: &Path) -> bool {
    match fs::metadata(path) {
        Ok(status) => status.is_file(),
        Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            false
        }
        Err(error) => panic!("{}: {error}", path.display()),
    }
}

fn module_texts(
    text: &str,
    directory: &Path,
    names: &[&str],
    file_dir: &Path,
    inline: bool,
) -> Vec<(String, usize)> {
    let Some((first, rest)) = names.split_first() else {
        return vec![(text.to_owned(), 0)];
    };
    let mut found = Vec::new();
    for declared in declarations(text, first) {
        let base = if inline { directory } else { file_dir };
        match declared {
            Declared::Unreadable => found.push((String::new(), 0)),
            Declared::Inline(opened, closed, path) => {
                let child = path.map_or_else(|| directory.join(first), |path| base.join(path));
                found.extend(module_texts(
                    &text[opened + 1..closed - 1],
                    &child,
                    rest,
                    file_dir,
                    true,
                ));
            }
            Declared::File(Some(path)) => {
                let target = base.join(path);
                if let Some(source) = is_regular(&target).then(|| read_rust(&target)).flatten() {
                    let parent = target.parent().expect("a file has a parent").to_path_buf();
                    found.extend(module_texts(&source, &parent, rest, &parent, false));
                }
            }
            Declared::File(None) => {
                let flat = directory.join(format!("{first}.rs"));
                let nested = directory.join(first).join("mod.rs");
                let Some(file) = [flat, nested].into_iter().find(|file| is_regular(file)) else {
                    continue;
                };
                if let Some(source) = read_rust(&file) {
                    let parent = file.parent().expect("a file has a parent").to_path_buf();
                    found.extend(module_texts(
                        &source,
                        &directory.join(first),
                        rest,
                        &parent,
                        false,
                    ));
                }
            }
        }
    }
    if found.is_empty() {
        return vec![(text.to_owned(), names.len())];
    }
    found
}

struct View {
    code: String,
    masked: String,
    inner: Vec<String>,
    items: Vec<Item>,
}

type ScopeKey = (u64, PathBuf, String);

thread_local! {
    /// Each test thread's resolved scopes, keyed by a hash of the crate root's text, its directory and
    /// the module path, since one root's lookups resolve the same path once per test below it.
    static SCOPES: RefCell<HashMap<ScopeKey, Rc<View>>> = RefCell::new(HashMap::new());
}

fn scope_views(root: &str, directory: &Path, names: &[&str]) -> Result<Rc<View>, Fault> {
    let mut hasher = DefaultHasher::new();
    root.hash(&mut hasher);
    let key = (hasher.finish(), directory.to_path_buf(), names.join("::"));
    if let Some(view) = SCOPES.with(|scopes| scopes.borrow().get(&key).cloned()) {
        return Ok(view);
    }
    let view = Rc::new(resolved_scope(root, directory, names)?);
    SCOPES.with(|scopes| scopes.borrow_mut().insert(key, Rc::clone(&view)));
    Ok(view)
}

fn resolved_scope(root: &str, directory: &Path, names: &[&str]) -> Result<View, Fault> {
    let scopes: BTreeSet<String> = module_texts(root, directory, names, directory, false)
        .into_iter()
        .filter(|(_, left)| *left == 0)
        .map(|(text, _)| text)
        .collect();
    if scopes.len() != 1 {
        let shown = Text::from(names.join("::")).repr();
        return Err(Fault::Lookup(format!(
            "the module path {shown} resolves to {} module scopes",
            scopes.len()
        )));
    }
    let (code, masked) = views(scopes.first().expect("one scope"));
    let inner = INNER_ATTRIBUTE
        .captures_iter(&masked)
        .filter(|found| outside_blocks(&masked, found.get(0).expect("a match").start()))
        .map(|found| {
            let span = found.get(1).expect("the attribute");
            code[span.start()..span.end()].to_owned()
        })
        .collect();
    let items = items(&masked);
    Ok(View {
        code,
        masked,
        inner,
        items,
    })
}

struct Item {
    kind: &'static str,
    name: String,
    start: usize,
    attributes: (usize, usize),
}

fn items(masked: &str) -> Vec<Item> {
    ITEM.captures_iter(masked)
        .map(|found| {
            let attributes = found.get(1).expect("the attributes");
            Item {
                kind: if found.get(2).is_some() { "fn" } else { "mod" },
                name: found[4].to_owned(),
                start: found.get(0).expect("a match").start(),
                attributes: (attributes.start(), attributes.end()),
            }
        })
        .collect()
}

static UNBUILT_INNER: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"\A{SPACE}*#!\[{SPACE}*cfg{SPACE}*\({SPACE}*(?:any{SPACE}*\({SPACE}*\)|false){SPACE}*\){SPACE}*\]"
    ))
});

fn declared(view: &View, kind: &str, name: &str) -> Vec<String> {
    if UNBUILT_INNER.is_match(&view.masked) {
        return Vec::new();
    }
    view.items
        .iter()
        .filter(|item| {
            item.kind == kind && item.name == name && outside_blocks(&view.masked, item.start)
        })
        .filter(|item| !UNBUILT.is_match(&view.masked[item.attributes.0..item.attributes.1]))
        .map(|item| view.code[item.attributes.0..item.attributes.1].to_owned())
        .collect()
}

fn all_hold(attributes: &[String], arch: &str) -> Result<bool, Fault> {
    let mut held = true;
    for attribute in attributes {
        held = attributes_hold(attribute, arch)? && held;
    }
    Ok(held)
}

/// `lane_compiles` tells whether the workspace lane's build on `arch` compiles the fn the test ID `test`
/// names from `root` as a `#[test]` fn, or with `module` the module the path names: every `cfg` on the way
/// holds, the inner attributes of each scope and the outer attributes of one declaration of each step.
fn lane_compiles(
    root: &str,
    directory: &Path,
    test: &str,
    arch: &str,
    module: bool,
) -> Result<bool, Fault> {
    let names: Vec<&str> = test.split("::").collect();
    for depth in 0..names.len() + usize::from(module) {
        let view = scope_views(root, directory, &names[..depth])?;
        if !all_hold(&view.inner, arch)? {
            return Ok(false);
        }
        if depth == names.len() {
            break;
        }
        let kind = if module || depth < names.len() - 1 {
            "mod"
        } else {
            "fn"
        };
        let found = declared(&view, kind, names[depth]);
        if found.is_empty() {
            let place = if depth == 0 {
                "the crate root".to_owned()
            } else {
                names[..depth].join("::")
            };
            return Err(Fault::Lookup(format!(
                "{place} declares no {kind} {} for {test}",
                names[depth]
            )));
        }
        let mut any = false;
        for attributes in &found {
            let runs = kind == "mod" || TEST_ATTRIBUTE.is_match(attributes);
            any = (runs && attributes_hold(attributes, arch)?) || any;
        }
        if !any {
            return Ok(false);
        }
    }
    Ok(true)
}

/// `lane_witness` returns the first `#[test]` fn at or below `module`, the module's scope first and then
/// the scopes below it, for which `lane_compiles` returns `Ok(true)`; it skips a scope where
/// `scope_views` returns an error and a test where `lane_compiles` does.
fn lane_witness(root: &str, directory: &Path, module: &str, arch: &str) -> Option<String> {
    let mut pending: Vec<Vec<String>> = vec![module.split("::").map(str::to_owned).collect()];
    let mut at = 0;
    while at < pending.len() {
        let path = pending[at].clone();
        at += 1;
        let names: Vec<&str> = path.iter().map(String::as_str).collect();
        let Ok(view) = scope_views(root, directory, &names) else {
            continue;
        };
        let mut seen: Vec<(&str, String)> = Vec::new();
        for item in items(&view.masked) {
            if !seen
                .iter()
                .any(|(kind, name)| *kind == item.kind && *name == item.name)
            {
                seen.push((item.kind, item.name.clone()));
            }
        }
        for (kind, name) in seen {
            if kind == "mod" {
                let mut below = path.clone();
                below.push(name);
                pending.push(below);
                continue;
            }
            let direct = declared(&view, kind, &name);
            if direct
                .iter()
                .any(|attributes| TEST_ATTRIBUTE.is_match(attributes))
            {
                let test = format!("{}::{name}", path.join("::"));
                if lane_compiles(root, directory, &test, arch, false) == Ok(true) {
                    return Some(test);
                }
            }
        }
    }
    None
}

use super::check::{at, names as listed_names};

/// `lane_listing` returns the runnable names the workspace lane lists on `arch` as far as `required`
/// goes: each required control the build compiles, then each witness `lane_witness` finds for a required
/// module, then for each module declared unbuilt for `arch` that the build still compiles, its witness,
/// each name once.
fn lane_listing(
    root: &str,
    directory: &Path,
    required: &Value,
    arch: &str,
) -> Result<Vec<String>, Fault> {
    let mut names = Vec::new();
    for test in listed_names(required, &["tests"]) {
        if lane_compiles(root, directory, &test, arch, false)? {
            names.push(test);
        }
    }
    for module in listed_names(required, &["modules"]) {
        names.extend(lane_witness(root, directory, &module, arch));
    }
    for module in listed_names(required, &["unbuilt", arch]) {
        if lane_compiles(root, directory, &module, arch, true)? {
            let Some(witness) = lane_witness(root, directory, &module, arch) else {
                return Err(Fault::Value(format!(
                    "the build for {arch} compiles the module {module}, declared unbuilt for it, and the reader finds no test under it"
                )));
            };
            names.push(witness);
        }
    }
    let mut once = Vec::new();
    for name in names {
        if !once.contains(&name) {
            once.push(name);
        }
    }
    Ok(once)
}

fn lane_ignores(
    root: &str,
    directory: &Path,
    ignored: &[String],
    arch: &str,
) -> Result<Vec<String>, Fault> {
    let mut names = Vec::new();
    for name in ignored {
        if lane_compiles(root, directory, name, arch, false)? {
            names.push(name.clone());
        }
    }
    Ok(names)
}

static INCLUDE: LazyLock<Regex> =
    LazyLock::new(|| compiled(r#"(?m)^[ \t]*(?:::)?(?:core::|std::)?include!\("([^"/]+)"\);"#));

/// `attributed` returns true when masked code `before` ends in a balanced outer attribute
/// `#[...]`, allowing line breaks and trailing whitespace. An inner attribute `#![...]` yields
/// false.
fn attributed(before: &str) -> bool {
    let before = before.trim_end();
    let mut open = 0_usize;
    for (at, byte) in before.bytes().enumerate().rev() {
        match byte {
            b']' => open += 1,
            _ if open == 0 => return false,
            b'[' if open == 1 => return before[..at].trim_end().ends_with('#'),
            b'[' => open -= 1,
            _ => {}
        }
    }
    false
}

/// `crate_root` returns the text of `src/lib.rs` with each `INCLUDE` match that names a readable sibling
/// and stands in code spliced to that sibling's text, as [`source_root`] reads that file.
fn crate_root(source: &Path) -> String {
    source_root(source, "lib.rs")
}

/// `source_root` returns the text of the root `file` of `source`, a crate's `src`, with each
/// `INCLUDE` match that names a readable sibling
/// and stands in code spliced to that sibling's text. An include whose literal holds a backslash
/// stays as written and opens no file: Rust decodes the escape, so the written spelling can name
/// another file.
///
/// # Panics
///
/// `source_root` panics with the root's path where an outer attribute stands directly before such
/// an include: Rust applies the attribute to every item of the sibling, and the spliced text
/// carries it on the first item alone.
fn source_root(source: &Path, file: &str) -> String {
    let root = source.join(file);
    let text = read_rust(&root).expect("the target's root reads");
    let code = crate::rust_text::code(&text);
    let mut spliced = String::new();
    let mut kept = 0;
    for found in INCLUDE.captures_iter(&text) {
        let whole = found.get(0).expect("a match");
        if code.as_bytes()[whole.end() - 1] != b';' || found[1].contains('\\') {
            continue;
        }
        let Some(sibling) = read_rust(&source.join(&found[1])) else {
            continue;
        };
        assert!(
            !attributed(&code[..whole.start()]),
            "{}: an outer attribute on the include of a sibling file applies to every item of \
             the file, which the reader cannot restate",
            root.display()
        );
        spliced.push_str(&text[kept..whole.start()]);
        spliced.push_str(&sibling);
        kept = whole.end();
    }
    spliced.push_str(&text[kept..]);
    spliced
}

fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

static TREE_TARGET: LazyLock<Regex> =
    LazyLock::new(|| compiled(r#"(?m)^name = "(\w+)"\npath = "src/\w+\.rs"$"#));

struct Root {
    krate: String,
    target: String,
    text: String,
    directory: PathBuf,
    header: String,
}

/// `libtest_roots` returns each ordinary target that requires witnesses and runs libtest: the crate's
/// library, read from the library's root, a `[[test]]` target whose root is a file of the
/// library's sources, read from that file, or the integration test `tests/<target>.rs`. It reads the checkout alone and
/// roots a target by its name and the manifest's `name` and `path` lines, with no read of the
/// target's own table: a library is `src/lib.rs`, a name beside a path of `src` reads the file
/// of its own name there, `src/<name>.rs`, and any other name is `tests/<name>.rs`.
/// [`each_root_of_this_reader_is_the_listing_reader_s_for_the_checkout`] holds each root it
/// gives, for the checkout's inventory and for that inventory with a required list on each
/// tools target, to the one the verifier's listing reader takes from the manifest read.
fn libtest_roots(declared: &Value) -> Vec<Root> {
    let mut roots = Vec::new();
    let Some(Value::Object(crates)) = at(declared, &["ordinary"]) else {
        panic!("the inventory holds its ordinary crates");
    };
    for (krate, entry) in crates.iter() {
        let krate = krate.to_str().expect("UTF-8").to_owned();
        let custom =
            custom_harnesses(&top(), &Text::from(krate.as_str())).expect("the manifest reads");
        let package = top().join("crates").join(&krate);
        let manifest = fs::read_to_string(package.join("Cargo.toml")).expect("the manifest reads");
        let trees: Vec<String> = TREE_TARGET
            .captures_iter(&manifest)
            .map(|found| found[1].to_owned())
            .collect();
        let Some(Value::Object(required)) = at(entry, &["required"]) else {
            continue;
        };
        for (target, _) in required.iter() {
            let target = target.to_str().expect("UTF-8").to_owned();
            if runs_custom_harness(&custom, &Text::from(target.as_str())) {
                continue;
            }
            let root = if target == krate.replace('-', "_") || trees.contains(&target) {
                let (file, source) = if target == krate.replace('-', "_") {
                    ("lib.rs".to_owned(), "unittests src/lib.rs".to_owned())
                } else {
                    (format!("{target}.rs"), format!("src/{target}.rs"))
                };
                (
                    source_root(&package.join("src"), &file),
                    package.join("src"),
                    source,
                )
            } else {
                let path = package.join("tests").join(format!("{target}.rs"));
                (
                    read_rust(&path).expect("the target's root reads"),
                    package.join("tests"),
                    format!("tests/{target}.rs"),
                )
            };
            let header = format!(
                "     Running {} (target/debug/deps/{target}-0123abcd)",
                root.2
            );
            roots.push(Root {
                krate: krate.clone(),
                target,
                text: root.0,
                directory: root.1,
                header,
            });
        }
    }
    roots
}

fn listing(names: &[String], header: &str) -> String {
    let mut text = format!("{header}\n");
    text.extend(names.iter().map(|name| format!("{name}: test\n")));
    let plural = if names.len() == 1 { "" } else { "s" };
    text.push_str(&format!("\n{} test{plural}, 0 benchmarks\n", names.len()));
    text
}

fn judged(
    scratch: &Scratch,
    root: &Root,
    names: &[String],
    ignored: &[String],
    arch: Option<&str>,
) -> (u8, Value) {
    let (list, ignores) = (scratch.0.join("list.txt"), scratch.0.join("ignored.txt"));
    let all: Vec<String> = names.iter().chain(ignored).cloned().collect();
    fs::write(&list, listing(&all, &root.header)).expect("the listing is written");
    fs::write(&ignores, listing(ignored, &root.header)).expect("the listing is written");
    let mut args: Vec<OsString> = [
        "listing",
        "--cfg",
        "ordinary",
        "--crate",
        &root.krate,
        "--target",
        &root.target,
    ]
    .map(OsString::from)
    .to_vec();
    if let Some(arch) = arch {
        args.extend([OsString::from("--arch"), OsString::from(arch)]);
    }
    args.extend([
        OsString::from("--list"),
        list.into_os_string(),
        OsString::from("--ignored"),
        ignores.into_os_string(),
    ]);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = serve(&top(), &args, &mut out, &mut err);
    let report = crate::json::parse(String::from_utf8(out).expect("UTF-8").trim_end())
        .expect("the report is JSON");
    (code, report)
}

fn reason(report: &Value) -> String {
    match at(report, &["reason"]) {
        Some(Value::String(reason)) => reason.to_string(),
        _ => String::new(),
    }
}

#[test]
fn each_lane_architecture_lists_every_required_control() {
    let (declared, _) = load_declared(&top()).expect("the checkout's inventory loads");
    let scratch = Scratch::new("selector-lane-build");
    for arch in ARCHES {
        for root in libtest_roots(&declared) {
            let entry = at(&declared, &["ordinary", &root.krate]).expect("the crate");
            let required = at(entry, &["required", &root.target]).expect("the witnesses");
            let ignored = listed_names(entry, &["ignored", &root.target]);
            let names = lane_listing(&root.text, &root.directory, required, arch)
                .expect("the listing reads");
            let ignores = lane_ignores(&root.text, &root.directory, &ignored, arch)
                .expect("the ignores read");
            let (code, report) = judged(&scratch, &root, &names, &ignores, Some(arch));
            assert_eq!(
                code,
                0,
                "a listing of {} on {arch}: {}",
                root.target,
                reason(&report)
            );
            let controls = listed_names(required, &["tests"]);
            let unbuilt = listed_names(required, &["unbuilt", arch]);
            let active: Vec<&String> = controls
                .iter()
                .filter(|control| {
                    !unbuilt
                        .iter()
                        .any(|module| control.starts_with(&format!("{module}::")))
                })
                .collect();
            for control in &active {
                assert!(
                    names.contains(control),
                    "a listing of {} on {arch} omits the required control {control}",
                    root.target
                );
            }
            if let Some(control) = active.first() {
                let renamed: Vec<String> = names
                    .iter()
                    .map(|name| {
                        if name == *control {
                            format!("{name}_renamed")
                        } else {
                            name.clone()
                        }
                    })
                    .collect();
                let (code, report) = judged(&scratch, &root, &renamed, &ignores, Some(arch));
                let wanted = format!("{} omits required controls ['{control}']", root.target);
                assert_eq!((code, reason(&report)), (1, wanted));
            }
            if at(required, &["unbuilt", arch]).is_none() {
                let (code, report) = judged(&scratch, &root, &names, &ignores, None);
                assert_eq!(
                    code,
                    0,
                    "a lane's listing of {} on {arch}: {}",
                    root.target,
                    reason(&report)
                );
            }
        }
    }
}

/// This file's reader roots a target by its name, and the verifier's listing reader by the
/// manifest read. For each required libtest target of the checkout, and of the checkout with a
/// required list on each tools target, the two give the same crate and target in the same
/// order, the same root text, the same module directory and the same `Running` header, so a
/// target the two would root apart fails here.
#[test]
fn each_root_of_this_reader_is_the_listing_reader_s_for_the_checkout() {
    let (committed, _) = load_declared(&top()).expect("the checkout's inventory loads");
    let (listed, _) = checkout_with_tools_lists();
    for (declared, tools) in [(committed, false), (listed, true)] {
        let ours = libtest_roots(&declared);
        let theirs = crate::verify_receipts::libtest_roots(&top(), &declared)
            .expect("the listing reader roots each target");
        let named = |roots: &mut dyn Iterator<Item = (&String, &String)>| -> Vec<String> {
            roots
                .map(|(krate, target)| format!("{krate}/{target}"))
                .collect()
        };
        let places = named(&mut ours.iter().map(|root| (&root.krate, &root.target)));
        assert_eq!(
            places,
            named(&mut theirs.iter().map(|(krate, target, _)| (krate, target)))
        );
        assert!(!places.is_empty());
        for target in ["kestrike-tools/kestrike_tools", "kestrike-tools/tools"] {
            assert!(
                !tools || places.iter().any(|place| place == target),
                "{target}"
            );
        }
        for (root, (_, _, listed)) in ours.iter().zip(&theirs) {
            let place = format!("{}/{}", root.krate, root.target);
            assert_eq!(root.directory, listed.directory(), "{place}");
            assert_eq!(root.text, listed.text(), "{place}");
            let (all, _) = listed.listings(&[], &[]);
            assert_eq!(all.lines().next(), Some(root.header.as_str()), "{place}");
        }
    }
}

/// The build script wrote its two module lists for this build of the package. This file's reader
/// reads the file that includes each list with a declaration of each of the list's modules in the
/// include's place, in the list's order: the script names a module's root from the package's place
/// and the reader names the same file from the including file's directory. So the tool modules and
/// the cases the reader resolves are the build's own.
#[test]
fn the_reader_s_tool_and_case_modules_are_the_build_s_own_lists() {
    let package = Path::new(env!("CARGO_MANIFEST_DIR"));
    for (file, wrote) in [
        (
            "src/tools/mod.rs",
            include_str!(concat!(env!("OUT_DIR"), "/tools.rs")),
        ),
        (
            "tests/tools.rs",
            include_str!(concat!(env!("OUT_DIR"), "/cases.rs")),
        ),
    ] {
        // The script's first line asserts the package's place and its last is no declaration.
        let lines: Vec<&str> = wrote.lines().collect();
        let declared = &lines[1..lines.len() - 1];
        assert!(declared.len() >= 4, "{file}");
        let read = read_rust(&package.join(file)).expect("the including file reads");
        let directory = Path::new(file).parent().and_then(Path::to_str);
        let directory = directory.expect("the including file stands in a directory");
        let mut expected = String::new();
        for pair in declared.chunks(2) {
            let [path, module] = pair else {
                panic!("{file}: a path line stands with a module line");
            };
            let name = module.trim_start_matches("pub ").strip_prefix("mod ");
            let id = name.and_then(|name| name.strip_suffix(';')).expect(file);
            let roots = [format!("{id}.rs"), format!("{id}/mod.rs")];
            let script_names = |root: &&String| path.ends_with(&format!("/{directory}/{root}\"]"));
            let root = roots.iter().find(script_names).expect(path);
            expected.push_str(&format!("#[path = \"{root}\"]\n{module}\n"));
        }
        assert!(read.contains(expected.trim_end()), "{file}");
        // The read declares the build's modules beside the including file's own and no other.
        let modules = |text: &str| {
            let declares = |line: &&str| line.starts_with("mod ") || line.starts_with("pub mod ");
            text.lines().filter(declares).count()
        };
        let own = fs::read_to_string(package.join(file)).expect("the including file");
        assert_eq!(modules(&read), modules(wrote) + modules(&own), "{file}");
    }
}

/// With a required list on the tools crate's library and on its test executable `tools`, this
/// file's reader resolves each target's modules by the build script's rule and compiles its listing
/// on both lane architectures: the required tests, a witness of each required module and each test
/// the registry ignores for the target. The judge credits each listing under the inventory that
/// requires them, and refuses one that lacks its target's control.
#[test]
fn each_lane_architecture_lists_the_controls_of_a_required_list_on_each_tools_target() {
    let (declared, _) = checkout_with_tools_lists();
    let roots: Vec<Root> = libtest_roots(&declared)
        .into_iter()
        .filter(|root| root.krate == "kestrike-tools")
        .collect();
    let targets: Vec<&str> = roots.iter().map(|root| root.target.as_str()).collect();
    assert_eq!(targets, ["kestrike_tools", "tools"]);
    let entry = at(&declared, &["ordinary", "kestrike-tools"]).expect("the crate");
    for arch in ARCHES {
        for (root, control) in roots.iter().zip([TOOL_TEST, WORD_CHECK]) {
            let required = at(entry, &["required", &root.target]).expect("the witnesses");
            let ignored = listed_names(entry, &["ignored", &root.target]);
            let names = lane_listing(&root.text, &root.directory, required, arch)
                .expect("the listing reads");
            let ignores = lane_ignores(&root.text, &root.directory, &ignored, arch)
                .expect("the ignores read");
            assert!(names.contains(&control.to_owned()), "{names:?}");
            let judged = |names: &[String]| {
                let all: Vec<String> = names.iter().chain(&ignores).cloned().collect();
                let text = |names: &[String]| Text::from(listing(names, &root.header));
                let list = parse_listing(&text(&all), "--list").expect("the listing parses");
                let ignored = parse_listing(&text(&ignores), "--ignored").expect("it parses");
                let (crates, targets) = (
                    [Text::from(root.krate.as_str())],
                    [Text::from(root.target.as_str())],
                );
                judge_ordinary(
                    &declared,
                    &crates,
                    &targets,
                    &list,
                    &ignored,
                    None,
                    Some(arch),
                )
                .map(|_| ())
                .map_err(|reported| reported.error.to_string())
            };
            assert_eq!(judged(&names), Ok(()), "{} on {arch}", root.target);
            let renamed: Vec<String> = names
                .iter()
                .map(|name| {
                    if name == control {
                        format!("{name}_renamed")
                    } else {
                        name.clone()
                    }
                })
                .collect();
            let wanted = format!("{} omits required controls ['{control}']", root.target);
            assert_eq!(judged(&renamed), Err(wanted));
        }
    }
}

/// One judgment over the listings of both tools-crate targets holds each control to its own
/// target. The listings as this file's reader compiles them are credited. With the control of the
/// test executable `tools` moved under the library's header, where every other listed test stays,
/// the judge still reports the control missing for `tools`: a control listed under another target
/// counts for none.
#[test]
fn a_control_listed_under_the_other_tools_target_is_missing_from_its_own() {
    let (declared, _) = checkout_with_tools_lists();
    let roots: Vec<Root> = libtest_roots(&declared)
        .into_iter()
        .filter(|root| root.krate == "kestrike-tools")
        .collect();
    let entry = at(&declared, &["ordinary", "kestrike-tools"]).expect("the crate");
    let tools = [Text::from("kestrike-tools")];
    let targets: Vec<Text> = roots
        .iter()
        .map(|root| Text::from(root.target.as_str()))
        .collect();
    for arch in ARCHES {
        let mut sections = Vec::new();
        for root in &roots {
            let required = at(entry, &["required", &root.target]).expect("the witnesses");
            let ignored = listed_names(entry, &["ignored", &root.target]);
            let names = lane_listing(&root.text, &root.directory, required, arch)
                .expect("the listing reads");
            let ignores = lane_ignores(&root.text, &root.directory, &ignored, arch)
                .expect("the ignores read");
            sections.push((root, names, ignores));
        }
        let judged = |sections: &[(&Root, Vec<String>, Vec<String>)]| {
            let (mut all, mut ignored) = (String::new(), String::new());
            for (root, names, ignores) in sections {
                let listed: Vec<String> = names.iter().chain(ignores).cloned().collect();
                all.push_str(&listing(&listed, &root.header));
                ignored.push_str(&listing(ignores, &root.header));
            }
            let list = parse_listing(&Text::from(all), "--list").expect("the listing parses");
            let ignored = parse_listing(&Text::from(ignored), "--ignored").expect("it parses");
            judge_ordinary(
                &declared,
                &tools,
                &targets,
                &list,
                &ignored,
                None,
                Some(arch),
            )
            .map(|_| ())
            .map_err(|reported| reported.error.to_string())
        };
        assert_eq!(judged(&sections), Ok(()), "{arch}");
        let [library, cases] = &mut sections[..] else {
            panic!("the tools crate requires tests of two targets");
        };
        assert_eq!(
            (&*library.0.target, &*cases.0.target),
            ("kestrike_tools", "tools")
        );
        let before = cases.1.len();
        cases.1.retain(|name| name != WORD_CHECK);
        assert_eq!(cases.1.len() + 1, before, "{arch}");
        assert!(
            cases
                .1
                .iter()
                .any(|name| name.starts_with("readiness_words::"))
        );
        library.1.push(WORD_CHECK.to_owned());
        let wanted = format!("tools omits required controls ['{WORD_CHECK}']");
        assert_eq!(judged(&sections), Err(wanted), "{arch}");
    }
}

/// A module declared twice, by a file that reads and by a file that holds bytes outside UTF-8:
/// the reader fails with the second file's path and gives no answer from the first alone.
#[test]
#[should_panic(expected = "unread.rs")]
fn a_module_file_that_does_not_decode_fails_the_reader_and_is_no_absent_candidate() {
    let scratch = Scratch::new("selector-lane-unread");
    let root = "#[path = \"read.rs\"]\nmod twin;\n#[path = \"unread.rs\"]\nmod twin;\n";
    write_all(&scratch, &[("read.rs", "#[test]\nfn held() {}\n")]);
    fs::write(scratch.0.join("unread.rs"), [0xff, 0xfe]).expect("the file is written");
    let _ = lane_compiles(root, &scratch.0, "twin::held", "x86_64", false);
}

/// A status lookup failure on either `twin` declaration aborts lookup of `twin::held`.
#[test]
#[should_panic(expected = "looped.rs")]
fn a_module_file_whose_status_lookup_fails_stops_the_reader_and_is_no_absent_candidate() {
    let scratch = Scratch::new("selector-lane-looped");
    let root = "#[path = \"read.rs\"]\nmod twin;\n#[path = \"looped.rs\"]\nmod twin;\n";
    write_all(&scratch, &[("read.rs", "#[test]\nfn held() {}\n")]);
    let link = scratch.0.join("looped.rs");
    std::os::unix::fs::symlink("looped.rs", link).expect("the link is made");
    let _ = lane_compiles(root, &scratch.0, "twin::held", "x86_64", false);
}

/// A status lookup failure on `flat.rs` aborts lookup of `flat::held` before the reader checks
/// `flat/mod.rs`.
#[test]
#[should_panic(expected = "flat.rs")]
fn a_flat_module_file_whose_status_lookup_fails_stops_the_reader_ahead_of_the_nested_file() {
    let scratch = Scratch::new("selector-lane-flat");
    write_all(&scratch, &[("flat/mod.rs", "#[test]\nfn held() {}\n")]);
    let link = scratch.0.join("flat.rs");
    std::os::unix::fs::symlink("flat.rs", link).expect("the link is made");
    let _ = lane_compiles("mod flat;\n", &scratch.0, "flat::held", "x86_64", false);
}

/// The reader reports `returned.rs: line 2` for the lone `\r` between `// a note` and `#[test]`.
#[test]
#[should_panic(expected = "returned.rs: line 2: a carriage return with no line feed behind it")]
fn a_module_file_with_a_lone_carriage_return_fails_the_reader() {
    let scratch = Scratch::new("selector-lane-returned");
    let text = "fn helper() {}\r\n// a note\r#[test]\nfn held() {}\n";
    write_all(&scratch, &[("returned.rs", text)]);
    let _ = lane_compiles(
        "mod returned;\n",
        &scratch.0,
        "returned::held",
        "x86_64",
        false,
    );
}

/// Escape decoding changes the path text of a cooked `path` literal, so the reader gives `cooked`
/// an empty scope. The raw literal preserves the path as written, and `raw::held` reads.
#[test]
fn a_cooked_path_literal_with_a_backslash_is_unreadable_and_a_raw_one_reads_as_written() {
    let scratch = Scratch::new("selector-lane-escaped");
    write_all(&scratch, &[("pla\\u{69}n.rs", "#[test]\nfn held() {}\n")]);
    let root = concat!(
        "#[path = \"pla\\u{69}n.rs\"]\nmod cooked;\n",
        "#[path = r\"pla\\u{69}n.rs\"]\nmod raw;\n",
    );
    assert_eq!(on_both(root, &scratch.0, "raw::held", false), (true, true));
    let cooked = lane_compiles(root, &scratch.0, "cooked::held", "x86_64", false);
    let wanted = "cooked declares no fn held for cooked::held";
    assert_eq!(cooked, Err(Fault::Lookup(wanted.to_owned())));
}

/// `#[cfg(any())]` disables the entire `include!` invocation. `crate_root` panics with the root's
/// path, since the spliced text would leave `second` outside the attribute.
#[test]
#[should_panic(expected = "guarded/lib.rs: an outer attribute on the include of a sibling file")]
fn an_outer_attribute_on_the_include_of_a_readable_sibling_fails_the_reader() {
    let scratch = Scratch::new("selector-lane-include");
    let body = "#[test]\nfn first() {}\n#[test]\nfn second() {}\n";
    let plain = concat!(
        "#![allow(dead_code)]\n// #[cfg(any())]\ninclude!(\"body.rs\");\n",
        "#[cfg(any())]\ninclude!(\"absent.rs\");\n",
    );
    let guarded = "#[cfg(\n    any()\n)]\n// the tests\ninclude!(\"body.rs\");\n";
    write_all(
        &scratch,
        &[
            ("plain/lib.rs", plain),
            ("plain/body.rs", body),
            ("guarded/lib.rs", guarded),
            ("guarded/body.rs", body),
        ],
    );
    let source = scratch.0.join("plain");
    let root = crate_root(&source);
    assert!(root.ends_with("#[cfg(any())]\ninclude!(\"absent.rs\");\n"));
    assert_eq!(on_both(&root, &source, "second", false), (true, true));
    let source = scratch.0.join("guarded");
    let root = crate_root(&source);
    assert_eq!(on_both(&root, &source, "second", false), (false, false));
}

/// Rust decodes the escapes of a cooked string literal, so `include!("a\x2ers")` includes
/// `a.rs`. `crate_root` opens no file for a literal that holds a backslash: the include stays
/// as written beside a file whose name is the written spelling, and the plain include is spliced.
#[test]
fn an_include_whose_literal_holds_a_backslash_stays_as_written() {
    let scratch = Scratch::new("selector-lane-include-escaped");
    write_all(
        &scratch,
        &[
            (
                "lib.rs",
                "include!(\"a\\x2ers\");\ninclude!(\"plain.rs\");\n",
            ),
            ("a.rs", "#[test]\nfn real() {}\n"),
            ("a\\x2ers", "#[test]\nfn decoy() {}\n"),
            ("plain.rs", "#[test]\nfn held() {}\n"),
        ],
    );
    let root = crate_root(&scratch.0);
    assert_eq!(root, "include!(\"a\\x2ers\");\n#[test]\nfn held() {}\n\n");
    assert_eq!(on_both(&root, &scratch.0, "held", false), (true, true));
    let decoy = lane_compiles(&root, &scratch.0, "decoy", "x86_64", false);
    assert!(matches!(decoy, Err(Fault::Lookup(_))), "{decoy:?}");
}

/// A tools package below a directory whose name holds a quote, a backslash, a combining mark
/// and the word `target_arch`: this file's reader resolves a tool's test from the library's root
/// and a case's test from the root of `tools` on both architectures. The declarations it reads
/// name each module from the including file's directory, so no part of the checkout's place
/// reaches a path attribute, where it would need an escape or read as an architecture's cfg.
/// The reader lists `holds` on both architectures when a tool or case module's `path` literal
/// contains `target_arch`. In the case module it refuses a `cfg_attr` whose condition tests
/// `target_arch`.
#[test]
fn a_tools_package_reads_on_both_architectures_wherever_its_checkout_stands() {
    let scratch = Scratch::new("selector-lane-placed");
    let top = scratch.0.join("a\"b\\c\u{301} target_arch");
    let include = |file: &str| format!("include!(concat!(env!(\"OUT_DIR\"), \"/{file}\"));\n");
    let (tools, cases) = (include("tools.rs"), include("cases.rs"));
    let package = top.join("crates/kestrike-tools");
    let named_cases = concat!(
        "#[test]\nfn holds() {}\n",
        "#[cfg_attr(target_arch = \"aarch64\", ignore)]\n#[test]\nfn ignored_on_one() {}\n",
    );
    for (name, text) in [
        ("src/lib.rs", "pub mod tools;\n"),
        ("src/tools/mod.rs", tools.as_str()),
        ("src/tools/beta/mod.rs", "#[cfg(test)]\nmod tests;\n"),
        ("src/tools/beta/tests.rs", "#[test]\nfn holds() {}\n"),
        ("src/tools/target_arch_probe.rs", "#[test]\nfn holds() {}\n"),
        (
            "src/tools/target_arch_kit/mod.rs",
            "#[test]\nfn holds() {}\n",
        ),
        ("tests/tools.rs", cases.as_str()),
        ("tests/grouped/mod.rs", "mod inner;\n"),
        ("tests/grouped/inner.rs", "#[test]\nfn holds() {}\n"),
        ("tests/target_arch_cases.rs", named_cases),
    ] {
        let path = package.join(name);
        fs::create_dir_all(path.parent().expect("a parent")).expect("the directory is made");
        fs::write(path, text).expect("the file is written");
    }
    let source = package.join("src");
    let library = crate_root(&source);
    let tool = "tools::beta::tests::holds";
    assert_eq!(on_both(&library, &source, tool, false), (true, true));
    let directory = package.join("tests");
    let root = read_rust(&directory.join("tools.rs")).expect("the root reads");
    let case = "grouped::inner::holds";
    assert_eq!(on_both(&root, &directory, case, false), (true, true));
    let listed = |text: &str, directory: &Path, module: &str, arch| {
        let test = format!("{module}::holds");
        let declared = required(&[module], &[test.as_str()], &[]);
        let names = lane_listing(text, directory, &declared, arch);
        assert_eq!(names, Ok(vec![test]), "{module} on {arch}");
    };
    for arch in ARCHES {
        listed(&library, &source, "tools::target_arch_probe", arch);
        listed(&library, &source, "tools::target_arch_kit", arch);
        listed(&root, &directory, "target_arch_cases", arch);
        let ignored = "target_arch_cases::ignored_on_one";
        let refused = lane_compiles(&root, &directory, ignored, arch, false);
        let Err(Fault::Value(words)) = refused else {
            panic!("{ignored} on {arch}: {refused:?}");
        };
        let wanted = "an attribute that is no cfg names target_arch: #[cfg_attr(";
        assert!(words.starts_with(wanted), "{words}");
    }
}

/// `attributes_hold` treats `target_arch` and `cfg(` in a direct `path` literal as filename text
/// and evaluates an adjacent `cfg`. It refuses the same text inside another attribute's literal,
/// a `cfg_attr` whose `path` literal holds `target_arch`, and a `cfg_attr` whose condition tests
/// `target_arch` when a `path` attribute appears beside it.
#[test]
fn a_direct_path_attribute_whose_file_name_holds_target_arch_weighs_nothing() {
    for (text, expected) in [
        ("#[path = \"target_arch_cases.rs\"]\n", (true, true)),
        (
            "#[cfg(test)]\n#[path = \"target_arch_cases.rs\"]\n",
            (true, true),
        ),
        (
            "#[path = \"target_arch_cases.rs\"]\n#[cfg(target_arch = \"x86_64\")]\n",
            (true, false),
        ),
        ("#[ path\n = r#\"cfg(any()).rs\"# ]", (true, true)),
        ("#[path = \"#[cfg(any())].rs\"]\n", (true, true)),
        (
            "#[path = \"#[cfg(any())].rs\"]\n#[cfg(target_arch = \"x86_64\")]\n",
            (true, false),
        ),
        (
            "#[cfg(any(test, target_os = \"#[cfg(test)\"))] precfg()",
            (true, true),
        ),
        ("#[cfg(all(test, /* a note ) */ unix))]\n", (true, true)),
        ("#[cfg(not(target_os = \")\"))]\n#[test]\n", (true, true)),
        ("# [ cfg ( not ( test ) ) ]\n#[test]\n", (false, false)),
    ] {
        let held = (
            attributes_hold(text, "x86_64"),
            attributes_hold(text, "aarch64"),
        );
        assert_eq!(held, (Ok(expected.0), Ok(expected.1)), "{text}");
    }
    let names = "an attribute that is no cfg names target_arch: ";
    let applies = "an attribute that is no cfg applies one: ";
    for (text, reason) in [
        ("#[doc = \"#[path = \\\"target_arch.rs\\\"]\"]", names),
        ("#[cfg_attr(test, path = \"target_arch.rs\")]", names),
        ("#[doc = \"#[path = \\\"cfg(test).rs\\\"]\"]", applies),
        (
            "#[path = \"target_arch_cases.rs\"]\n#[cfg_attr(target_arch = \"aarch64\", ignore)]",
            names,
        ),
    ] {
        for arch in ARCHES {
            let wanted = Fault::Value(format!("{reason}{}", words(text)));
            assert_eq!(attributes_hold(text, arch), Err(wanted), "{text}");
        }
    }
}

fn write_all(scratch: &Scratch, files: &[(&str, &str)]) {
    for (name, text) in files {
        let path = scratch.0.join(name);
        fs::create_dir_all(path.parent().expect("a parent")).expect("the directory is made");
        fs::write(path, text).expect("the file is written");
    }
}

fn on_both(root: &str, directory: &Path, test: &str, module: bool) -> (bool, bool) {
    let at = |arch| {
        lane_compiles(root, directory, test, arch, module)
            .unwrap_or_else(|fault| panic!("{test}: {fault:?}"))
    };
    (at("x86_64"), at("aarch64"))
}

const CFG_ROOT: &str = concat!(
    "#[cfg(all(test, target_os = \"linux\", any(miri, not(target_arch = \"aarch64\"))))]\nmod scripted;\n",
    "mod inner;\n",
    "#[cfg(all(test, target_arch = \"x86_64\"))]\nmod twice;\n#[cfg(all(test, target_arch = \"aarch64\"))]\nmod twice;\n",
    "mod ghost;\n#[path = \"scripted.rs\"]\nmod split;\n#[path = \"inner.rs\"]\nmod split;\n",
    "#[cfg(test)]\nmod tests {\n",
    "    #[cfg(target_arch = \"aarch64\")]\n    #[test]\n    fn gated() {}\n",
    "    #[test]\n    fn free() {}\n",
    "    #[cfg(target_arch = \"aarch64\")]\n    #[cfg(test)]\n    #[test]\n    fn gated_first() {}\n",
    "    mod deeper {\n        #![cfg(target_arch = \"x86_64\")]\n\n        #[test]\n        fn held() {}\n    }\n",
    "    #[cfg_attr(target_arch = \"aarch64\", ignore = \"x\")]\n    #[test]\n    fn ignored_on_one() {}\n",
    "    #[cfg(feature = \"wide\")]\n    #[test]\n    fn featured() {}\n",
    "    #[cfg_attr(test, cfg(any()))]\n    #[test]\n    fn wrapped() {}\n",
    "    #[cfg_attr(test, allow(dead_code))]\n    #[test]\n    fn allowed() {}\n",
    "    #[cfg(test)]\n    fn helper() {}\n",
    "}\n",
);

#[test]
fn a_cfg_on_the_way_to_a_control_keeps_it_from_the_architecture_it_excludes() {
    let scratch = Scratch::new("selector-lane-cfg");
    write_all(
        &scratch,
        &[
            ("scripted.rs", "#[test]\nfn held() {}\n"),
            (
                "inner.rs",
                "#![cfg(not(target_arch = \"x86_64\"))]\n\n#[test]\nfn held() {}\n",
            ),
            ("twice.rs", "#[test]\nfn held() {}\n"),
        ],
    );
    let directory = &scratch.0;
    for (test, expected) in [
        ("scripted::held", (true, false)),
        ("inner::held", (false, true)),
        ("twice::held", (true, true)),
        ("tests::gated", (false, true)),
        ("tests::free", (true, true)),
        ("tests::deeper::held", (true, false)),
        ("tests::gated_first", (false, true)),
        ("tests::allowed", (true, true)),
        ("tests::helper", (false, false)),
    ] {
        assert_eq!(
            on_both(CFG_ROOT, directory, test, false),
            expected,
            "{test}"
        );
    }
    for (module, expected) in [
        ("scripted", (true, false)),
        ("inner", (false, true)),
        ("tests::deeper", (true, false)),
        ("tests", (true, true)),
    ] {
        assert_eq!(
            on_both(CFG_ROOT, directory, module, true),
            expected,
            "{module}"
        );
    }
    let gated = format!("#![cfg(target_arch = \"aarch64\")]\n{CFG_ROOT}");
    assert_eq!(
        on_both(&gated, directory, "tests::free", false),
        (false, true)
    );
    for (test, fault) in [
        (
            "tests::ignored_on_one",
            Fault::Value("an attribute that is no cfg names target_arch".into()),
        ),
        (
            "tests::featured",
            Fault::Value(
                "names feature, which the workspace lane's build declares no value for".into(),
            ),
        ),
        (
            "tests::wrapped",
            Fault::Value("an attribute that is no cfg applies one".into()),
        ),
        (
            "tests::absent",
            Fault::Lookup("tests declares no fn absent".into()),
        ),
        (
            "absent::held",
            Fault::Lookup("the crate root declares no mod absent".into()),
        ),
        (
            "ghost::held",
            Fault::Lookup("the module path 'ghost' resolves to 0 module scopes".into()),
        ),
        (
            "split::held",
            Fault::Lookup("the module path 'split' resolves to 2 module scopes".into()),
        ),
    ] {
        let found = lane_compiles(CFG_ROOT, directory, test, "aarch64", false).expect_err(test);
        match (&found, &fault) {
            (Fault::Value(found), Fault::Value(words))
            | (Fault::Lookup(found), Fault::Lookup(words)) => {
                assert!(found.contains(words.as_str()), "{test}: {found}");
            }
            _ => panic!("{test}: {found:?} is not {fault:?}"),
        }
    }
}

const WITNESS_ROOT: &str = concat!(
    "mod outer;\n",
    "#[cfg(test)]\nmod hollow {\n",
    "    #[cfg(target_arch = \"x86_64\")]\n    #[test]\n    fn only_x86() {}\n",
    "    fn helper() {}\n",
    "}\n",
    "#[cfg(test)]\nmod mixed {\n",
    "    #[cfg(feature = \"wide\")]\n    #[test]\n    fn featured() {}\n",
    "    #[test]\n    fn plain() {}\n",
    "}\n",
    "mod bare {\n    fn helper() {}\n    mod deeper {\n        fn helper() {}\n    }\n}\n",
    "#[cfg(not(target_arch = \"aarch64\"))]\nmod gone {\n    #[test]\n    fn held() {}\n}\n",
    "mod ghost;\n",
    "mod above {\n    mod ghost;\n    mod below {\n        #[test]\n        fn held() {}\n    }\n}\n",
    "mod spare {\n    #[cfg(any())]\n    #[test]\n    fn never() {}\n    #[cfg(any())]\n    mod never {}\n",
    "    #[test]\n    fn compiled() {}\n}\n",
    "mod void {\n    #[cfg(any())]\n    mod never {\n        #[test]\n        fn held() {}\n    }\n}\n",
    "mod included {\n    include!(\"cases.rs\");\n}\n",
);

fn required(modules: &[&str], tests: &[&str], unbuilt: &[&str]) -> Value {
    let list = |names: &[&str]| {
        Value::Array(
            names
                .iter()
                .map(|name| Value::String(Text::from(*name)))
                .collect(),
        )
    };
    let mut object = crate::json::Object::new();
    object.insert("modules", list(modules));
    object.insert("tests", list(tests));
    if !unbuilt.is_empty() {
        let mut by_arch = crate::json::Object::new();
        by_arch.insert("aarch64", list(unbuilt));
        object.insert("unbuilt", Value::Object(by_arch));
    }
    Value::Object(object)
}

#[test]
fn a_required_module_is_listed_by_a_test_its_sources_compile_on_the_architecture() {
    let scratch = Scratch::new("selector-lane-witness");
    write_all(
        &scratch,
        &[
            (
                "outer.rs",
                concat!(
                    "#[cfg(target_arch = \"x86_64\")]\n#[test]\nfn only_x86() {}\n\nfn helper() {}\n",
                    "mod nested {\n    #[cfg(target_arch = \"aarch64\")]\n    #[test]\n    fn only_aarch64() {}\n}\n",
                ),
            ),
            ("cases.rs", "#[test]\nfn compiled() {}\n"),
        ],
    );
    let directory = &scratch.0;
    let witness = |module, arch| lane_witness(WITNESS_ROOT, directory, module, arch);
    for (module, expected) in [
        ("hollow", (Some("hollow::only_x86"), None)),
        (
            "outer",
            (Some("outer::only_x86"), Some("outer::nested::only_aarch64")),
        ),
        ("outer::nested", (None, Some("outer::nested::only_aarch64"))),
        ("mixed", (Some("mixed::plain"), Some("mixed::plain"))),
        ("bare", (None, None)),
        ("gone", (Some("gone::held"), None)),
        ("ghost", (None, None)),
        (
            "above",
            (Some("above::below::held"), Some("above::below::held")),
        ),
        ("spare", (Some("spare::compiled"), Some("spare::compiled"))),
        ("void", (None, None)),
        ("included", (None, None)),
    ] {
        let found = (witness(module, "x86_64"), witness(module, "aarch64"));
        let wanted = (expected.0.map(str::to_owned), expected.1.map(str::to_owned));
        assert_eq!(found, wanted, "{module}");
    }
    let declared = required(
        &["hollow", "mixed", "outer", "outer::nested"],
        &["mixed::plain"],
        &[],
    );
    let listings: Vec<Vec<String>> = ARCHES
        .iter()
        .map(|arch| {
            lane_listing(WITNESS_ROOT, directory, &declared, arch).expect("the listing reads")
        })
        .collect();
    assert_eq!(
        listings[0],
        ["mixed::plain", "hollow::only_x86", "outer::only_x86"]
    );
    assert_eq!(listings[1], ["mixed::plain", "outer::nested::only_aarch64"]);
    let unbuilt = required(
        &["hollow", "mixed", "outer", "outer::nested"],
        &["mixed::plain"],
        &["gone", "spare", "above", "mixed"],
    );
    let mut wanted = listings[1].clone();
    wanted.extend([
        "spare::compiled".to_owned(),
        "above::below::held".to_owned(),
    ]);
    assert_eq!(
        lane_listing(WITNESS_ROOT, directory, &unbuilt, "aarch64").expect("the listing reads"),
        wanted
    );
    assert_eq!(
        lane_listing(WITNESS_ROOT, directory, &unbuilt, "x86_64").expect("the listing reads"),
        listings[0]
    );
    for (module, fault) in [
        (
            "included",
            "the build for aarch64 compiles the module included, declared unbuilt for it",
        ),
        (
            "void",
            "the build for aarch64 compiles the module void, declared unbuilt for it",
        ),
        ("absent", "the crate root declares no mod absent"),
    ] {
        let declared = required(
            &["hollow", "mixed", "outer", "outer::nested"],
            &["mixed::plain"],
            &[module],
        );
        let found = lane_listing(WITNESS_ROOT, directory, &declared, "aarch64").expect_err(module);
        let words = match (&found, module) {
            (Fault::Lookup(words), "absent") => words,
            (Fault::Value(words), "included" | "void") => words,
            (other, _) => panic!("{module}: another kind of fault: {other:?}"),
        };
        assert!(words.contains(fault), "{module}: {words}");
    }
    let ignored = ["hollow::only_x86".to_owned(), "mixed::plain".to_owned()];
    assert_eq!(
        lane_ignores(WITNESS_ROOT, directory, &ignored, "x86_64").expect("reads"),
        ignored
    );
    assert_eq!(
        lane_ignores(WITNESS_ROOT, directory, &ignored, "aarch64").expect("reads"),
        ignored[1..]
    );
}

const BLOCK_ROOT: &str = concat!(
    "mod filed;\n",
    "#[cfg(test)]\nmod tests {\n",
    "    fn helper() {\n        #![cfg(target_arch = \"aarch64\")]\n    }\n",
    "    impl Shape {\n        fn method(&self) {\n            #![cfg(target_arch = \"aarch64\")]\n        }\n    }\n",
    "    #[test]\n    fn held() {}\n",
    "    mod inner {\n        #![cfg(target_arch = \"x86_64\")]\n\n        #[test]\n        fn held() {}\n    }\n",
    "}\n",
    "#[cfg(test)]\nmod shadowed {\n",
    "    struct Shape;\n    impl Shape {\n        fn held(&self) {}\n    }\n",
    "    #[cfg(target_arch = \"x86_64\")]\n    #[test]\n    fn held() {}\n",
    "}\n",
);

#[test]
fn an_inner_attribute_of_a_block_is_no_attribute_of_its_module() {
    let scratch = Scratch::new("selector-lane-block");
    write_all(
        &scratch,
        &[(
            "filed.rs",
            concat!(
                "#![cfg(not(target_arch = \"x86_64\"))]\n\nfn helper() {\n    #![cfg(target_arch = \"x86_64\")]\n}\n\n",
                "#[test]\nfn held() {}\n",
            ),
        )],
    );
    for (test, expected) in [
        ("tests::held", (true, true)),
        ("tests::inner::held", (true, false)),
        ("filed::held", (false, true)),
        ("shadowed::held", (true, false)),
    ] {
        assert_eq!(
            on_both(BLOCK_ROOT, &scratch.0, test, false),
            expected,
            "{test}"
        );
    }
}

#[test]
fn a_cfg_predicate_is_read_under_the_workspace_lanes_build() {
    for (predicate, expected) in [
        ("test", (true, true)),
        ("debug_assertions", (true, true)),
        ("miri", (false, false)),
        ("not(loom)", (true, true)),
        ("target_os = \"linux\"", (true, true)),
        ("target_os = \"macos\"", (false, false)),
        ("target_pointer_width = \"64\"", (true, true)),
        ("target_has_atomic = \"64\"", (true, true)),
        ("target_arch = \"aarch64\"", (false, true)),
        ("not(target_arch = \"aarch64\")", (true, false)),
        ("target_has_atomic = \"128\"", (false, true)),
        ("all()", (true, true)),
        ("any()", (false, false)),
        ("all(test, target_arch = \"x86_64\")", (true, false)),
        ("any(miri, target_arch = \"x86_64\")", (true, false)),
        ("any(test, kani)", (true, true)),
        ("all(miri, feature = \"wide\")", (false, false)),
        (
            "all(target_arch = \"x86_64\", any(test, feature = \"wide\"))",
            (true, false),
        ),
        (
            "all(test, any(miri, not(target_arch = \"aarch64\")),)",
            (true, false),
        ),
    ] {
        let held = (
            cfg_holds(predicate, "x86_64"),
            cfg_holds(predicate, "aarch64"),
        );
        assert_eq!(held, (Ok(expected.0), Ok(expected.1)), "{predicate}");
    }
    for predicate in [
        "kani",
        "all(test, kani)",
        "any(miri, kani)",
        "feature = \"wide\"",
        "all(test",
        "not(test, miri)",
        "test miri",
        "all(test miri)",
        "all(test))",
        "target_os = linux",
        "target_os =",
        "",
    ] {
        assert!(
            matches!(cfg_holds(predicate, "aarch64"), Err(Fault::Value(_))),
            "{predicate}"
        );
    }
}

#[test]
fn the_lane_values_are_the_ones_rustc_prints_for_each_architecture() {
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| OsString::from("rustc"));
    for arch in ARCHES {
        let printed = Command::new(&rustc)
            .args([
                "--print",
                "cfg",
                "--target",
                &format!("{arch}-unknown-linux-gnu"),
            ])
            .stderr(std::process::Stdio::null())
            .output()
            .expect("rustc starts");
        assert!(
            printed.status.success(),
            "rustc --print cfg --target {arch}-unknown-linux-gnu"
        );
        let text = String::from_utf8(printed.stdout).expect("UTF-8");
        let mut values: std::collections::BTreeMap<&str, BTreeSet<&str>> =
            std::collections::BTreeMap::new();
        for line in text.lines() {
            if let Some((name, value)) = line.split_once('=') {
                values
                    .entry(name)
                    .or_default()
                    .insert(value.trim_matches('"'));
            }
        }
        assert_eq!(
            values.get("target_arch"),
            Some(&BTreeSet::from([arch])),
            "{arch}"
        );
        for (name, _) in LANE_VALUES {
            assert_eq!(
                values.get(name),
                Some(&lane_values(name, arch)),
                "{arch} {name}"
            );
        }
    }
}

#[test]
fn every_required_witness_names_a_source_test() {
    let (declared, _) = load_declared(&top()).expect("the checkout's inventory loads");
    let required = at(&declared, &["ordinary", "kestrike", "required", "kestrike"])
        .expect("the library's witnesses");
    let source = top().join("crates/kestrike/src");
    for module in listed_names(required, &["modules"]) {
        let path = module
            .split("::")
            .fold(source.clone(), |path, part| path.join(part));
        let files: Vec<PathBuf> = if path.is_dir() {
            let mut found = Vec::new();
            let mut pending = vec![path.clone()];
            while let Some(directory) = pending.pop() {
                for entry in fs::read_dir(&directory).expect("the directory lists") {
                    let entry = entry.expect("an entry");
                    let kind = entry.file_type().expect("the entry's type reads");
                    let entry = entry.path();
                    if kind.is_dir() {
                        pending.push(entry);
                    } else if entry.extension().is_some_and(|extension| extension == "rs") {
                        found.push(entry);
                    }
                }
            }
            found
        } else {
            vec![path.with_extension("rs")]
        };
        let tested = files
            .iter()
            .any(|file| fs::read_to_string(file).is_ok_and(|text| text.contains("#[test]")));
        assert!(tested, "{module}");
    }
    for name in listed_names(required, &["tests"]) {
        let function = name.rsplit("::").next().expect("a name");
        let scopes = module_scopes(&top(), &name, OsStr::new("kestrike")).expect("the scopes read");
        let text = scopes.first().map_or("", |scope| scope.text.as_str());
        let pattern = compiled(&format!(
            r"(?:\A|[^\p{{L}}\p{{N}}_])fn {}\(",
            regex::escape(function)
        ));
        assert!(pattern.is_match(text), "{name}");
    }
}
