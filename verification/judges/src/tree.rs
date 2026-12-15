use std::collections::BTreeMap;
use std::fs::{self, DirBuilder, File};
use std::io::{Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::Instant;

use sha2::{Digest, Sha256};

use crate::ledger::{self, Mutant};
use crate::phase::{self, Clock, Context, Phase, Sink, Status};
use crate::{Judged, Outcome, Verdict, refuse};

pub fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

const CHUNK: usize = 1 << 20;

/// The records that grading itself rewrites; every other tracked file the copy holds is an input
/// of the receipt's key.
pub const REWRITTEN: [&str; 2] = ["verification/ledger.json", "verification/CLAIM.md"];

pub fn input(path: &str) -> bool {
    !REWRITTEN.contains(&path)
}

pub fn relative(path: &str) -> bool {
    let path = Path::new(path);
    !path.as_os_str().is_empty()
        && path
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
}

/// `copy_one` calls `check` before each read of up to `CHUNK` bytes and returns the sha256 of
/// the bytes it wrote. `copy_one` rejects tracked symbolic links.
pub(crate) fn copy_one(
    root: &Path,
    tree: &Path,
    path: &str,
    check: &dyn Fn() -> Judged<u64>,
) -> Judged<String> {
    let fail = |error: std::io::Error| refuse(format!("copying {path}: {error}"));
    let (from, to) = (root.join(path), tree.join(path));
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent).map_err(fail)?;
    }
    let meta = fs::symlink_metadata(&from).map_err(fail)?;
    if meta.file_type().is_symlink() {
        return Err(refuse(format!("{path} is a tracked symbolic link")));
    }
    let mut file = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&from)
        .map_err(fail)?;
    let opened = file.metadata().map_err(fail)?;
    if !opened.is_file() {
        return Err(refuse(format!("{path} is no regular file")));
    }
    let mut copy = File::options()
        .write(true)
        .create_new(true)
        .mode(opened.permissions().mode() & 0o777)
        .open(&to)
        .map_err(fail)?;
    let (mut hasher, mut chunk) = (Sha256::new(), vec![0u8; CHUNK]);
    loop {
        check()?;
        let read = match file.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(fail(error)),
        };
        copy.write_all(&chunk[..read]).map_err(fail)?;
        hasher.update(&chunk[..read]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

/// The copy's Git steps read the repository's own configuration alone.
pub const GIT_ENV: [(&str, &str); 2] = [
    ("GIT_CONFIG_GLOBAL", "/dev/null"),
    ("GIT_CONFIG_NOSYSTEM", "1"),
];

pub(crate) fn git(args: &[&str], cwd: &Path, context: &Context, seconds: u64) -> Judged<Vec<u8>> {
    let argv: Vec<String> = ["git"]
        .iter()
        .chain(args)
        .map(|word| word.to_string())
        .collect();
    let name = format!("git-{}", args[0]);
    let env: Vec<(String, String)> = GIT_ENV
        .iter()
        .map(|(key, value)| (key.to_string(), value.to_string()))
        .collect();
    let step = Phase {
        name: &name,
        argv: &argv,
        program: None,
        cwd,
        env: &env,
        seconds,
        sink: Sink::Pipe,
    };
    let status = phase::run(&step, context, &mut Clock::default())?;
    match status {
        Status::Exited(0) => ledger::read(&phase::file(context.dir, &name, "out")),
        status => {
            let code = crate::verdict::ended(&format!("copy's {name}"), status)?;
            let err = ledger::text(&phase::file(context.dir, &name, "err")).unwrap_or_default();
            Err(refuse(format!(
                "{} exited {code}: {}",
                argv.join(" "),
                err.lines().next().unwrap_or("")
            )))
        }
    }
}

pub struct Copied {
    pub tree: PathBuf,
    pub inputs: BTreeMap<String, String>,
}

pub struct Copier<'a> {
    pub context: Context<'a>,
    pub scratch: &'a Path,
    pub probe: u64,
    pub until: Instant,
}

impl Copier<'_> {
    pub fn stopped(&self) -> Option<i32> {
        match self.context.stop.load(Ordering::SeqCst) {
            0 if self
                .until
                .saturating_duration_since(Instant::now())
                .as_secs()
                > 0 =>
            {
                None
            }
            0 => Some(124),
            signal => Some(128 + signal),
        }
    }

    fn seconds(&self) -> Judged<u64> {
        let left = self
            .until
            .saturating_duration_since(Instant::now())
            .as_secs();
        match self.stopped() {
            None if left > 0 => Ok(left.min(self.probe)),
            None | Some(124) => Err(Verdict::new(
                Outcome::Incomplete,
                "the tree copy reached its deadline (124)",
            )),
            Some(code) => Err(Verdict::new(
                Outcome::Incomplete,
                format!(
                    "the tree copy was stopped by signal {} ({code})",
                    code - 128
                ),
            )),
        }
    }

    pub fn copy(&self, root: &Path) -> Judged<Copied> {
        let top = git(
            &["rev-parse", "--show-cdup"],
            root,
            &self.context,
            self.seconds()?,
        )?;
        if top != b"\n" {
            return Err(refuse("the root is not the top of its Git work tree"));
        }
        let listed = git(
            &["ls-files", "-z", "--cached"],
            root,
            &self.context,
            self.seconds()?,
        )?;
        let tree = self.scratch.join("tree");
        DirBuilder::new()
            .mode(0o700)
            .create(&tree)
            .map_err(|error| refuse(format!("{}: {error}", tree.display())))?;
        let mut inputs = BTreeMap::new();
        let mut last = "";
        for path in listed
            .split(|byte| *byte == 0)
            .filter(|path| !path.is_empty())
        {
            let path =
                std::str::from_utf8(path).map_err(|_| refuse("a tracked path is not UTF-8"))?;
            if !relative(path) {
                return Err(refuse(format!("the tracked path {path} leaves the tree")));
            }
            if path == "target" || path.starts_with("target/") {
                return Err(refuse(format!(
                    "the tracked path {path} stands in the build's target directory"
                )));
            }
            if path == last {
                continue;
            }
            last = path;
            let digest = copy_one(root, &tree, path, &|| self.seconds())?;
            if input(path) {
                inputs.insert(path.to_owned(), digest);
            }
        }
        if inputs.is_empty() {
            return Err(refuse("the tree holds no input of the lane"));
        }
        Ok(Copied { tree, inputs })
    }

    pub fn index(&self, tree: &Path) -> Judged<()> {
        git(&["init", "--quiet"], tree, &self.context, self.seconds()?)?;
        git(
            &["add", "--force", "--all"],
            tree,
            &self.context,
            self.seconds()?,
        )?;
        Ok(())
    }
}

pub fn mutate(tree: &Path, mutant: &Mutant) -> Judged<()> {
    if !relative(&mutant.path) || mutant.old == mutant.new {
        return Err(refuse(format!(
            "the mutant of {} is malformed",
            mutant.path
        )));
    }
    let target = tree.join(&mutant.path);
    let mut walked = tree.to_path_buf();
    for part in Path::new(&mutant.path).components() {
        walked.push(part);
        let linked = fs::symlink_metadata(&walked).is_ok_and(|meta| meta.file_type().is_symlink());
        if linked {
            return Err(refuse(format!(
                "the mutant's path {} passes through a symbolic link",
                mutant.path
            )));
        }
    }
    let regular = fs::symlink_metadata(&target).is_ok_and(|meta| meta.file_type().is_file());
    if !regular {
        return Err(refuse(format!(
            "the mutant's path {} is no regular file of the tree",
            mutant.path
        )));
    }
    let text = ledger::text(&target)?;
    let old = mutant.old.as_str();
    let first = (!old.is_empty()).then(|| text.find(old)).flatten();
    let again = first.and_then(|at| {
        let step = text[at..].chars().next().map_or(1, char::len_utf8);
        text[at + step..].find(old)
    });
    let Some(at) = first.filter(|_| again.is_none()) else {
        let count = if first.is_none() {
            "0 times"
        } else {
            "twice or more"
        };
        return Err(refuse(format!(
            "the mutant's old text occurs {count} in {}",
            mutant.path
        )));
    };
    let changed = [&text[..at], mutant.new.as_str(), &text[at + old.len()..]].concat();
    fs::write(&target, changed).map_err(|error| refuse(format!("{}: {error}", target.display())))
}
