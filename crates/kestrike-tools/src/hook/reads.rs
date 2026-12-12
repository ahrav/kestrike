//! The Git reads of one ref line, each in the push's environment, and the two pure functions they feed:
//! the remote-tracking refs a destination selects, and the ignore spans of Rust source.

use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::process::Output;

use crate::environ::Environ;
use crate::git::{self as library, GitError, is_object_id};
use crate::rust_text::{FUNCTION, IGNORE};
use crate::text::{Text, strip_str, words};

use super::members::{Members, link_inputs, verus_sources};
use super::table::LINKS_REGISTRY;
use super::{Check, Failure, argument, form};

/// `null_id` holds for the null object id of either object format, 40 or 64 zeros: the local id of a
/// deleted ref and the remote id of a new one.
pub(super) fn null_id(id: &Text) -> bool {
    id.to_str()
        .is_some_and(|id| matches!(id.len(), 40 | 64) && id.bytes().all(|digit| digit == b'0'))
}

/// A probe the caller runs once each Git read of the plan returns; `Err` carries the exit code of the
/// push, which ends as [`Failure::Cancelled`].
pub type Probe = fn() -> Result<(), u8>;

/// `Reads` is the environment of a plan's Git reads and the probe that runs once each read returns.
#[derive(Clone, Copy)]
pub(super) struct Reads<'a> {
    pub(super) environ: &'a Environ,
    pub(super) probe: Probe,
}

/// `probed` runs the probe of `reads` after `read` returned, and then gives `read`'s result, so a probe
/// that reports `Err` ends the plan before the result is used and before any later read starts.
fn probed<T>(reads: Reads<'_>, read: Result<T, GitError>) -> Result<T, Failure> {
    (reads.probe)().map_err(Failure::Cancelled)?;
    Ok(read?)
}

/// `git` is the library's read of Git's UTF-8 output, followed by the probe.
pub(super) fn git<S: AsRef<OsStr>>(reads: Reads<'_>, args: &[S]) -> Result<String, Failure> {
    probed(reads, library::git(reads.environ, args))
}

/// `output` is the library's run of Git that returns its output whatever its status, followed by the
/// probe.
fn output<S: AsRef<OsStr>>(reads: Reads<'_>, args: &[S]) -> Result<Output, Failure> {
    probed(reads, library::output(reads.environ, args))
}

/// `blob_bytes` is the library's batch read of objects, followed by the probe.
pub(super) fn blob_bytes(
    reads: Reads<'_>,
    names: &[String],
) -> Result<Vec<Option<Vec<u8>>>, Failure> {
    probed(reads, library::blob_bytes(reads.environ, names))
}

/// `revision` is `commit` followed by `suffix`, as one Git argument.
fn revision(commit: &Text, suffix: &str) -> OsString {
    let mut revision = argument(commit);
    revision.push(suffix);
    revision
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Entry {
    Blob,
    Link,
    Tree,
    Submodule,
}

/// `entries` lists the entry of each of the distinct `paths` in the tree of `commit` with one
/// `git ls-tree`, which reads the trees on the way to each path. Each path goes to Git as
/// `:(literal)<path>`, so a path that starts with `:` is read as a name. The answer for a path is `None`
/// where the listing holds no record for it, as for a path the tree lacks and for a tree that holds
/// another path of `paths`. A submodule entry retains its kind even when the named object is absent. For a tree that holds another path of `paths` Git lists each entry below the tree, and
/// `entries` passes over the records of the entries that `paths` leaves out. The listing starts with
/// [`AS_WRITTEN`], so Git on macOS asks for each path in the spelling the batch read's name has. The
/// listing preserves path bytes. `entries` compares each record's path with `paths` byte for byte and
/// skips a record below a requested path only if the record's own path is unrequested, regardless of
/// its encoding.
///
/// # Errors
///
/// A listing that exits nonzero, as it does where this clone lacks `commit` or a tree on the way to a
/// path, is [`Failure::Git`] with the command, which names `commit` and each path, and Git's error. A
/// listing is [`Failure::Form`] unless each of its records ends in a NUL and is a mode, a kind and a
/// full object id, a tab and a path, the mode and the kind those of a blob, a tree or a submodule, and
/// the path one of `paths`, each at most once, or a path below one of `paths`. Git that cannot start or
/// a recorded signal ends the plan.
fn entries(reads: Reads<'_>, commit: &Text, paths: &[&str]) -> Result<Vec<Option<Entry>>, Failure> {
    let mut args: Vec<OsString> = AS_WRITTEN.map(OsString::from).to_vec();
    args.extend([
        "ls-tree".into(),
        "-z".into(),
        "--full-tree".into(),
        argument(commit),
        "--".into(),
    ]);
    args.extend(paths.iter().map(|path| format!("{LITERAL}{path}").into()));
    let shown = output(reads, &args)?;
    if !shown.status.success() {
        return Err(library::failed(&args, &shown.stderr).into());
    }
    let listed = shown.stdout;
    let other = || form("ls-tree", commit, &String::from_utf8_lossy(&listed));
    let mut found = vec![None; paths.len()];
    let records: Vec<&[u8]> = match listed.strip_suffix(b"\0") {
        Some(records) => records.split(|byte| *byte == 0).collect(),
        None if listed.is_empty() => Vec::new(),
        None => return Err(other()),
    };
    for record in records {
        let tab = record.iter().position(|byte| *byte == b'\t');
        let (meta, name) = record.split_at(tab.ok_or_else(other)?);
        let (meta, name) = (str::from_utf8(meta).map_err(|_| other())?, &name[1..]);
        let fields: Vec<&str> = meta.split(' ').collect();
        let entry = match fields.as_slice() {
            ["100644" | "100755", "blob", id] if is_object_id(id) => Entry::Blob,
            ["120000", "blob", id] if is_object_id(id) => Entry::Link,
            ["040000", "tree", id] if is_object_id(id) => Entry::Tree,
            ["160000", "commit", id] if is_object_id(id) => Entry::Submodule,
            _ => return Err(other()),
        };
        let at = paths.iter().position(|path| path.as_bytes() == name);
        let below = |path: &&str| {
            name.strip_prefix(path.as_bytes())
                .is_some_and(|rest| rest.starts_with(b"/"))
        };
        match at.map(|at| &mut found[at]) {
            Some(slot @ None) => *slot = Some(entry),
            None if paths.iter().any(below) => {}
            _ => return Err(other()),
        }
    }
    Ok(found)
}

/// `holds` holds where [`entries`] gives a blob or a tree for `path` at `commit`, whether or not this
/// clone holds the blob's bytes. Git omits paths beneath files, symlinks, and submodules from the
/// listing, so `holds` returns `false` for those paths. `holds` propagates errors from [`entries`].
pub(super) fn holds(reads: Reads<'_>, commit: &Text, path: &str) -> Result<bool, Failure> {
    Ok(matches!(
        entries(reads, commit, &[path])?[0],
        Some(Entry::Blob | Entry::Link | Entry::Tree)
    ))
}

/// `holds_check` holds when the tree of `commit` holds the file `check` asks for.
pub(super) fn holds_check(reads: Reads<'_>, commit: &Text, check: Check) -> Result<bool, Failure> {
    let path = check
        .row()
        .held
        .expect("a check whose presence the plan reads names the file it asks for");
    holds(reads, commit, path)
}

/// `chaos_entry` returns the record of the entry at `chaos` in the tree of `commit`, as one
/// `git ls-tree` writes it: the entry's mode, its kind and its object id. It returns `None` where
/// the tree holds no entry there. A tree's id covers each entry below it, a directory with no
/// file below it included, so two commits with equal records hold the same inventory at and
/// below `chaos`, and two with different records differ there, in a file or in a directory alone.
///
/// # Errors
///
/// A listing that exits nonzero is [`Failure::Git`]. A listing is [`Failure::Form`] unless it is
/// empty or one record of a mode, a kind and a full object id, a tab, `chaos` and a NUL, the
/// mode and the kind those of a blob, a link, a tree or a submodule.
pub(super) fn chaos_entry(reads: Reads<'_>, commit: &Text) -> Result<Option<String>, Failure> {
    let mut args: Vec<OsString> = AS_WRITTEN.map(OsString::from).to_vec();
    args.extend([
        "ls-tree".into(),
        "-z".into(),
        "--full-tree".into(),
        argument(commit),
        "--".into(),
        format!("{LITERAL}chaos").into(),
    ]);
    let shown = output(reads, &args)?;
    if !shown.status.success() {
        return Err(library::failed(&args, &shown.stderr).into());
    }
    let listed = String::from_utf8_lossy(&shown.stdout);
    if listed.is_empty() {
        return Ok(None);
    }
    let record = listed.strip_suffix("\tchaos\0").filter(|meta| {
        let fields: Vec<&str> = meta.split(' ').collect();
        matches!(
            fields.as_slice(),
            ["100644" | "100755" | "120000", "blob", id]
            | ["040000", "tree", id]
            | ["160000", "commit", id]
                if is_object_id(id)
        )
    });
    match record {
        Some(record) => Ok(Some(record.to_owned())),
        None => Err(form("ls-tree", commit, &listed)),
    }
}

/// `comparison_base` returns the commit a tip's changes are read against: `remote` when this clone holds it
/// as a commit, else [`main_base`] of `local`.
pub(super) fn comparison_base(
    reads: Reads<'_>,
    local: &Text,
    remote: &Text,
) -> Result<Option<Text>, Failure> {
    if !null_id(remote) {
        let held = output(
            reads,
            &[
                OsString::from("cat-file"),
                "-e".into(),
                revision(remote, "^{commit}"),
            ],
        )?;
        if held.status.success() {
            return Ok(Some(remote.clone()));
        }
    }
    main_base(reads, local)
}

/// `main_base` returns the merge base of `refs/remotes/origin/main` and `local`, and `None` when
/// `git for-each-ref` lists no ref under that name or the two commits share no history. The listing
/// matches by prefix, and `git merge-base` is given the remote-tracking ref by its full name, which Git
/// reads ahead of every other ref, so a local branch or tag named `origin/main` decides nothing. Where
/// the listing holds no line equal to the full name, Git looks the name up as `refs/<name>`,
/// `refs/tags/<name>`, `refs/heads/<name>`, `refs/remotes/<name>` and `refs/remotes/<name>/HEAD`: with
/// none of them the merge base is Git's error, and each answer Git still gives, a commit or no shared
/// history, `main_base` refuses as [`Failure::Form`].
fn main_base(reads: Reads<'_>, local: &Text) -> Result<Option<Text>, Failure> {
    let listed = git(
        reads,
        &[
            "for-each-ref",
            "--format=%(refname)",
            "refs/remotes/origin/main",
        ],
    )?;
    if listed.is_empty() {
        return Ok(None);
    }
    let base = library::merge_base(
        reads.environ,
        OsString::from("refs/remotes/origin/main"),
        argument(local),
    );
    let base = probed(reads, base)?;
    if !listed
        .lines()
        .any(|name| name == "refs/remotes/origin/main")
    {
        return Err(Failure::Form(
            "no remote-tracking ref refs/remotes/origin/main is listed in this clone, and \
             git merge-base still answered for that name"
                .to_owned(),
        ));
    }
    Ok(base.map(Text::from))
}

/// The remote whose branch [`MAIN`] a new ref's base is read against, and that branch.
pub const ORIGIN: &str = "origin";
pub const MAIN: &str = "refs/heads/main";

/// `listed_main` reads `listing`, the whole standard output of `git ls-remote --refs` for
/// [`MAIN`], and returns the commit the remote holds there.
///
/// # Errors
///
/// `listed_main` refuses every listing but one record of a full object id, a tab, [`MAIN`] and a
/// line feed: an empty listing, a second record, a record of another ref and a cut record.
pub fn listed_main(listing: &str) -> Result<&str, String> {
    listing
        .strip_suffix('\n')
        .and_then(|record| record.split_once('\t'))
        .filter(|(id, name)| is_object_id(id) && *name == MAIN)
        .map(|(id, _)| id)
        .ok_or_else(|| format!("unexpected listing {listing:?}"))
}

/// `remote_main_base` returns the merge base of `local` and the commit at which the remote
/// [`ORIGIN`] holds [`MAIN`] now, read with `git ls-remote`, and `None` where that base is
/// unknown: the listing fails or [`listed_main`] refuses it, this clone lacks the listed commit,
/// or the two commits share no history. It changes no ref.
///
/// # Errors
///
/// Git that does not start, and a probe that reports `Err` once a read returns.
pub(super) fn remote_main_base(reads: Reads<'_>, local: &Text) -> Result<Option<Text>, Failure> {
    let listed = output(reads, &["ls-remote", "--refs", "--", ORIGIN, MAIN])?;
    if !listed.status.success() {
        return Ok(None);
    }
    let Ok(listing) = String::from_utf8(listed.stdout) else {
        return Ok(None);
    };
    let Ok(main) = listed_main(&listing) else {
        return Ok(None);
    };
    let base = library::merge_base(reads.environ, OsString::from(main), argument(local));
    (reads.probe)().map_err(Failure::Cancelled)?;
    match base {
        Ok(base) => Ok(base.map(Text::from)),
        Err(error @ GitError::Start(_)) => Err(error.into()),
        Err(_) => Ok(None),
    }
}

/// The most commits one push may send for the research-artifact scan. One scan of this repository's
/// `main` at `95bd8e0cdda1` took 0.251 s on an aarch64 worker of 32 processors (the median of three runs,
/// the tool started directly), so the scans of a push at this bound take about 50 s.
pub const SENT_LIMIT: usize = 200;

/// The project's repository, as the crate's manifest declares it.
const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");

/// The schemes of a URL whose host and path [`place`] reads.
const SCHEMES: [&str; 6] = ["https", "http", "ssh", "git", "git+ssh", "ssh+git"];

/// `place` is the host and the path a remote's URL names, with its scheme, a user part, one trailing
/// slash and a trailing `.git` set aside, and `None` for a text that names no such place:
///
/// 1. A URL with `://` names a place only under a scheme of [`SCHEMES`], spelled so.
/// 2. Its host part ends at the first `/`, `?` or `#`, and that byte is `/`.
/// 3. A text without `://` parts host and path at its first `:`, as `user@host:path`, and names a
///    place only where no `/` stands ahead of that `:`.
/// 4. The host behind the user part holds ASCII letters, digits, `.`, `-`, `:`, `[` and `]` alone, so
///    a port is part of the host.
fn place(url: &str) -> Option<(&str, &str)> {
    let (authority, path) = match url.split_once("://") {
        Some((scheme, rest)) => {
            let end = rest.find(['/', '?', '#'])?;
            if !SCHEMES.contains(&scheme) || !rest[end..].starts_with('/') {
                return None;
            }
            (&rest[..end], &rest[end + 1..])
        }
        None => url
            .split_once(':')
            .filter(|(host, _)| !host.contains('/'))?,
    };
    let host = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    if !host
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || b".-:[]".contains(&byte))
    {
        return None;
    }
    let path = path.strip_suffix('/').unwrap_or(path);
    Some((host, path.strip_suffix(".git").unwrap_or(path)))
}

/// `project_origin` holds where `git remote get-url origin` prints a URL of [`REPOSITORY`]'s host and
/// path: the host in any case of its ASCII letters, the path byte for byte. A clone with no remote of
/// that name, where Git exits nonzero, has no such URL. The answer is this clone's own record of where
/// `origin` points. A clone of the project whose URL names the host with a port or a trailing dot, or
/// the path in another case, uses the bounds for other repositories: the destination's
/// remote-tracking refs, which can be stale.
/// `git remote set-url origin` with the manifest's spelling makes it a clone of the project again.
fn project_origin(reads: Reads<'_>) -> Result<bool, Failure> {
    let shown = output(reads, &["remote", "get-url", "origin"])?;
    let url = String::from_utf8_lossy(&shown.stdout);
    let named = place(strip_str(&url)).zip(place(REPOSITORY));
    Ok(shown.status.success()
        && named
            .is_some_and(|(at, project)| at.0.eq_ignore_ascii_case(project.0) && at.1 == project.1))
}

/// `oversized` refuses the line of `local` for a push that sends `count` commits, more than [`SENT_LIMIT`].
/// The sentence names the fetch that gives the range a bound in this clone: of `origin`'s main branch
/// where `project` holds, and of the destination otherwise.
fn oversized(local: &Text, count: usize, project: bool) -> Failure {
    let fetch = if project {
        "fetch main from origin so that it bounds the range"
    } else {
        "fetch the destination with pruning so that its remote-tracking refs bound the range"
    };
    Failure::Refused(format!(
        "{local}: the push sends {count} commits that the destination is not known to hold, above \
         the bound of {SENT_LIMIT} commits; push the range in parts, or {fetch}"
    ))
}

/// `sent_commits` returns the commits the push of `local` sends that are not in `earlier`, the commits
/// the push's earlier lines send, in the order `git rev-list` lists them: those `local` reaches and no
/// bound reaches. `held`, the line's remote commit where this clone holds it, is a bound in every clone.
/// Where [`project_origin`] holds, the one other bound is the object id of `refs/remotes/origin/main`,
/// since the project's main branch holds what that ref reaches; `git for-each-ref` matches by prefix, so
/// the listing gives each ref's name, and only the line of the full name gives a bound. In every other
/// clone the other bounds are the words of `tracked`, the destination's remote-tracking refs, which
/// record this clone's last fetch or push of each branch. Where the bounds name a commit,
/// `git rev-list --count` counts the range before it is listed. With no bound, or with bounds that
/// `git rev-list --max-count=1` answers with no commit, the result is `local` alone where
/// `git rev-list --max-count=1 --parents` gives it no parent: a root commit, a tag at one, or an object
/// that is no commit.
///
/// # Errors
///
/// A failed Git read and a probe that reports `Err` are the plan's failures. [`Failure::Refused`] names
/// `local` where no bound names a commit and `local` has a parent, since its history is then unscanned,
/// where the range alone holds more than [`SENT_LIMIT`] commits, and where `earlier` and the line's new
/// commits together do. The first sentence says what gives a bound in this clone: a fetch of `origin`'s
/// main branch where [`project_origin`] holds; otherwise a fetch of the destination with pruning where
/// `remote` holds, which is a destination that this clone lists as a remote and whose name selects
/// refs, and else a push by such a remote's name. A reply of `git rev-list --count` that is no number
/// is [`Failure::Form`].
pub(super) fn sent_commits(
    reads: Reads<'_>,
    local: &Text,
    held: Option<&Text>,
    tracked: &[OsString],
    remote: bool,
    earlier: &HashSet<Text>,
) -> Result<Vec<Text>, Failure> {
    let project = project_origin(reads)?;
    let mut bounds: Vec<OsString> = held.map(argument).into_iter().collect();
    if project {
        let listed = git(
            reads,
            &[
                "for-each-ref",
                "--format=%(refname) %(objectname)",
                "refs/remotes/origin/main",
            ],
        )?;
        let main = listed
            .lines()
            .filter_map(|line| line.strip_prefix("refs/remotes/origin/main "));
        bounds.extend(main.map(OsString::from));
    } else {
        bounds.extend(tracked.iter().cloned());
    }
    let mut named = vec![OsString::from("rev-list"), "--max-count=1".into()];
    named.extend(bounds.iter().cloned());
    let mut sent = if bounds.is_empty() || strip_str(&git(reads, &named)?).is_empty() {
        let tip = [
            OsString::from("rev-list"),
            "--max-count=1".into(),
            "--parents".into(),
            argument(local),
            "--".into(),
        ];
        if words(&git(reads, &tip)?).count() > 1 {
            let remedy = if project {
                "fetch main from origin and push again"
            } else if remote {
                "fetch the destination with pruning and push again"
            } else {
                "the destination's name selects no remote-tracking ref of this clone, so push to \
                 it by the name of a remote whose refs this clone has fetched"
            };
            return Err(Failure::Refused(format!(
                "{local}: its history was not scanned: this clone knows no commit that the \
                 destination holds; {remedy}"
            )));
        }
        vec![local.clone()]
    } else {
        let mut range = vec![argument(local), OsString::from("--not")];
        range.extend(bounds);
        let mut counted = vec![OsString::from("rev-list"), "--count".into()];
        counted.extend(range.iter().cloned());
        let reply = git(reads, &counted)?;
        let count: usize = strip_str(&reply).parse().map_err(|_| {
            Failure::Form(format!(
                "git rev-list --count answered {reply:?}, which is no count of commits"
            ))
        })?;
        if count > SENT_LIMIT {
            return Err(oversized(local, count, project));
        }
        let mut listed = vec![OsString::from("rev-list")];
        listed.extend(range);
        words(&git(reads, &listed)?).map(Text::from).collect()
    };
    sent.retain(|commit| !earlier.contains(commit));
    if earlier.len() + sent.len() > SENT_LIMIT {
        return Err(oversized(local, earlier.len() + sent.len(), project));
    }
    Ok(sent)
}

/// `admission_base` returns [`main_base`] of `tip`: the admission runs in the hook's own image, which
/// takes a base whatever the tip's sources hold. The function propagates the errors of
/// [`main_base`].
pub(super) fn admission_base(reads: Reads<'_>, tip: &Text) -> Result<Option<Text>, Failure> {
    main_base(reads, tip)
}

/// `printed` runs `git cat-file blob <commit>:<path>` and returns the blob bytes on success, or for a
/// nonzero exit the [`GitError::Failed`] with that command and Git's error. The command exits nonzero
/// for a missing path, a tree, or a submodule entry that names a commit or no object of this clone. Git
/// resolves the path to an object id and prints the blob of that id, so a submodule's entry whose id
/// names a blob in this clone prints as that blob. The command starts with [`AS_WRITTEN`].
fn printed(
    reads: Reads<'_>,
    commit: &Text,
    path: &str,
) -> Result<Result<Vec<u8>, GitError>, Failure> {
    let args = [
        AS_WRITTEN[0].into(),
        AS_WRITTEN[1].into(),
        OsString::from("cat-file"),
        "blob".into(),
        revision(commit, &format!(":{path}")),
    ];
    let shown = output(reads, &args)?;
    Ok(if shown.status.success() {
        Ok(shown.stdout)
    } else {
        Err(library::failed(&args, &shown.stderr))
    })
}

/// `shown_file` returns the bytes [`printed`] gives for `path` at `commit`. When [`printed`] returns
/// `Ok(Err(failed))`, the answer of [`entries`] decides: `None` gives `None`, a tree gives empty bytes,
/// which no selector decodes, and a blob gives [`Failure::Git`] with `failed`. A failed listing is the
/// failure of [`entries`]. Git that cannot start or a recorded signal ends the plan.
fn shown_file(reads: Reads<'_>, commit: &Text, path: &str) -> Result<Option<Vec<u8>>, Failure> {
    let failed = match printed(reads, commit, path)? {
        Ok(bytes) => return Ok(Some(bytes)),
        Err(failed) => failed,
    };
    match entries(reads, commit, &[path])?[0] {
        None | Some(Entry::Submodule) => Ok(None),
        Some(Entry::Tree) => Ok(Some(Vec::new())),
        Some(Entry::Blob | Entry::Link) => Err(failed.into()),
    }
}

/// A pre-contract tip has neither file. A ledger requires a regular project with a single
/// nonempty block list of repository-relative paths. Both reads use the same commit ID.
pub(super) fn contract_paths(
    reads: Reads<'_>,
    tip: &Text,
) -> Result<(bool, Option<Vec<Text>>), Failure> {
    const PROJECT: &str = "chaos/project.yaml";
    let paths = entries(reads, tip, &["chaos/ledger.json", PROJECT])?;
    let refused =
        |why: &str| Failure::Refused(format!("{PROJECT} at {}: {why}", super::short(tip)));
    match paths[1] {
        None if paths[0].is_none() => return Ok((false, None)),
        Some(Entry::Blob) => {}
        _ => return Err(refused("the contract requires a regular project file")),
    }
    let bytes = printed(reads, tip, PROJECT)??;
    let source = str::from_utf8(&bytes).map_err(|_| refused("the project is not UTF-8"))?;
    let mut keys = source
        .lines()
        .filter(|line| line.starts_with("frozen_paths:"));
    let mut wrapped = Vec::new();
    let items =
        crate::chaos_contract::yaml_list(&Text::from(source), "frozen_paths", Some(&mut wrapped));
    if keys.next().map(str::trim_end) != Some("frozen_paths:")
        || keys.next().is_some()
        || items.is_empty()
        || !wrapped.is_empty()
        || items.iter().any(|path| {
            path.as_bytes().contains(&0)
                || !crate::chaos_contract::inside(&crate::json::Value::String(path.clone()))
        })
    {
        return Err(refused(
            "frozen_paths must be one nonempty block list of paths inside the repository",
        ));
    }
    Ok((
        matches!(paths[0], Some(Entry::Blob | Entry::Link | Entry::Tree)),
        Some(
            items
                .iter()
                .map(|item| {
                    String::from_utf8(crate::paths::pure_os(item.as_bytes()))
                        .map(Text::from)
                        .map_err(|_| refused("the frozen path is not UTF-8"))
                })
                .collect::<Result<_, _>>()?,
        ),
    ))
}

/// The pathspec magic that makes Git read the path behind it as a name.
const LITERAL: &str = ":(literal)";

/// The options ahead of a Git command that takes a path as an argument: with
/// `core.precomposeUnicode` true, `git cat-file` on macOS composes path arguments, and the batch
/// read takes its names on standard input as they are written.
const AS_WRITTEN: [&str; 2] = ["-c", "core.precomposeUnicode=false"];

/// `unread` budgets [`LISTED`] bytes per listing, counting [`LITERAL`] for each path. [`unread`] lists
/// a path alone if its prefixed length exceeds [`LISTED`]. Linux takes 131,072 bytes in one argument
/// and macOS 1,048,576 bytes in a command's arguments and environment together. A tree and a path below
/// it can fall into two listings; the tree's own record then reads as no blob, as the tree without a
/// record does in one listing.
const LISTED: usize = 1 << 16;

/// `unread` settles the distinct `paths` of `commit` for which a batch read gave no bytes. It calls
/// [`entries`] once per run, listing an over-budget path alone. [`printed`] reads each listed blob, and
/// its failure is the plan's failure. Every other path is `None`.
fn unread(
    reads: Reads<'_>,
    commit: &Text,
    paths: &[&str],
) -> Result<Vec<Option<Vec<u8>>>, Failure> {
    let mut listed = Vec::with_capacity(paths.len());
    let mut rest = paths;
    while !rest.is_empty() {
        let mut bytes = 0;
        let fitting = rest.iter().take_while(|path| {
            bytes += LITERAL.len() + path.len();
            bytes <= LISTED
        });
        let (run, after) = rest.split_at(fitting.count().max(1));
        listed.extend(entries(reads, commit, run)?);
        rest = after;
    }
    let mut settled = Vec::with_capacity(paths.len());
    for (path, entry) in paths.iter().zip(listed) {
        settled.push(match entry {
            Some(Entry::Blob | Entry::Link) => Some(printed(reads, commit, path)??),
            _ => None,
        });
    }
    Ok(settled)
}

/// `sources` returns the paths the Verus inventory at `commit` names: an empty set where [`shown_file`]
/// returns `None`, and `None` for bytes [`verus_sources`] cannot iterate, on which a line with a
/// nonempty diff selects reconciliation, which reports the defect. An inventory the tree holds as a
/// blob and Git fails to print is the failure of [`shown_file`].
pub(super) fn sources(reads: Reads<'_>, commit: &Text) -> Result<Option<Members>, Failure> {
    Ok(
        match shown_file(reads, commit, "verification/verus/inventory.json")? {
            None => Some(Members::default()),
            Some(bytes) => verus_sources(&bytes),
        },
    )
}

fn registry_parents() -> impl Iterator<Item = &'static str> {
    LINKS_REGISTRY
        .match_indices('/')
        .map(|(at, _)| &LINKS_REGISTRY[..at])
}

/// `holds_links_registry` returns true when the tree of `commit` has an entry at the registry's path or
/// holds a parent directory of that path as a symbolic link. A checkout can supply the registry through
/// such a link.
pub(super) fn holds_links_registry(reads: Reads<'_>, commit: &Text) -> Result<bool, Failure> {
    let paths: Vec<_> = std::iter::once(LINKS_REGISTRY)
        .chain(registry_parents())
        .collect();
    let found = entries(reads, commit, &paths)?;
    Ok(
        matches!(found[0], Some(Entry::Blob | Entry::Link | Entry::Tree))
            || found[1..].contains(&Some(Entry::Link)),
    )
}

/// `links` returns the paths whose change needs the links check at `commit`: the registry, each file the
/// registry names, and `.gitattributes` at the root and in each directory above those files. A checkout
/// attribute can change the bytes the links check reads.
///
/// If `commit` lacks the registry and no parent directory of the registry is a symbolic link, `links`
/// returns the registry's path and its parent directories. Removing the registry or a link that supplied
/// it then selects the links check, which refuses that tree.
///
/// When `links` returns `None`, a nonempty diff selects the links check, which reports the defect.
/// `links` returns `None` when:
///
/// - [`link_inputs`] refuses the registry's bytes;
/// - a named path contains a non-plain component;
/// - the named paths exceed [`LISTED`] bytes in one listing;
/// - the tree holds a named path as anything other than a regular blob;
/// - `commit` lacks the registry and a parent directory of the registry is a symbolic link.
pub(super) fn links(reads: Reads<'_>, commit: &Text) -> Result<Option<Members>, Failure> {
    let Some(bytes) = shown_file(reads, commit, LINKS_REGISTRY)? else {
        let parents: Vec<_> = registry_parents().collect();
        if !parents.is_empty() && entries(reads, commit, &parents)?.contains(&Some(Entry::Link)) {
            return Ok(None);
        }
        return Ok(Some(
            std::iter::once(LINKS_REGISTRY).chain(parents).collect(),
        ));
    };
    let Some(mut members) = link_inputs(&bytes) else {
        return Ok(None);
    };
    let Some(paths) = members.paths() else {
        return Ok(None);
    };
    let size = paths.iter().try_fold(0_usize, |size, path| {
        size.checked_add(LITERAL.len() + path.len())
    });
    if size.is_none_or(|size| size > LISTED)
        || entries(reads, commit, &paths)?
            .iter()
            .any(|entry| *entry != Some(Entry::Blob))
    {
        return Ok(None);
    }
    members.add_checkout_attributes();
    Ok(Some(members))
}

/// `destination_refs` returns the `git rev-list` arguments that select the remote-tracking refs of the
/// remote `name`, where `remotes` are the clone's remotes. The last argument globs over `refs/remotes/`, so
/// a name that is empty or holds a glob character selects nothing: it could select the refs of another
/// remote. The glob `name/*` also matches the refs of each remote whose name starts with `name/`, so an
/// exclusion of each such remote comes first. A name that starts with another remote's name and `/`
/// selects nothing: that remote's branches under the rest of the name have this remote's ref names.
pub fn destination_refs(name: &Text, remotes: &[Text]) -> Vec<Text> {
    let under = |text: &Text, prefix: &Text| {
        let mut prefix = prefix.clone();
        prefix.push_str("/");
        text.as_bytes().starts_with(prefix.as_bytes())
    };
    let glob = name
        .code_points()
        .any(|code| matches!(code, 0x2a | 0x3f | 0x5b | 0x5c));
    if name.is_empty() || glob || remotes.iter().any(|other| under(name, other)) {
        return Vec::new();
    }
    let mut refs: Vec<Text> = remotes
        .iter()
        .filter(|other| under(other, name))
        .map(|other| {
            let mut exclusion = Text::from("--exclude=");
            exclusion.push_text(other);
            exclusion.push_str("/*");
            exclusion
        })
        .collect();
    let mut selected = Text::from("--remotes=");
    selected.push_text(name);
    refs.push(selected);
    refs
}

/// `ignored_tests` returns the text of each ignore attribute of `text` through the name of the fn it
/// precedes, skipping the attributes between the two, so a `should_panic` string that holds no `]` cannot
/// stand in for the fn name. The search reads the raw text: a `fn <name>` inside a comment or a string, and
/// a `]` inside an attribute's string, end a span where they stand. A span with no fn after its attribute
/// runs to the end of the text.
pub fn ignored_tests(text: &str) -> Vec<&str> {
    spans(text, |from| FUNCTION.find_at(text, from))
}

/// `spans` is [`ignored_tests`] with `search` finding the first fn at or after an offset. A fn found after
/// one attribute is the next attribute's fn too while its match starts at or after that attribute's end,
/// and once no fn follows an attribute none follows a later one, so the attributes that end before one fn's
/// match share one search.
pub(super) fn spans<'t>(
    text: &'t str,
    mut search: impl FnMut(usize) -> Option<regex::Match<'t>>,
) -> Vec<&'t str> {
    let mut spans = Vec::new();
    // Each attribute `IGNORE` matches holds the word `ignore`, so a text without it has no span.
    if !text.contains("ignore") {
        return spans;
    }
    let mut function = None;
    let mut searched = false;
    for found in IGNORE.find_iter(text) {
        let stale =
            function.is_some_and(|function: regex::Match<'_>| function.start() < found.end());
        if !searched || stale {
            function = search(found.end());
            searched = true;
        }
        spans.push(&text[found.start()..function.map_or(text.len(), |function| function.end())]);
    }
    spans
}

/// `changes_ignore` holds when the push changes an ignore attribute of Rust source or the name of the fn it
/// precedes, at `base` against `local`. A renamed ignored test changes its span as an edited attribute
/// does, and an edit elsewhere in a file leaves each span equal. A Rust path that holds a line feed, which a
/// batch name cannot carry, holds without a read. Each file is read with every byte sequence outside UTF-8
/// replaced by U+FFFD. [`unread`] resolves the batch misses of a commit with one listing for each run of
/// at most 65,536 bytes of path arguments, a longer path listed alone:
/// a path the commit's tree lacks and an entry other than a blob read as an empty text, and a blob Git
/// fails to print ends the plan. A submodule's entry whose id names a blob in this clone reads as that
/// blob's text.
pub(super) fn changes_ignore(
    reads: Reads<'_>,
    base: &Text,
    local: &Text,
    paths: &[String],
) -> Result<bool, Failure> {
    let rust: Vec<&str> = paths
        .iter()
        .filter(|path| path.ends_with(".rs"))
        .map(String::as_str)
        .collect();
    if rust.iter().any(|path| path.contains('\n')) {
        return Ok(true);
    }
    if rust.is_empty() {
        return Ok(false);
    }
    let commits = [base, local];
    let ids = commits.map(|commit| {
        commit
            .to_str()
            .expect("a commit of the plan is a full object id or Git's UTF-8 output")
    });
    let names: Vec<String> = rust
        .iter()
        .flat_map(|path| ids.map(|commit| format!("{commit}:{path}")))
        .collect();
    let mut files = blob_bytes(reads, &names)?;
    for (side, commit) in commits.into_iter().enumerate() {
        let missed: Vec<usize> = (0..rust.len())
            .filter(|at| files[2 * at + side].is_none())
            .collect();
        if missed.is_empty() {
            continue;
        }
        let paths: Vec<&str> = missed.iter().map(|&at| rust[at]).collect();
        for (at, settled) in missed.into_iter().zip(unread(reads, commit, &paths)?) {
            files[2 * at + side] = settled;
        }
    }
    let texts: Vec<String> = files
        .into_iter()
        .map(|bytes| {
            String::from_utf8(bytes.unwrap_or_default())
                .unwrap_or_else(|error| String::from_utf8_lossy(error.as_bytes()).into_owned())
        })
        .collect();
    Ok(texts
        .chunks(2)
        .any(|pair| ignored_tests(&pair[0]) != ignored_tests(&pair[1])))
}
