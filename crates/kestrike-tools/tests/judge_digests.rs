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

use kestrike_tools::judges::{self, NAMES};
use kestrike_tools::python::hexdigest;
use kestrike_tools::rust_tokens::{self, Bracket, Kind, LiteralKind, Tokens};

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
    /// `read` gives `None` for each path of a declared module, or for an include's target.
    Absent,
}

const FORMS: [Form; 8] = [
    Form::Unread,
    Form::Body,
    Form::Cfg,
    Form::CfgAttr,
    Form::Include,
    Form::Argument,
    Form::Inner,
    Form::Absent,
];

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
            Form::Cfg => "a `cfg` other than `cfg(test)` stands on a `mod` item",
            Form::CfgAttr => "a `cfg_attr` stands on a `mod` item",
            Form::Include => {
                "an `include!`, or an include macro named other than in its call, stands in a walked file"
            }
            Form::Argument => {
                "an include or a `#[path]` takes an argument other than one string literal"
            }
            Form::Inner => "an inner `cfg` or `cfg_attr` attribute heads a walked file",
            Form::Absent => "no file stands at the declared module's paths or the include's target",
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
    let root = format!("src/{judge}/mod.rs");
    let mut found = BTreeSet::from([root.clone()]);
    let mut walked = found.clone();
    let mut queue = vec![(root, true)];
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
            .targets()
            .map_err(|(line, form)| refusal(line, form))?;
        for target in targets {
            let Some(path) = target.paths.into_iter().find(|path| read(path).is_some()) else {
                return Err(refusal(target.line, Form::Absent));
            };
            found.insert(path.clone());
            if target.module && walked.insert(path.clone()) {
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
        matches!(self.kind(first), Kind::Ident { raw: false }).then(|| self.spelled(first))
    }

    fn cfg_test(&self, brackets: usize) -> bool {
        match self.inside(brackets) {
            [cfg, predicate] => {
                self.is(*cfg, "cfg")
                    && self.bracket(*predicate) == Some(Bracket::Parenthesis)
                    && matches!(self.inside(*predicate), [test] if self.is(*test, "test"))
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

    /// `item_end` gives the end of the item or statement whose attributes start at `at` in `group`. One that
    /// opens with `let`, `const`, `static`, `type` or `use` after its visibility, with no `fn`, `unsafe`,
    /// `async` or `extern` next, ends at its first `;`. Any other ends at its first `;`, at its first braced
    /// group that no `else` follows, or at its first `,` outside angle brackets and ahead of a `where`.
    fn item_end(&self, group: &[usize], mut at: usize) -> usize {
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
            && !opens(&["fn", "unsafe", "async", "extern"], first + 1);
        let (mut angles, mut bounded) = (0usize, false);
        for (place, &index) in group.iter().enumerate().skip(at) {
            if self.is(index, ";") {
                return self.range(index).end;
            }
            if assigned {
                continue;
            }
            if self.bracket(index) == Some(Bracket::Brace) && !opens(&["else"], place + 1) {
                return self.range(index).end;
            }
            if self.is(index, "<") {
                angles += 1;
            } else if self.is(index, ">") {
                angles = angles.saturating_sub(1);
            }
            bounded |= self.is(index, "where");
            if angles == 0 && !bounded && self.is(index, ",") {
                return self.range(index).end;
            }
        }
        group
            .last()
            .map_or(self.text.len(), |&last| self.range(last).end)
    }

    /// `skipped` gives the byte range of each item or statement under `#[cfg(test)]`, from the `#` of that
    /// attribute to the end `item_end` gives.
    fn skipped(&self) -> Vec<Range<usize>> {
        let mut ranges = Vec::new();
        for group in self.siblings.values() {
            for at in 0..group.len() {
                if self.outer(group, at) && self.cfg_test(group[at + 1]) {
                    ranges.push(self.range(group[at]).start..self.item_end(group, at));
                }
            }
        }
        ranges
    }

    fn targets(&self) -> Result<Vec<Target>, (usize, Form)> {
        let top = self.siblings.get(&None).map_or(&[][..], Vec::as_slice);
        for at in 0..top.len() {
            if self.is(top[at], "#")
                && top.get(at + 1).is_some_and(|&bang| self.is(bang, "!"))
                && let Some(&brackets) = top.get(at + 2)
                && self.bracket(brackets) == Some(Bracket::Square)
                && matches!(self.attribute(brackets), Some("cfg" | "cfg_attr"))
            {
                return Err((self.line(top[at]), Form::Inner));
            }
        }
        let skipped = self.skipped();
        let mut targets = Vec::new();
        for index in 0..self.tokens.entries().len() {
            let start = self.range(index).start;
            if skipped.iter().any(|range| range.contains(&start)) {
                continue;
            }
            if self.is(index, "mod") {
                targets.extend(self.module(index)?);
            } else if self.is(index, "include_str") || self.is(index, "include_bytes") {
                if !self.bang(index) {
                    return Err((self.line(index), Form::Include));
                }
                targets.extend(self.include(index)?);
            } else if self.is(index, "include") {
                return Err((self.line(index), Form::Include));
            }
        }
        Ok(targets)
    }

    /// `module` reads the declaration whose `mod` is the entry at `index`, with the attributes and the
    /// visibility ahead of it, and gives `None` where no name and `;` or braced body follow `mod`.
    fn module(&self, index: usize) -> Result<Option<Target>, (usize, Form)> {
        let line = self.line(index);
        let (group, at) = self.around(index);
        let Some(&name) = group
            .get(at + 1)
            .filter(|&&name| matches!(self.kind(name), Kind::Ident { .. }))
        else {
            return Ok(None);
        };
        match group.get(at + 2) {
            Some(&end) if self.is(end, ";") => {}
            Some(&end) if self.bracket(end) == Some(Bracket::Brace) => {
                return Err((line, Form::Body));
            }
            _ => return Ok(None),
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
            match self.attribute(brackets) {
                Some("path") => path = Some(self.path(brackets).ok_or((line, Form::Argument))?),
                Some("cfg") => return Err((line, Form::Cfg)),
                Some("cfg_attr") => return Err((line, Form::CfgAttr)),
                _ => {}
            }
            before -= 2;
        }
        let name = self.spelled(name).trim_start_matches("r#");
        let directory = parent(self.file);
        let beside = path.is_some();
        let paths = match path {
            Some(path) => vec![joined(directory, path)],
            None => {
                let base = match self.file.strip_suffix("/mod.rs") {
                    Some(_) => directory,
                    None if self.beside => directory,
                    None => self.file.strip_suffix(".rs").unwrap_or(self.file),
                };
                vec![format!("{base}/{name}.rs"), format!("{base}/{name}/mod.rs")]
            }
        };
        Ok(Some(Target {
            line,
            paths,
            module: true,
            beside,
        }))
    }

    fn path(&self, brackets: usize) -> Option<&'a str> {
        match self.inside(brackets) {
            [name, sign, literal] if self.is(*name, "path") && self.is(*sign, "=") => {
                self.string(*literal)
            }
            _ => None,
        }
    }

    fn include(&self, index: usize) -> Result<Option<Target>, (usize, Form)> {
        let line = self.line(index);
        if !self.bang(index) {
            return Ok(None);
        }
        let (group, at) = self.around(index);
        let argument = group
            .get(at + 2)
            .filter(|&&brackets| self.bracket(brackets).is_some())
            .and_then(|&brackets| match self.inside(brackets) {
                [literal] => self.string(*literal),
                _ => None,
            })
            .ok_or((line, Form::Argument))?;
        Ok(Some(Target {
            line,
            paths: vec![joined(parent(self.file), argument)],
            module: false,
            beside: false,
        }))
    }
}

fn parent(file: &str) -> &str {
    file.rsplit_once('/').map_or("", |(directory, _)| directory)
}

/// `joined` skips `.` components of `relative`, and each `..` removes the preceding ordinary component; a
/// `..` above the package's directory stays in the path. `joined` returns an absolute `relative` unchanged.
fn joined(directory: &str, relative: &str) -> String {
    if relative.starts_with('/') {
        return relative.to_owned();
    }
    let mut parts: Vec<&str> = directory
        .split('/')
        .filter(|part| !part.is_empty())
        .collect();
    for part in relative.split('/') {
        match part {
            "" | "." => {}
            ".." if parts.last().is_some_and(|last| *last != "..") => {
                parts.pop();
            }
            _ => parts.push(part),
        }
    }
    parts.join("/")
}

fn checkout(path: &str) -> Option<Vec<u8>> {
    match fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join(path)) {
        Ok(bytes) => Some(bytes),
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            None
        }
        Err(error) => panic!("{path}: {error}"),
    }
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
/// `directory` at every depth, and onto `others` each entry that is neither a regular file nor a
/// directory, passing over names that begin with `.` as the build script does.
fn listed(directory: &Path, prefix: &str, files: &mut Vec<String>, others: &mut Vec<String>) {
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
        if kind.is_dir() {
            listed(&at, &path, files, others);
        } else if !kind.is_file() {
            others.push(path);
        } else if candidate {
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
        let fix = if !path.starts_with(&format!("src/{judge}/")) {
            "move it into the judge's directory"
        } else if path
            .rsplit('/')
            .next()
            .is_some_and(|name| name.starts_with('.'))
        {
            "rename it without the leading `.`"
        } else if !hashed_by_name(path) {
            "put it on PRODUCTION"
        } else if test_only.contains(&path.as_str()) {
            "take it off TEST_ONLY"
        } else {
            "build again, since the build script hashes it at its next run"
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

#[test]
fn the_hashed_set_is_the_production_set() {
    let package = Path::new(env!("CARGO_MANIFEST_DIR"));
    let (mut found, mut every, mut others) = (Vec::new(), Vec::new(), Vec::new());
    for judge in NAMES {
        let walked = production(judge, &checkout).unwrap_or_else(|refusal| panic!("{refusal}"));
        let hashed: BTreeSet<String> = judges::files(judge)
            .expect("each name of NAMES has files")
            .iter()
            .map(|path| (*path).to_owned())
            .collect();
        let mut files = Vec::new();
        let directory = format!("src/{judge}");
        listed(
            &package.join(&directory),
            &directory,
            &mut files,
            &mut others,
        );
        found.extend(faults(judge, &walked, &hashed, &files, judges::TEST_ONLY));
        every.extend(files);
    }
    for path in others {
        found.push(format!(
            "{path}: neither a regular file nor a directory, which stops the build script"
        ));
    }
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
    assert_eq!(
        faults("j", &walked, &hashed, &listed, &test_only),
        [
            format!("src/j/.hidden.json: {reached}; rename it without the leading `.`"),
            format!(
                "src/j/late.rs: {reached}; build again, since the build script hashes it at its \
                 next run"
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

fn digest_of(files: &[(&str, Vec<u8>)]) -> String {
    let lines: String = files
        .iter()
        .map(|(path, bytes)| format!("{}  {path}\n", hexdigest(bytes)))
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
fn the_table_names_the_eight_judges_with_ordered_paths_under_each() {
    assert_eq!(
        NAMES,
        [
            "acceptance",
            "hardware_lane",
            "hit_gate",
            "measurement_frame",
            "readiness",
            "recovery_packages",
            "selector",
            "sizing_worksheet",
        ]
    );
    assert!(
        NAMES
            .windows(2)
            .all(|pair| pair[0].as_bytes() < pair[1].as_bytes())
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
        assert!(
            files.iter().all(|path| path.starts_with(&prefix)),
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
        name: "an if let under cfg(test) ends at its block",
        files: &[
            ("mod.rs", b"fn f() {\n    #[cfg(test)]\n    if let Some(h) = HOOK.take() { h(); }\n    let rows = include_str!(\"rows_recorded.json\");\n}\n"),
            ("rows_recorded.json", b""),
        ],
        outcome: Ok(&["mod.rs", "rows_recorded.json"]),
        control: None,
    },
    Row {
        name: "an if under cfg(test) ends behind its else",
        files: &[
            ("mod.rs", b"fn f() {\n    #[cfg(test)]\n    if a {} else if b {} else { include_str!(\"t.json\"); }\n    include_str!(\"a.json\");\n}\n"),
            ("a.json", b""),
            ("t.json", b""),
        ],
        outcome: Ok(&["mod.rs", "a.json"]),
        control: None,
    },
    Row {
        name: "a field and a match arm under cfg(test) end at their comma",
        files: &[
            ("mod.rs", b"fn f(k: K) -> usize {\n    let s = S {\n        #[cfg(test)]\n        t: include_bytes!(\"t.bin\"),\n        p: include_bytes!(\"p.bin\"),\n    };\n    match k {\n        #[cfg(test)]\n        K::A => include_str!(\"t.json\").len(),\n        K::B => include_str!(\"p.json\").len(),\n    }\n}\n"),
            ("p.bin", b""),
            ("p.json", b""),
            ("t.bin", b""),
            ("t.json", b""),
        ],
        outcome: Ok(&["mod.rs", "p.bin", "p.json"]),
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
