//! The judgment of a measured run's batches. Every root block that an `end:` line closes must
//! be a complete run of the batch's scheduled profile, credited or not, and a `root:` line
//! replaces a block that is still open. The run's files are written only behind
//! the last batch, so a stopped measurement leaves none of them.
//!
//! NOT KEPT: over a scratch directory that holds the three files of an earlier judgment and a
//! manifest of `cluster-extent` that states `same_time = 400` under the operand
//! `same_time=800`, the judgment ends with 2, writes nothing and removes nothing, so the three
//! files of the earlier judgment stand behind it.
//!
//! Two comparisons hold the counts that the run's record states for a name among the run's
//! profiles. Each count `key=value` is compared with the line `key = value` of the manifest that
//! stands at `manifests/<name>.manifest` of the scratch directory when the judgment reads it,
//! once. And each count that the worker prints for a root (`DECLARED`) is compared with the
//! line `declared_<key>` of each root of each of the name's batches, which the worker writes
//! from the manifest it ran the root under: of the script's counts, `turns` of `cluster-long`
//! and `same_time` of `cluster-extent`. The judgment ends where the two sides of a comparison
//! differ. The other counts, `restarts` of a recovery sweep and `records` and `bytes` of
//! `cluster-long`, are compared with the file behind the batches alone, so the judgment does
//! not see a batch that ran from another manifest with another value of one of them, or a file
//! that was another one while the batches ran. A count for a name outside the run's profiles is
//! the operand as stated, compared with nothing.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use crate::json::{self, Object, Value};
use crate::paths::pure_os;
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

/// The lines of the manifest at `path` by key, a later line of a key replacing the earlier one's
/// value.
///
/// # Errors
///
/// `manifest` refuses a file it cannot read and a line without ` = `.
fn manifest(path: &Path) -> Result<Block, Stop> {
    let mut manifest = Block::default();
    for line in Text::from(read(path)?.as_str()).splitlines() {
        let line = line.to_str().expect("UTF-8");
        let (key, value) = line
            .split_once(" = ")
            .ok_or_else(|| Stop::refused(format!("the manifest line {line:?} holds no ` = `")))?;
        manifest.set(key, value);
    }
    Ok(manifest)
}

/// Compares the counts `stated`, an operand of `key=value` settings joined by commas, with the
/// manifest `given` of the sweep `name`, the file that stood at `path` when the judgment read it.
///
/// # Errors
///
/// `compared` ends with exit 2 and one line that names the sweep, the key, the manifest's value,
/// the setting and the manifest where the manifest states another value for a key, or none. A
/// line feed in the spelling of the scratch directory stands in that line as it is. It refuses
/// a setting without `=`.
fn compared(name: &str, stated: &str, given: &Block, path: &str) -> Result<(), Stop> {
    for setting in stated.split(',') {
        let (key, value) = setting.split_once('=').ok_or_else(|| {
            Stop::refused(format!("the count {setting:?} of {name} names no key"))
        })?;
        let ran = given.get(key);
        if ran != Some(value) {
            let ran = ran.map_or_else(|| format!("no {key}"), |ran| format!("{key} = {ran}"));
            return Err(stop(&format!(
                "the manifest of the sweep {name} states {ran} where the run states {setting} \
                 ({path})"
            )));
        }
    }
    Ok(())
}

/// The counts that the worker prints for each root: the line `declared_<key>` of a root's block
/// states the count `<key>` of the manifest that the root ran under.
const DECLARED: [&str; 3] = ["turns", "same_time", "no_progress"];

/// Whether `key` opens the line of a root's block that states a count of [`DECLARED`].
fn declares(key: &str) -> bool {
    key.strip_prefix("declared_")
        .is_some_and(|count| DECLARED.contains(&count))
}

/// Compares each count of `stated`, the operand of a counted sweep, that the worker prints for a
/// root ([`DECLARED`]) with that line of `block`, a root of the batch `batch` of the sweep. A
/// count of another key, and a setting without `=`, compare nothing here.
///
/// # Errors
///
/// `declared` ends with exit 2 and one line that names the batch, the root, the root's value and
/// the setting where the root's block states another value for the key, or none.
fn declared(batch: &str, block: &Block, stated: &str) -> Result<(), Stop> {
    for setting in stated.split(',') {
        let Some((key, value)) = setting.split_once('=') else {
            continue;
        };
        if !DECLARED.contains(&key) {
            continue;
        }
        let ran = block.get(&format!("declared_{key}"));
        if ran != Some(value) {
            let root = block.get("root").unwrap_or_default();
            let ran = ran.map_or_else(|| format!("no {key}"), |ran| format!("{key} = {ran}"));
            return Err(stop(&format!(
                "the batch {batch}: root {root} declares {ran} where the run states {setting}"
            )));
        }
    }
    Ok(())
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

/// `batches` judges the batches of the run under the directory `scratch` and writes `run.json`,
/// `merge.list` and `violations.txt` there; it returns one line for each profile with the count
/// of its roots that pass. The operands are the scratch directory, the profiles and the
/// recovery profiles, each a list split at white space, the counts of the recovery profiles, of
/// the long profile and of the extent profile, the commit, the build's flags, the last root,
/// the batch width and the archive's build record.
///
/// # Errors
///
/// `batches` ends with exit 2 and one line `measure.sh: <reason>` where the archive was built
/// from another commit, a dirty or untracked tree or other flags, where a batch wrote another
/// count of nonempty profiles than one, printed other roots than its own, printed a root's
/// `code`, `terminal`, `counts` or `profile` twice, or holds a root that is no complete run of
/// the batch's profile, where a root of a profile that the record states a count for printed
/// `declared_turns`, `declared_same_time` or `declared_no_progress` twice, or printed such a
/// count with another value than the record states for that profile, or not at
/// all, and where the manifest of a profile of the run states another value, or
/// none, for a count that the record states for that profile. It refuses operands that are no
/// integers, a file it cannot read or write, a build record without its provenance, a count of
/// such a profile without `=`, a manifest line without ` = ` and a manifest without
/// `toolchain`, `build` or `executable`.
pub fn batches(top: &Path, operands: &[OsString; 11]) -> Result<String, Stop> {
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
    let mut counts: Vec<(Text, &OsString)> = Vec::new();
    let mut count = |profile: Text, operand| {
        counts.retain(|(held, _)| *held != profile);
        counts.push((profile, operand));
    };
    for profile in &recovery {
        count(profile.clone(), restarts);
    }
    count(Text::from("cluster-long"), long);
    count(Text::from("cluster-extent"), extent);
    counts.sort_by(|left, right| left.0.cmp(&right.0));
    let mut passes: Vec<(Text, u64)> = Vec::new();
    let (mut merged, mut violations) = (String::new(), String::new());
    for profile in &profiles {
        let name = utf8(profile)?;
        // The operand that the record states for the profile, where it states one.
        let counted = counts.iter().find(|(held, _)| held == profile);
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
                    // A root of a counted profile prints each count it ran under once: a second
                    // line would replace the first ahead of the comparison with the record's count.
                    let once = ["code", "terminal", "counts", "profile"].contains(&key)
                        || (counted.is_some() && declares(key));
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
                if block.get("profile") != Some(name.as_str()) || !(credited || complete) {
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
                    return Err(stop(&format!(
                        "the batch {batch}: root {root} is no complete run of {name} ({shown})"
                    )));
                }
                if let Some((_, operand)) = counted {
                    declared(&batch, block, &utf8(&Text::from_os(operand))?)?;
                }
                if credited {
                    passes.last_mut().expect("the profile's count").1 += 1;
                }
                if terminal.starts_with("complete violation") {
                    violations.push_str(&format!(
                        "measure.sh: {name} root {root} ended in a violation ({out}); triage it \
                         through the supervisor's sweep\n"
                    ));
                }
            }
            let profile_file = raw[0].file_name().expect("a listed entry has a name");
            let profile_file = Text::from_os(profile_file);
            merged.push_str(&format!("{scratch_text}/prof/{}\n", utf8(&profile_file)?));
        }
    }
    let first_profile = profiles
        .first()
        .ok_or_else(|| Stop::refused("the run names no profile"))?;
    let manifest_of = |profile: &str| {
        manifest(
            &scratch
                .join("manifests")
                .join(format!("{profile}.manifest")),
        )
    };
    let manifest = manifest_of(&utf8(first_profile)?)?;
    let stated = |key: &str| {
        manifest
            .get(key)
            .map(|value| Value::String(Text::from(value)))
            .ok_or_else(|| Stop::refused(format!("the manifest states no {key}")))
    };
    // A name among the run's profiles has a manifest in the scratch directory. Each manifest is
    // read once: the first profile's stands read, and each other counted name stands once among
    // the counts. A count of a name outside the run has no manifest to be compared with.
    for (profile, operand) in &counts {
        if profiles.contains(profile) {
            let name = utf8(profile)?;
            let path = format!("{scratch_text}/manifests/{name}.manifest");
            let operand = utf8(&Text::from_os(operand))?;
            let read;
            let given = if profile == first_profile {
                &manifest
            } else {
                read = manifest_of(&name)?;
                &read
            };
            compared(&name, &operand, given, &path)?;
        }
    }
    let mut sorted = Object::new();
    for (profile, operand) in counts {
        sorted.insert(profile, text(operand));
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
    write("violations.txt", &violations)?;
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
