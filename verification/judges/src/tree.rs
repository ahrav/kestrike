use std::collections::BTreeMap;
use std::fs::{self, DirBuilder, File};
use std::io::{Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::Instant;

use sha2::{Digest, Sha256};

use crate::ledger::{self, Mutant};
use crate::phase::{self, Clock, Context, Phase, Sink, Status};
use crate::{Judged, Outcome, Verdict, refuse};

pub fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

pub fn input(path: &str) -> bool {
    path.starts_with("crates/")
        || path.starts_with(".cargo/")
        || path == "Cargo.toml"
        || path == "Cargo.lock"
}

pub fn relative(path: &str) -> bool {
    let path = Path::new(path);
    !path.as_os_str().is_empty()
        && path
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
}

fn copy_one(root: &Path, tree: &Path, path: &str) -> Judged<String> {
    let fail = |error: std::io::Error| refuse(format!("copying {path}: {error}"));
    let (from, to) = (root.join(path), tree.join(path));
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent).map_err(fail)?;
    }
    let meta = fs::symlink_metadata(&from).map_err(fail)?;
    if meta.file_type().is_symlink() {
        let target = fs::read_link(&from).map_err(fail)?;
        symlink(&target, &to).map_err(fail)?;
        return Ok(sha256(target.as_os_str().as_encoded_bytes()));
    }
    let mut file = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&from)
        .map_err(fail)?;
    let opened = file.metadata().map_err(fail)?;
    if !opened.is_file() {
        return Err(refuse(format!("{path} is no regular file or link")));
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).map_err(fail)?;
    let mut copy = File::options()
        .write(true)
        .create_new(true)
        .mode(opened.permissions().mode() & 0o777)
        .open(&to)
        .map_err(fail)?;
    copy.write_all(&bytes).map_err(fail)?;
    Ok(sha256(&bytes))
}

fn git(args: &[&str], cwd: &Path, context: &Context, seconds: u64) -> Judged<Vec<u8>> {
    let argv: Vec<String> = ["git"]
        .iter()
        .chain(args)
        .map(|word| word.to_string())
        .collect();
    let name = format!("git-{}", args[0]);
    let step = Phase {
        name: &name,
        argv: &argv,
        cwd,
        env: &[],
        seconds,
        sink: Sink::Pipe,
    };
    let status = phase::run(&step, context, &mut Clock::default())?;
    let out = ledger::read(&phase::file(context.dir, &name, "out"))?;
    match status {
        Status::Exited(0) => Ok(out),
        status => {
            let err = ledger::text(&phase::file(context.dir, &name, "err")).unwrap_or_default();
            let code = crate::verdict::ended(&format!("copy's {name}"), status)?;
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
    pub probe: u64,
    pub until: Instant,
}

impl Copier<'_> {
    fn seconds(&self) -> Judged<u64> {
        let left = self
            .until
            .saturating_duration_since(Instant::now())
            .as_secs();
        match self.context.stop.load(Ordering::SeqCst) {
            0 if left > 0 => Ok(left.min(self.probe)),
            0 => Err(Verdict::new(
                Outcome::Incomplete,
                "the tree copy reached its deadline (124)",
            )),
            signal => Err(Verdict::new(
                Outcome::Incomplete,
                format!(
                    "the tree copy was stopped by signal {signal} ({})",
                    128 + signal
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
        let tree = self.context.dir.join("tree");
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
            if path == last {
                continue;
            }
            last = path;
            self.seconds()?;
            let digest = copy_one(root, &tree, path)?;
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
    let mut parent = tree.to_path_buf();
    for part in Path::new(&mutant.path)
        .parent()
        .into_iter()
        .flat_map(Path::components)
    {
        parent.push(part);
        if !fs::symlink_metadata(&parent).is_ok_and(|meta| meta.is_dir()) {
            return Err(refuse(format!(
                "the mutant's path {} passes through a link or no directory",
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
    let count = (0..text.len())
        .filter(|&at| text.is_char_boundary(at) && text[at..].starts_with(&mutant.old))
        .count();
    if mutant.old.is_empty() || count != 1 {
        return Err(refuse(format!(
            "the mutant's old text occurs {count} times in {}",
            mutant.path
        )));
    }
    let changed = text.replacen(&mutant.old, &mutant.new, 1);
    fs::write(&target, changed).map_err(|error| refuse(format!("{}: {error}", target.display())))
}
