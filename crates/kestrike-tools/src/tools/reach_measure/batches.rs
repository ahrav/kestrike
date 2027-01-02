//! The judgment of a measured run's batches. Every root block that an `end:` line closes must
//! be a complete run of the batch's scheduled profile, credited or not, and a `root:` line
//! replaces a block that is still open. The run's files are written only behind
//! the last batch, so a stopped measurement leaves none of them.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use super::NAME;
use crate::json::{self, Object, Value};
use crate::paths::{parent_os, pure_os};
use crate::python::{equal, int_text, repr_3_9, str_3_9};
use crate::text::Text;
use crate::tools::genmc_record::listing::listed;
use crate::tools::json_field::document::{Stop, backslashed, get, members, parse, utf8};

/// The ending `measure.sh: <message>` with exit 2.
fn stop(message: &str) -> Stop {
    Stop::exit(2, &format!("measure.sh: {message}"))
}

fn refused(path: &Path, error: &std::io::Error) -> Stop {
    Stop::refused(format!("{}: {error}", path.display()))
}

/// The text of the file at `path` as UTF-8, with `\r\n` and a lone `\r` read as `\n`.
fn read(path: &Path) -> Result<String, Stop> {
    let bytes = fs::read(path).map_err(|error| refused(path, &error))?;
    String::from_utf8(bytes)
        .map(crate::text::newlines)
        .map_err(|_| Stop::refused(format!("{}: bytes that are no UTF-8", path.display())))
}

/// An operand as the integer Python's `int` reads, within 64 bits.
fn integer(operand: &OsStr, what: &str) -> Result<i64, Stop> {
    let text = Text::from_os(operand);
    let refuse = || Stop::refused(format!("{what} {} is no integer", backslashed(&text)));
    let read = int_text(text.to_str().ok_or_else(refuse)?).map_err(|_| refuse())?;
    read.to_string().parse().map_err(|_| refuse())
}

/// The roots a batch that starts at `first` holds, as texts.
fn roots(first: i64, width: i64) -> Vec<String> {
    (first..first.saturating_add(width))
        .map(|root| root.to_string())
        .collect()
}

/// The first root of each batch: 1, then each `width` further, up to `last`. The iterator makes
/// each start as it is asked for.
///
/// # Errors
///
/// `firsts` refuses a width of zero.
pub(super) fn firsts(last: i64, width: i64) -> Result<impl Iterator<Item = i64>, Stop> {
    if width == 0 {
        return Err(Stop::refused("a batch width of zero"));
    }
    let within = move |first: &i64| {
        (width > 0 && *first <= last) || (width < 0 && *first > last.saturating_add(1))
    };
    Ok(std::iter::successors(Some(1i64), move |first| first.checked_add(width)).take_while(within))
}

/// One root's block of a batch's output: its lines by key in the order they stand, a later
/// line of a key replacing the earlier one's value in place.
#[derive(Default)]
struct Block(Vec<(String, String)>);

impl Block {
    fn get(&self, key: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(held, _)| held == key)
            .map(|(_, value)| value.as_str())
    }

    fn set(&mut self, key: &str, value: &str) {
        match self.0.iter_mut().find(|(held, _)| held == key) {
            Some((_, held)) => value.clone_into(held),
            None => self.0.push((key.to_owned(), value.to_owned())),
        }
    }
}

fn none(value: Option<&str>) -> &str {
    value.unwrap_or("None")
}

/// The profiles a batch wrote: the entries of `directory` named `<profile>-<first>-<id>.profraw`
/// whose `<id>` is hyphen-free. `profiles_of` returns an empty vector where `directory` is absent
/// or names no directory, so that `is_dir(directory)` yields `Ok(false)`.
///
/// # Errors
///
/// `profiles_of` propagates every `is_dir` error, including `PermissionDenied`.
/// If listing `directory` fails, `profiles_of` returns the listing error.
fn profiles_of(directory: &Path, profile: &str, first: i64) -> Result<Vec<PathBuf>, Stop> {
    let opening = format!("{profile}-{first}-");
    let mut found = Vec::new();
    for name in listed(directory)? {
        let id = name
            .as_bytes()
            .strip_prefix(opening.as_bytes())
            .and_then(|rest| rest.strip_suffix(b".profraw"));
        if id.is_some_and(|id| !id.contains(&b'-')) {
            found.push(directory.join(name));
        }
    }
    Ok(found)
}

/// The settings of the manifest that the batches of the profile `name` were given.
///
/// # Errors
///
/// `settings` refuses a file it cannot read and a line without ` = `.
fn settings(scratch: &Path, name: &str) -> Result<Block, Stop> {
    let path = scratch.join("manifests").join(format!("{name}.manifest"));
    let mut manifest = Block::default();
    for line in Text::from(read(&path)?.as_str()).splitlines() {
        let line = line.to_str().expect("UTF-8");
        let (key, value) = line
            .split_once(" = ")
            .ok_or_else(|| Stop::refused(format!("the manifest line {line:?} holds no ` = `")))?;
        manifest.set(key, value);
    }
    Ok(manifest)
}

/// What the run's outputs show beside the passes, as far as they are read: a line for the first
/// bad root of each batch, behind them one for each sweep whose manifest holds another count than
/// the run states, and a line for each violation, each with its line feed.
#[derive(Default)]
struct Found {
    bad: String,
    violations: String,
}

impl Found {
    /// `end` with the lines of `bad` ahead of its own and those of the violations behind
    /// it, so no end of the judgment hides what the run found.
    fn ended(&self, end: Stop) -> Stop {
        if self.bad.is_empty() && self.violations.is_empty() {
            return end;
        }
        let own = if end.named {
            format!("{NAME}: {}\n", end.stderr)
        } else {
            end.stderr
        };
        Stop {
            stderr: format!("{}{own}{}", self.bad, self.violations),
            named: false,
            ..end
        }
    }
}

/// `batches` judges the batches of the run under the directory `scratch` and writes `run.json`,
/// `merge.list` and `violations.txt` there; it returns one line for each profile with the count
/// of its roots that pass. A line of `violations.txt` names a root that ended in a violation, its
/// output and what runs the root again: the run's archive and the manifest that the profile's
/// batches were given. The operands are the scratch directory, the profiles and the
/// recovery profiles, each a list split at white space, the counts of the recovery profiles, of
/// the long profile and of the extent profile, the commit, the build's flags, the last root,
/// the batch width and the archive's build record.
///
/// # Errors
///
/// `batches` ends with exit 2 and one line `measure.sh: <reason>` where the archive was built
/// from another commit, a dirty or untracked tree or other flags, and, at that batch, where a batch
/// wrote another count of nonempty profiles than one, printed other roots than its own, or printed
/// a root's `code`, `terminal`, `counts` or `profile` twice. Where roots are no complete run of
/// their batch's profile, it reads on to the last batch and ends with exit 2 and one such line for
/// the first of them in each batch. A profile of the run whose stated count, that of the recovery
/// profiles, of `cluster-long` or of `cluster-extent`, is not the setting in the manifest its
/// batches were given ends it there too, with one line that names the profile, both values and the
/// manifest. It refuses operands that are no integers, a file it cannot read or
/// write, a build record without its provenance, a manifest line without ` = ` and a manifest
/// without `toolchain`, `build` or `executable`. Each of these ends also names the bad roots and
/// the violations read ahead of it.
pub fn batches(top: &Path, operands: &[OsString; 11]) -> Result<String, Stop> {
    let mut found = Found::default();
    judged(top, operands, &mut found).map_err(|end| found.ended(end))
}

/// The work of [`batches`], whose ends take the lines of `found`.
fn judged(top: &Path, operands: &[OsString; 11], found: &mut Found) -> Result<String, Stop> {
    let [
        scratch,
        profiles,
        recovery,
        restarts,
        long,
        extent,
        commit,
        flags,
        last,
        width,
        build,
    ] = operands;
    let scratch_text = Text::from_os(OsStr::from_bytes(&pure_os(scratch.as_bytes())));
    let scratch_text = utf8(&scratch_text)?;
    let archive = utf8(&Text::from_os(OsStr::from_bytes(&parent_os(
        build.as_bytes(),
    ))))?;
    let scratch = top.join(scratch);
    let (profiles, recovery) = (
        Text::from_os(profiles).split(),
        Text::from_os(recovery).split(),
    );
    let (last, width) = (
        integer(last, "the last root")?,
        integer(width, "the batch width")?,
    );
    let text = |operand: &OsString| Value::String(Text::from_os(operand));
    let record = parse(&read(&top.join(build))?, "the build record")?;
    let provenance = members(&record, &["record", "provenance"])?;
    let revision = members(provenance, &["revision"])?;
    let (dirty, untracked) = (
        members(provenance, &["dirty"])?,
        members(provenance, &["untracked"])?,
    );
    let built_flags =
        get(members(provenance, &["environment"])?, "RUSTFLAGS")?.unwrap_or(&Value::Null);
    let same = equal(revision, &text(commit))
        && equal(dirty, &Value::Bool(false))
        && equal(untracked, &Value::Integer(0u64.into()))
        && equal(built_flags, &text(flags));
    if !same {
        return Err(stop(&format!(
            "the archive was built from {} (dirty {}, untracked {}) with {}",
            utf8(&str_3_9(revision))?,
            utf8(&str_3_9(dirty))?,
            utf8(&str_3_9(untracked))?,
            repr_3_9(built_flags)
        )));
    }
    let mut passes: Vec<(Text, u64)> = Vec::new();
    let mut merged = String::new();
    for profile in &profiles {
        let name = utf8(profile)?;
        passes.retain(|(held, _)| held != profile);
        passes.push((profile.clone(), 0));
        for first in firsts(last, width)? {
            let batch = format!("{name} {first}");
            let out = format!("{scratch_text}/out/{name}-{first}.out");
            let raw = profiles_of(&scratch.join("prof"), &name, first)?;
            let nonempty = match raw.as_slice() {
                [one] => {
                    fs::metadata(one)
                        .map_err(|error| refused(one, &error))?
                        .len()
                        > 0
                }
                _ => false,
            };
            if !nonempty {
                return Err(stop(&format!(
                    "the batch {batch} wrote {} profiles",
                    raw.len()
                )));
            }
            let printed = read(&scratch.join("out").join(format!("{name}-{first}.out")))?;
            let lines = Text::from(printed.as_str()).splitlines();
            let lines: Vec<&str> = lines
                .iter()
                .map(|line| line.to_str().expect("UTF-8"))
                .collect();
            let mut blocks: Vec<(Block, String)> = Vec::new();
            let mut block: Option<Block> = None;
            for line in lines.iter().skip(1) {
                let (key, value) = line.split_once(": ").unwrap_or((line, ""));
                if key == "root" {
                    let mut opened = Block::default();
                    opened.set("root", value);
                    block = Some(opened);
                } else if key == "end" && block.is_some() {
                    blocks.push((block.take().expect("an open block"), value.to_owned()));
                } else if let Some(open) = &mut block {
                    let once = ["code", "terminal", "counts", "profile"].contains(&key);
                    if once && open.get(key).is_some() {
                        let root = open.get("root").unwrap_or_default();
                        return Err(stop(&format!(
                            "the batch {batch}: root {root} prints `{key}` twice"
                        )));
                    }
                    open.set(key, value);
                }
            }
            let expected = roots(first, width);
            let own = blocks.len() == expected.len()
                && blocks.iter().zip(&expected).all(|((block, end), root)| {
                    block.get("root") == Some(root.as_str()) && end == root
                });
            if lines.first() != Some(&"sweep: ready") || block.is_some() || !own {
                let listed: Vec<Value> = expected
                    .iter()
                    .map(|root| Value::String(Text::from(root.as_str())))
                    .collect();
                return Err(stop(&format!(
                    "the batch {batch} printed other roots than {}",
                    repr_3_9(&Value::Array(listed))
                )));
            }
            let mut whole = true;
            for (block, _) in &blocks {
                let (code, counts) = (block.get("code"), block.get("counts"));
                let terminal = block.get("terminal").unwrap_or("");
                let credited = code == Some("0")
                    && counts == Some("true")
                    && terminal.starts_with("complete pass ");
                let complete = code == Some("1")
                    && counts == Some("false")
                    && terminal.starts_with("complete ");
                let root = block.get("root").unwrap_or_default();
                let bad = block.get("profile") != Some(name.as_str()) || !(credited || complete);
                if bad && whole {
                    whole = false;
                    let stated = ["refused", "run", "load"]
                        .iter()
                        .find_map(|key| block.get(key).map(|value| format!("{key}: {value}")));
                    let shown = stated.unwrap_or_else(|| {
                        format!(
                            "code {}, terminal {}, counts {}, profile {}",
                            none(code),
                            Text::from(terminal).repr(),
                            none(counts),
                            none(block.get("profile"))
                        )
                    });
                    found.bad.push_str(&format!(
                        "measure.sh: the batch {batch}: root {root} is no complete run of {name} \
                         ({shown})\n"
                    ));
                }
                if credited {
                    passes.last_mut().expect("the profile's count").1 += 1;
                }
                if terminal.starts_with("complete violation") {
                    found.violations.push_str(&format!(
                        "measure.sh: {name} root {root} ended in a violation ({out}); run it again \
                         with `campaign sim run --archive {archive} --manifest COPY`, where COPY is a \
                         copy of {scratch_text}/manifests/{name}.manifest whose `root` is {root}\n"
                    ));
                }
            }
            let profile_file = raw[0].file_name().expect("a listed entry has a name");
            let profile_file = Text::from_os(profile_file);
            merged.push_str(&format!("{scratch_text}/prof/{}\n", utf8(&profile_file)?));
        }
    }
    let mut counts: Vec<(Text, Text)> = Vec::new();
    let mut count = |profile: Text, value: &OsString| {
        counts.retain(|(held, _)| *held != profile);
        counts.push((profile, Text::from_os(value)));
    };
    for profile in &recovery {
        count(profile.clone(), restarts);
    }
    count(Text::from("cluster-long"), long);
    count(Text::from("cluster-extent"), extent);
    counts.sort_by(|left, right| left.0.cmp(&right.0));
    for (profile, stated) in &counts {
        if !profiles.contains(profile) {
            continue;
        }
        let (name, stated) = (utf8(profile)?, utf8(stated)?);
        let manifest = settings(&scratch, &name)?;
        let held: Vec<String> = stated
            .split(',')
            .map(|setting| setting.split_once('=').map_or(setting, |(key, _)| key))
            .map(|key| format!("{key}={}", none(manifest.get(key))))
            .collect();
        let held = held.join(",");
        if held != stated {
            found.bad.push_str(&format!(
                "measure.sh: the sweep {name} is stated to run under {stated}, and its manifest \
                 {scratch_text}/manifests/{name}.manifest holds {held}\n"
            ));
        }
    }
    if !found.bad.is_empty() {
        return Err(Stop::exit(2, ""));
    }
    let first_profile = profiles
        .first()
        .ok_or_else(|| Stop::refused("the run names no profile"))?;
    let manifest = settings(&scratch, &utf8(first_profile)?)?;
    let stated = |key: &str| {
        manifest
            .get(key)
            .map(|value| Value::String(Text::from(value)))
            .ok_or_else(|| Stop::refused(format!("the manifest states no {key}")))
    };
    let mut sorted = Object::new();
    for (profile, value) in counts {
        sorted.insert(profile, Value::String(value));
    }
    let passed = |profile: &Text| {
        passes
            .iter()
            .find(|(held, _)| held == profile)
            .map(|(_, count)| *count)
    };
    let names = |listed: Vec<&Text>| {
        Value::Array(
            listed
                .into_iter()
                .map(|name| Value::String(name.clone()))
                .collect(),
        )
    };
    let mut run = Object::new();
    run.insert("commit", text(commit));
    run.insert("toolchain", stated("toolchain")?);
    run.insert("flags", text(flags));
    run.insert("build", stated("build")?);
    run.insert("worker", stated("executable")?);
    run.insert("profiles", names(profiles.iter().collect()));
    run.insert(
        "roots",
        Value::String(Text::from(format!("1-{last}").as_str())),
    );
    run.insert("counts", Value::Object(sorted));
    run.insert(
        "no_pass",
        names(
            profiles
                .iter()
                .filter(|profile| passed(profile) == Some(0))
                .collect(),
        ),
    );
    let write = |name: &str, text: &str| {
        let path = scratch.join(name);
        fs::write(&path, text).map_err(|error| refused(&path, &error))
    };
    write("run.json", &json::line(&Value::Object(run)))?;
    write("merge.list", &merged)?;
    write("violations.txt", &found.violations)?;
    let mut printed = String::new();
    for profile in &profiles {
        let count = passed(profile).expect("each profile has a count");
        printed.push_str(&format!(
            "{}: {count} of {last} roots pass\n",
            utf8(profile)?
        ));
    }
    Ok(printed)
}
