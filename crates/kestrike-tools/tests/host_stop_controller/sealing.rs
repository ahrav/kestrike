use std::cell::RefCell;
use std::fs::{self, DirBuilder};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use kestrike_tools::gameday::{Evidence, FILE_LIMIT, ReadError, ends_observation, read_evidence};
use kestrike_tools::host_stop::{Record, read_bytes};
use kestrike_tools::host_stop_controller::{Command, entry};
use kestrike_tools::json::{Text, Value, indented_in_order};

use super::restoring::dumps;
use super::steps::{Step, named_fd};
use super::stop_run::{seconds, time};
use super::{Case, listing, member};
use crate::host_stop_support::{bounds, object, tree, value};

pub(crate) fn held() -> PathBuf {
    tree().join("scripts/gameday-fixtures/held")
}

/// The line `seal` prints on standard error when the signal `name` ends it.
pub(crate) fn seal_signalled(name: &str) -> String {
    format!(
        "host-stop-controller: signal {name} before the seal's mark; this seal wrote no \
         collected.json and the run's marks stand as they were\n"
    )
}

/// `mark_bytes` returns the regular file's bytes and panics if the final path component is a
/// symlink. A pipe at `path` also triggers a panic, even when the pipe has no writer.
pub(crate) fn mark_bytes(path: &Path) -> Vec<u8> {
    read_bytes(path, &Text::from("the mark"), FILE_LIMIT)
        .unwrap_or_else(|refusal| panic!("{}", refusal.message()))
}

/// `indented_one` writes Python's `json.dumps(value, indent=1)` and a newline, with members in
/// document order.
pub(crate) fn indented_one(value: &Value) -> String {
    let mut out = String::new();
    for line in indented_in_order(value).split('\n') {
        let spaces = line.len() - line.trim_start_matches(' ').len();
        out.push_str(&" ".repeat(spaces / 2));
        out.push_str(&line[spaces..]);
        out.push('\n');
    }
    out
}

pub(crate) fn parse(path: &Path) -> Value {
    value(&fs::read_to_string(path).unwrap_or_else(|error| panic!("{}: {error}", path.display())))
}

/// `copy_tree` creates `to` and each directory with mode 0700 and copies each regular file of
/// `from` byte for byte under its own name, skipping each entry `skip` names by its relative path
/// and its descendants before reading its type. A link, a special file or a failed read of a
/// directory, an entry or a type fails the copy.
pub(crate) fn copy_tree(from: &Path, to: &Path, skip: &[&str]) {
    DirBuilder::new()
        .mode(0o700)
        .create(to)
        .unwrap_or_else(|error| panic!("{}: {error}", to.display()));
    copy_under(from, to, Path::new(""), skip);
}

fn copy_under(from: &Path, to: &Path, relative: &Path, skip: &[&str]) {
    let source = from.join(relative);
    let listed =
        fs::read_dir(&source).unwrap_or_else(|error| panic!("{}: {error}", source.display()));
    for entry in listed {
        let entry = entry.unwrap_or_else(|error| panic!("{}: {error}", source.display()));
        let rel = relative.join(entry.file_name());
        if skip.iter().any(|name| rel == Path::new(name)) {
            continue;
        }
        let (source, target) = (from.join(&rel), to.join(&rel));
        let kind = entry
            .file_type()
            .unwrap_or_else(|error| panic!("{}: {error}", source.display()));
        if kind.is_dir() {
            DirBuilder::new()
                .mode(0o700)
                .create(&target)
                .unwrap_or_else(|error| panic!("{}: {error}", target.display()));
            copy_under(from, to, &rel, skip);
        } else if kind.is_file() {
            fs::copy(&source, &target)
                .unwrap_or_else(|error| panic!("{}: {error}", source.display()));
        } else {
            panic!(
                "{} is neither a regular file nor a directory",
                source.display()
            );
        }
    }
}

/// `window_end` returns the held package's run end and `clock_error_seconds`.
pub(crate) fn window_end() -> (f64, f64) {
    let p = parse(&held().join("package.json"));
    let end = seconds(member(member(&p, "run"), "end"));
    (end, seconds(member(&p, "clock_error_seconds")))
}

/// `judged` returns `Err` with the refusal message for `ReadError::Refused` and panics on other
/// read errors.
pub(crate) fn judged(root: &Path) -> Result<Evidence, String> {
    read_evidence(root, FILE_LIMIT, &bounds()).map_err(|error| match error {
        ReadError::Refused(refusal) => refusal.message().to_string(),
        other => panic!("{other:?} is a refusal"),
    })
}

pub(crate) fn ends(evidence: &Evidence) -> bool {
    let restoration = evidence
        .file("injection/restoration.json")
        .expect("the loaded copy holds a restoration");
    ends_observation(evidence.package(), Some(member(restoration, "time")))
}

pub(crate) fn marks_in(root: &Path) -> Vec<String> {
    listing(&root.join("injection"))
}

pub(crate) fn standing_marks(root: &Path) -> Vec<String> {
    marks_in(root)
        .into_iter()
        .filter(|name| name != "collected.json")
        .map(|name| format!("injection/{name}"))
        .collect()
}

/// Whether `step` syncs the file or the directory at `path`.
pub(crate) fn syncs_at(step: &Step<'_>, path: &Path) -> bool {
    match step {
        Step::Fsync(fd) => named_fd(*fd) == path,
        Step::FsyncDirectory(synced) => synced == path,
        _ => false,
    }
}

impl Case {
    /// Moves the plane's clock forward to `at`; a clock at or past `at` stays.
    pub(crate) fn advance_to(&self, at: f64) {
        let mut plane = self.plane.borrow_mut();
        plane.t = plane.t.max(at);
    }

    /// A copy of the held fixture without its `injection/`, which holds this case's marks in its
    /// place. `records` updates the first row of each named shard's record file and `versions`
    /// adds rows to it, sorted by time, and `coverage.json` counts the rows each file then holds.
    pub(crate) fn copy(
        &self,
        records: &[(&str, Value)],
        versions: &[(&str, Vec<Value>)],
    ) -> PathBuf {
        let root = self.scratch.0.join("judged");
        copy_tree(&held(), &root, &["injection"]);
        copy_tree(
            &self.evidence.join("injection"),
            &root.join("injection"),
            &[],
        );
        let mut shards: Vec<&str> = records.iter().map(|(shard, _)| *shard).collect();
        shards.extend(versions.iter().map(|(shard, _)| *shard));
        shards.sort_unstable();
        shards.dedup();
        for shard in shards {
            let path = root.join(format!("records/{shard}.jsonl"));
            let text = fs::read_to_string(&path).expect("a record file reads");
            let mut rows: Vec<Value> = text.lines().map(value).collect();
            for (_, change) in records.iter().filter(|(named, _)| *named == shard) {
                let Value::Object(first) = &mut rows[0] else {
                    panic!("a record row is an object")
                };
                for (key, member) in object(change.clone()).iter() {
                    first.insert(key.clone(), member.clone());
                }
            }
            for (_, added) in versions.iter().filter(|(named, _)| *named == shard) {
                rows.extend(added.iter().cloned());
            }
            rows.sort_by(|a, b| time(a).total_cmp(&time(b)));
            let lines: String = rows.iter().map(|row| format!("{}\n", dumps(row))).collect();
            fs::write(&path, lines).expect("a record file is written");
            let mut coverage = parse(&root.join("coverage.json"));
            let count = value(&rows.len().to_string());
            let key = format!("records/{shard}.jsonl");
            super::set(&mut coverage, &[key.as_str(), "lines"], count);
            fs::write(root.join("coverage.json"), indented_one(&coverage)).expect("written");
        }
        root
    }

    /// Runs `seal` over `root`, asserts that it made no call, and returns its exit code.
    pub(crate) fn seal_at(&mut self, root: &Path) -> u8 {
        let command = Command::Seal {
            operator: self.write_operator(),
            evidence: root.as_os_str().to_owned(),
        };
        let mut record = Record::new(self.delivered);
        let (calls, envs) = (self.log().len(), self.plane.borrow().envs.len());
        let code = self.in_context_on(&mut record, |cx| entry(&command, cx));
        assert_eq!(
            (self.log().len(), self.plane.borrow().envs.len()),
            (calls, envs),
            "the seal makes no call"
        );
        code
    }

    /// Runs `restore` over `root` with `reviewed` and returns its exit code.
    pub(crate) fn restore_at(&mut self, root: &Path, reviewed: Option<&Path>) -> u8 {
        self.plane.borrow_mut().deadline = None;
        let command = Command::Restore {
            operator: self.write_operator(),
            evidence: root.as_os_str().to_owned(),
            reviewed: reviewed.map(Path::to_path_buf),
        };
        let mut record = Record::new(self.delivered);
        self.in_context_on(&mut record, |cx| entry(&command, cx))
    }
}

impl Case {
    /// Seals the copy at `root` once the run window has ended and returns the judge's load of it,
    /// which admits the sealed copy.
    pub(crate) fn sealed_load(&mut self, root: &Path) -> Evidence {
        self.advance_to(window_end().0 + 30.0);
        assert_eq!(self.seal_at(root), 0, "{}", self.output());
        judged(root).unwrap_or_else(|reason| panic!("{reason}\n{}", self.output()))
    }

    /// [`Case::sealed_load`] over a copy that holds the held fixture's collections unchanged.
    pub(crate) fn judge(&mut self) -> (PathBuf, Evidence) {
        let root = self.copy(&[], &[]);
        let evidence = self.sealed_load(&root);
        (root, evidence)
    }

    /// Starts the target once the run window has ended and restores it, so the restoration ends no
    /// observation.
    pub(crate) fn restore_after_the_run_window(&mut self, initializing: usize) {
        let end = window_end().0;
        self.advance_to(end + 20.0);
        self.start_target(initializing);
        assert_eq!(self.restore(None), 0, "{}", self.output());
        assert!(
            time(&self.marks()["restoration"]) > end,
            "{:?}",
            self.marks()
        );
    }

    /// An unsealed copy of a clean run restored after the run window.
    pub(crate) fn restored_copy(&mut self) -> PathBuf {
        assert_eq!(self.run(), 0, "{}", self.output());
        self.restore_after_the_run_window(0);
        self.copy(&[], &[])
    }

    /// A seal of `root` exits 2 and prints `reason`, with no call made and the marks of
    /// `root/injection` as they stood.
    pub(crate) fn assert_seal_refused(&mut self, root: &Path, reason: &str) {
        let (calls, before, seen) = (self.log().len(), marks_in(root), self.output().len());
        assert_eq!(self.seal_at(root), 2, "{}", self.output());
        let output = self.output();
        assert!(
            output[seen..].contains(reason),
            "{reason:?} in {}",
            &output[seen..]
        );
        assert_eq!(
            (self.log().len(), marks_in(root)),
            (calls, before),
            "{output}"
        );
    }

    /// The relative path of each file under `root` that the seal's reader starts to read, in
    /// order, shared with the plant that records them. A read that fails at its open or before its
    /// sync stands in the list too.
    pub(crate) fn reads_under(&self, root: &Path) -> Rc<RefCell<Vec<String>>> {
        let read = Rc::new(RefCell::new(Vec::new()));
        let (seen, root) = (Rc::clone(&read), root.to_path_buf());
        self.plant(Box::new(move |_, step| {
            if let Step::Read(path) = step
                && let Ok(rel) = path.strip_prefix(&root)
            {
                seen.borrow_mut().push(rel.to_string_lossy().into_owned());
            }
            None
        }));
        read
    }
}

impl Case {
    /// Each file step under `root` in order, shared with the plant that records them: `file <rel>`
    /// for a file's sync, `directory <rel>` for a directory's, the root as an empty `<rel>`, and
    /// `link <name>` for a mark's link.
    pub(crate) fn steps_under(&self, root: &Path) -> Rc<RefCell<Vec<String>>> {
        let steps = Rc::new(RefCell::new(Vec::new()));
        let (seen, root) = (Rc::clone(&steps), root.to_path_buf());
        self.plant(Box::new(move |_, step| {
            let relative = |path: &Path| {
                path.strip_prefix(&root)
                    .ok()
                    .map(|rel| rel.to_string_lossy().into_owned())
            };
            let shown = match step {
                Step::Fsync(fd) => relative(&named_fd(*fd))
                    .filter(|rel| !rel.ends_with("(deleted)"))
                    .map(|rel| format!("file {rel}")),
                Step::FsyncDirectory(path) => relative(path).map(|rel| format!("directory {rel}")),
                Step::Link(name) => Some(format!("link {}", name.to_string_lossy())),
                _ => None,
            };
            if let Some(shown) = shown {
                seen.borrow_mut().push(shown);
            }
            None
        }));
        steps
    }
}
