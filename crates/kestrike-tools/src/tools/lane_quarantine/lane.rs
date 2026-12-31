//! The quarantine lane's run: the summary's heading, then each quarantined row in the
//! registry's order. Each line is appended to the summary as the row reaches it, so a lane that
//! is stopped during a run leaves the row's `running` line as the last.

use std::ffi::{OsStr, OsString};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;

use super::host::{Host, Start};
use super::rows::{Recipe, Registry, arguments, key, parsed, quarantined, recipe, replaced, split};
use crate::hardware_host::bytes_within;
use crate::json::{Object, Value};
use crate::plants::LOG_BOUND;
use crate::python::{self, equal, str_3_9, truthy, type_name};
use crate::shell;
use crate::text::{Text, text};
use crate::tools::json_field::document::{Stop, backslashed, get, members, utf8};

/// A text file the lane appends whole lines to.
struct Appended<'p>(&'p Path);

impl Appended<'_> {
    /// Appends `text` to the file, which it creates where none stands.
    fn write(&self, text: &Text) -> Result<(), Stop> {
        let failed =
            |error: std::io::Error| Stop::refused(format!("{}: {error}", self.0.display()));
        let mut file = OpenOptions::new()
            .append(true)
            .create(true)
            .open(self.0)
            .map_err(failed)?;
        file.write_all(utf8(text)?.as_bytes()).map_err(failed)
    }

    /// Appends each of `lines` with a line feed.
    fn say(&self, lines: &[Text]) -> Result<(), Stop> {
        let mut all = Text::new();
        for line in lines {
            all.push_text(line);
            all.push_str("\n");
        }
        self.write(&all)
    }
}

fn shown(value: Option<&Value>) -> Text {
    value.map_or_else(|| Text::from("None"), str_3_9)
}

fn at(value: &Value, key: &str) -> Result<Text, Stop> {
    Ok(shown(Some(members(value, &[key])?)))
}

/// `path` in the form Python's `pathlib` writes: empty and `.` components dropped, exactly
/// two leading slashes kept and any other count of them as one. The parts follow the root.
fn pure(path: &Text) -> (&'static str, Vec<Text>) {
    let slash = u32::from(b'/');
    let codes: Vec<u32> = path.code_points().collect();
    let root = match codes.iter().take_while(|&&code| code == slash).count() {
        0 => "",
        2 => "//",
        _ => "/",
    };
    let dot = [u32::from(b'.')];
    let parts = codes
        .split(|&code| code == slash)
        .filter(|part| !part.is_empty() && *part != dot)
        .map(|part| Text::from_code_points(part.iter().copied()).expect("code points of a text"))
        .collect();
    (root, parts)
}

fn joined(root: &str, parts: &[Text]) -> Text {
    if root.is_empty() && parts.is_empty() {
        return Text::from(".");
    }
    text!(root, Text::join("/", parts))
}

/// The environment's value of `name` as text, or `otherwise` where it is unset.
fn variable(host: &Host<'_>, name: &str, otherwise: &str) -> Text {
    (host.env)(name).map_or_else(|| Text::from(otherwise), |value| Text::from_os(&value))
}

fn refused(what: &str, error: &std::io::Error) -> Stop {
    Stop::refused(format!("{what}: {error}"))
}

/// The text of a stream a command wrote, as UTF-8.
fn decoded(bytes: Vec<u8>, what: &str) -> Result<String, Stop> {
    String::from_utf8(bytes)
        .map(crate::text::newlines)
        .map_err(|_| Stop::refused(format!("{what} wrote bytes that are no UTF-8")))
}

/// What the run of one lane holds for each of its rows.
struct Run<'r> {
    host: &'r Host<'r>,
    evidence: &'r Text,
    summary: Appended<'r>,
    run_id: Text,
    attempt: Text,
    link: Text,
    prefix: Vec<Text>,
    pinned: Vec<(String, OsString)>,
}

/// `quarantine` runs the lane with its artifacts under `evidence` and its lines appended to
/// `summary`, and returns the `::error::` lines of standard output.
///
/// # Errors
///
/// `quarantine` ends with exit 1 behind an `::error::` line where the tool `select-tests` gives
/// no registry, and behind one such line for each red row. It refuses, with the summary's
/// lines so far in place, a command that cannot start, a registry row or an artifact record of
/// another form than the lane reads, an environment without `STABLE`, and an artifact the
/// reproducer names outside `evidence`.
pub(super) fn quarantine(
    host: &Host<'_>,
    evidence: &OsStr,
    summary: &OsStr,
) -> Result<String, Stop> {
    let evidence = Text::from_os(evidence);
    let summary = host.top.join(summary);
    let summary = Appended(&summary);
    let words = ["bash", "scripts/tool.sh", "select-tests", "registry"].map(OsString::from);
    let start = |words: &[OsString]| {
        (host.start)(&Start {
            words,
            pinned: &[],
            defaults: false,
        })
    };
    let listed = start(&words).map_err(|error| refused("bash cannot start", &error))?;
    let (out, err) = (
        decoded(listed.stdout, "the selector")?,
        decoded(listed.stderr, "the selector")?,
    );
    let registry = if listed.code == 0 && err.is_empty() {
        quarantined(&out)?
    } else {
        None
    };
    let Some(Registry { document, rows }) = registry else {
        let first = Text::from(err.as_str()).splitlines().into_iter().next();
        let first = first.map_or_else(|| format!("exit {}", listed.code), |line| line.to_string());
        let refusal = first.strip_prefix("select-tests: ").unwrap_or(&first);
        let kind = if listed.code == 2 && err.starts_with("select-tests: ") {
            "the registry was refused"
        } else {
            "the selector did not start"
        };
        let reason = text!(kind, ": ", refusal);
        summary.say(&[Text::from("### Quarantine: red"), text!("- ", reason)])?;
        return Err(Stop::exit(1, "").after(format!("::error::{}\n", utf8(&reason)?)));
    };
    let (rows, twins) = split(rows)?;
    let rustc = start(&["rustc", "--version"].map(OsString::from))
        .map_err(|error| refused("rustc cannot start", &error))?;
    decoded(rustc.stderr, "rustc")?;
    let rustc = Text::from(decoded(rustc.stdout, "rustc")?.as_str()).strip();
    let run_id = variable(host, "GITHUB_RUN_ID", "local");
    let attempt = variable(host, "GITHUB_RUN_ATTEMPT", "1");
    let (server, repository) = (
        variable(host, "GITHUB_SERVER_URL", ""),
        variable(host, "GITHUB_REPOSITORY", ""),
    );
    let link = if server.is_empty() || repository.is_empty() {
        Text::from("this run")
    } else {
        text!(server, "/", repository, "/actions/runs/", run_id)
    };
    let (node, machine) = (host.names)().map_err(|error| refused("uname", &error))?;
    let mut heading = vec![
        text!(
            "### Quarantine: ",
            rows.len(),
            " flaky-quarantine row(s) by exact ID"
        ),
        text!("- host ", node, " (", machine, "), ", rustc),
        Text::from(
            "- red for rejected input, build failure, crash (zero executed included), \
             interruption, an unusable recipe or any exit without its matching verdict; a \
             reproduction or a watchdog expiry is a reported finding",
        ),
        Text::from(
            "- results are reports: none closes a ticket or lifts a quarantine, and a pass or \
             `not reproduced` is not evidence of a fix",
        ),
    ];
    let gaps = policy_gaps(&document, &rows)?;
    if gaps.is_empty() {
        heading.push(Text::from("- policy gaps: none"));
    }
    heading.extend(gaps);
    for row in &twins {
        let named = text!("- `", at(row, "id")?, "` (", at(row, "cfg")?, ")");
        heading.push(text!(named, ": reproduced through its ordinary row"));
    }
    summary.say(&heading)?;
    let stable =
        (host.env)("STABLE").ok_or_else(|| Stop::refused("the environment holds no STABLE"))?;
    let pinned = vec![
        ("RUSTUP_TOOLCHAIN".to_owned(), stable),
        (
            "CARGO_PROFILE_DEV_OPT_LEVEL".to_owned(),
            OsString::from("1"),
        ),
        (
            "CARGO_PROFILE_DEV_DEBUG".to_owned(),
            OsString::from("line-tables-only"),
        ),
    ];
    let prefix = pinned
        .iter()
        .map(|(name, value)| text!(name.as_str(), "=", Text::from_os(value)))
        .collect();
    let run = Run {
        host,
        evidence: &evidence,
        summary,
        run_id,
        attempt,
        link,
        prefix,
        pinned,
    };
    let mut red = Vec::new();
    for row in &rows {
        if let Some(reason) = run.row(row)? {
            red.push(reason);
        }
    }
    let mut errors = String::new();
    for reason in &red {
        errors.push_str(&format!("::error::{}\n", utf8(reason)?));
    }
    if red.is_empty() {
        Ok(errors)
    } else {
        Err(Stop::exit(1, "").after(errors))
    }
}

/// The lines of the registry's policy gaps that name one of `rows` by its cfg, target and
/// test.
fn policy_gaps(document: &Value, rows: &[Value]) -> Result<Vec<Text>, Stop> {
    let gaps = members(document, &["policy_gaps"])?;
    let gaps = python::iterated(gaps).ok_or_else(|| {
        Stop::refused(format!(
            "a {} of policy gaps holds no items",
            type_name(gaps)
        ))
    })?;
    let mut lines = Vec::new();
    for gap in gaps.iter() {
        let mut names = false;
        for row in rows {
            let mut same = true;
            for key in ["cfg", "target", "id"] {
                same &= equal(members(gap, &[key])?, members(row, &[key])?);
            }
            if same {
                names = true;
                break;
            }
        }
        if names {
            lines.push(text!("- policy gap: ", at(gap, "gap")?));
        }
    }
    Ok(lines)
}

impl Run<'_> {
    /// Runs `row` and appends its lines to the summary; returns the row's `::error::` text
    /// where the row is red.
    fn row(&self, row: &Value) -> Result<Option<Text>, Stop> {
        let Recipe {
            words,
            command,
            pinned,
        } = recipe(row, &self.prefix)?;
        let pinned: &[(String, OsString)] = if pinned { &self.pinned } else { &[] };
        let ordinary = matches!(members(row, &["cfg"])?, Value::String(cfg) if *cfg == "ordinary");
        let key = if ordinary {
            key(self.host, &command, pinned)?
        } else {
            None
        };
        let key = match key {
            Some(key)
                if equal(&key_member(&key, "target"), members(row, &["target"])?)
                    && equal(&key_member(&key, "id"), members(row, &["id"])?) =>
            {
                key
            }
            _ => {
                let (id, target) = (at(row, "id")?, at(row, "target")?);
                let needs = text!(
                    "- `",
                    id,
                    "`: not run; the recipe needs `bash scripts/tool.sh reproduce-test` with \
                     --package, --attempts, --test ",
                    id,
                    " and the --target that selects ",
                    target,
                    " (`lib` for a crate's library tests), optionally preceded by exactly `",
                    shell::join(&self.prefix),
                    "`"
                );
                self.summary.say(&[needs])?;
                return Ok(Some(text!(id, ": unusable recipe")));
            }
        };
        let id = at(row, "id")?;
        let running = text!("- `", id, "`: running `", shell::join(&words), "`");
        self.summary.say(&[text!(
            running,
            "; a lane timeout leaves this as the last line"
        )])?;
        let (root, mut parts) = pure(self.evidence);
        let evidence_parts = parts.clone();
        parts.push(Text::from("reproduce"));
        let mut argv = command.clone();
        argv.extend([
            Text::from("--artifacts"),
            joined(root, &parts),
            Text::from("--run-id"),
            self.run_id.clone(),
            Text::from("--lane"),
            Text::from("quarantine"),
        ]);
        let argv = arguments(&argv)
            .ok_or_else(|| Stop::refused("a word of the run holds a byte no argument carries"))?;
        let ended = (self.host.start)(&Start {
            words: &argv,
            pinned,
            defaults: true,
        })
        .map_err(|error| refused("the run cannot start", &error))?;
        let (stdout, stderr) = (replaced(&ended.stdout), replaced(&ended.stderr));
        let log = self.evidence.to_os().ok_or_else(|| {
            Stop::refused(format!(
                "the evidence {} names no directory",
                backslashed(self.evidence)
            ))
        })?;
        let log = self.host.top.join(log).join("reproduce.log");
        Appended(&log).write(&Text::from(format!("{stdout}{stderr}").as_str()))?;
        let mut found = Vec::new();
        for printed in Text::from(stderr.as_str()).splitlines() {
            let printed = printed
                .to_str()
                .expect("a stream decoded as UTF-8")
                .to_owned();
            if ended.code != 127
                && let Some(path) = printed.strip_prefix("artifact: ")
            {
                found.push(Text::from(path));
            }
        }
        let place = match found.first() {
            Some(artifact) => {
                let (artifact_root, artifact_parts) = pure(artifact);
                let under = artifact_root == root
                    && artifact_parts.len() >= evidence_parts.len()
                    && artifact_parts[..evidence_parts.len()] == evidence_parts[..];
                if !under {
                    return Err(Stop::refused(format!(
                        "the artifact {} stands outside the evidence",
                        backslashed(artifact)
                    )));
                }
                joined("", &artifact_parts[evidence_parts.len()..])
            }
            None => Text::from("no artifact"),
        };
        let output = Text::from(stdout.as_str()).strip().splitlines();
        let verdict = match output.last() {
            Some(last) => last.clone(),
            None => Text::from(format!("exit {}", ended.code).as_str()),
        };
        let ending = text!(verdict, " (exit ", ended.code, ")");
        let artifact = text!("`evidence-quarantine-", self.run_id, "-", self.attempt, "`");
        let stored = text!("; `", place, "` in artifact ", artifact, " of ", self.link);
        self.summary
            .say(&[text!("- `", id, "`: ", ending, stored)])?;
        if let Some(line) = self.executable(&id, found.first())? {
            self.summary.say(&[line])?;
        }
        let reported = match key.get("reported") {
            Some(Value::Object(reported)) => reported,
            _ => unreachable!("the key query's answer holds an object under reported"),
        };
        let expected = reported
            .get(&ended.code.to_string())
            .map_or_else(|| Text::from("\0"), str_3_9);
        if verdict.starts_with(&expected) {
            Ok(None)
        } else {
            Ok(Some(text!(id, ": ", ending)))
        }
    }

    /// The summary's line of the test executable that the artifact record at `artifact` names:
    /// its file name, the first 16 characters of its digest, the attempts made of those asked
    /// for and the last line of the last attempt's summary. `None` where no artifact is named,
    /// where the record cannot be read or is no JSON, and where it names no executable. The
    /// record is read by [`record`]: one that is no regular file, a FIFO among them, and one
    /// longer than its bound cannot be read.
    fn executable(&self, id: &Text, artifact: Option<&Text>) -> Result<Option<Text>, Stop> {
        let Some(path) = artifact.and_then(Text::to_os) else {
            return Ok(None);
        };
        let (root, parts) = pure(&Text::from_os(&path));
        let path = joined(root, &parts).to_os().expect("a path read back");
        let Some(bytes) = record(&self.host.top.join(path)) else {
            return Ok(None);
        };
        let Ok(text) = String::from_utf8(bytes) else {
            return Ok(None);
        };
        let Some(record) = parsed(&text)? else {
            return Ok(None);
        };
        let Some(executable) = get(&record, "executable")?.filter(|found| truthy(found)) else {
            return Ok(None);
        };
        let empty = Value::Array(Vec::new());
        let tried = get(&record, "attempts")?.unwrap_or(&empty);
        let last = if truthy(tried) {
            let attempt = last_of(tried)?;
            match get(&attempt, "summary")?.filter(|summary| truthy(summary)) {
                Some(summary) => shown(Some(&last_of(summary)?)),
                None => Text::from("no summary"),
            }
        } else {
            Text::from("no attempt")
        };
        let file = match members(executable, &["path"])? {
            Value::String(path) => pure(path).1.pop().unwrap_or_default(),
            other => {
                return Err(Stop::refused(format!(
                    "the executable's path is a {}, not a string",
                    type_name(other)
                )));
            }
        };
        let digest = match members(executable, &["sha256"])? {
            Value::String(digest) => {
                Text::from_code_points(digest.code_points().take(16)).expect("code points")
            }
            Value::Array(items) => shown(Some(&Value::Array(
                items.iter().take(16).cloned().collect(),
            ))),
            other => {
                return Err(Stop::refused(format!(
                    "the executable's digest is a {}, which has no opening",
                    type_name(other)
                )));
            }
        };
        let made = python::len(tried).ok_or_else(|| {
            Stop::refused(format!("a {} of attempts has no length", type_name(tried)))
        })?;
        let asked = shown(get(&record, "attempts_requested")?);
        let named = text!(
            "- `",
            id,
            "`: executable `",
            file,
            "` sha256 `",
            digest,
            "`, "
        );
        Ok(Some(text!(
            named,
            made,
            " of ",
            asked,
            " attempts, last `",
            last,
            "`"
        )))
    }
}

/// The bytes of the artifact record at `path`, or none for a record that cannot be read. The read
/// goes through the host module's bounded reader, [`bytes_within`], which opens by the crate's
/// opener and reads one byte past [`LOG_BOUND`], the number the plant runner holds for the same
/// record: the run that wrote the record, and the test it ran, can leave a FIFO at its name, and
/// a plain read of it would hold the lane and its summary until a writer came. A path that holds
/// no entry, an entry that is no regular file, a record longer than the bound, an error of the
/// opener, a failed read and a failed close each give none, and no part of a longer record is
/// read as one.
fn record(path: &Path) -> Option<Vec<u8>> {
    let most = usize::try_from(LOG_BOUND).unwrap_or(usize::MAX);
    bytes_within(path, most).ok().flatten()
}

/// The key's member `name`, which the query's answer holds.
fn key_member(key: &Object, name: &str) -> Value {
    key.get(name).cloned().unwrap_or(Value::Null)
}

/// Python's `value[-1]`: a list's last item or a string's last character.
fn last_of(value: &Value) -> Result<Value, Stop> {
    match value {
        Value::Array(items) => items
            .last()
            .cloned()
            .ok_or_else(|| Stop::refused("an empty list has no last item")),
        Value::String(text) => {
            let code = text
                .code_points()
                .last()
                .ok_or_else(|| Stop::refused("an empty text has no last character"))?;
            Ok(Value::String(
                Text::from_code_points([code]).expect("a code point of a text"),
            ))
        }
        other => Err(Stop::refused(format!(
            "a {} has no last item",
            type_name(other)
        ))),
    }
}
