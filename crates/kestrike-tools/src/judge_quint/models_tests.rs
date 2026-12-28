//! The cases hold the listing of the files a judgment binds to made checkouts and to this one, and the
//! listing's digests to the bytes each read gives.

use std::ffi::OsStr;
use std::fs::{self, Permissions};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use super::models::digests_by;
use super::{Listing, MODELS, WRITER, judge_files, model_digests, model_files};
use crate::environ::Environ;
use crate::genmc::refusal::{Code, Error};
use crate::git::{caller_environ, git_spawned};
use crate::json::Value;
use crate::kani::{COMPILED, MANIFESTS};
use crate::ownership::real_uid;
use crate::paths::tests::Scratch;
use crate::process::{self, Interrupt};
use crate::python::hexdigest;
use crate::text::Text;

/// The bound on each Git start of a case: `git init` and `git add` of a few files.
const GIT_LIMIT: Duration = Duration::from_secs(30);

/// `git` runs `git -C <top> <args>` in `environ` under [`GIT_LIMIT`] and holds it to exit 0; the
/// capture kills and reaps a Git that runs past the bound.
fn git(top: &Path, environ: &Environ, args: &[&OsStr]) {
    let child = git_spawned(environ, |git| {
        git.arg("-C")
            .arg(top)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        Ok(())
    })
    .expect("git starts");
    let output = process::captured_within(child, GIT_LIMIT, &Interrupt::new())
        .expect("no signal is recorded")
        .expect("the capture ends")
        .expect("git ends within the bound");
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// A made checkout: the three manifests, one source of a compiled package, and the files a case
/// adds, in a repository that tracks `tracked` and that source.
struct Built {
    top: PathBuf,
    environ: Environ,
    _scratch: Scratch,
}

const SOURCE: &str = "crates/kestrike/lib.rs";

fn written(top: &Path, files: &[(&str, &str)]) {
    for (name, text) in files {
        let path = top.join(name);
        let parent = path.parent().expect("a file below the top");
        fs::create_dir_all(parent).expect("the directory is made");
        fs::write(path, text).expect("the file is written");
    }
}

fn unversioned(files: &[(&str, &str)]) -> Built {
    let scratch = Scratch::new("models");
    let top = scratch.0.join("top");
    written(&top, &MANIFESTS.map(|manifest| (manifest, "[package]\n")));
    written(&top, &[(SOURCE, "\n")]);
    written(&top, files);
    let environ = vec![
        ("PATH".into(), "/usr/bin:/bin".into()),
        ("GIT_CEILING_DIRECTORIES".into(), scratch.0.clone().into()),
    ];
    Built {
        top,
        environ,
        _scratch: scratch,
    }
}

fn built(files: &[(&str, &str)], tracked: &[&str]) -> Built {
    let built = unversioned(files);
    git(&built.top, &built.environ, &["init", "-q"].map(OsStr::new));
    let args = ["add", "--", SOURCE].iter().chain(tracked).map(OsStr::new);
    git(&built.top, &built.environ, &args.collect::<Vec<_>>());
    built
}

impl Built {
    fn files(&self) -> Vec<PathBuf> {
        model_files(&self.top, &self.environ).expect("the tree lists")
    }

    /// The listed paths ahead of the workspace manifest, which are those under `quint`.
    fn models(&self) -> Vec<String> {
        let (files, manifests) = (self.files(), MANIFESTS.map(PathBuf::from));
        let at = files.len() - manifests.len() - 1;
        assert_eq!(files[at..at + manifests.len()], manifests);
        assert_eq!(files[at + manifests.len()], Path::new(SOURCE));
        files[..at]
            .iter()
            .map(|path| path.display().to_string())
            .collect()
    }

    /// The digests of the listed files, or the error of the first failed read.
    fn digests(&self) -> Result<Vec<(String, String)>, String> {
        ended(&model_digests(&self.top, &self.files()))
    }
}

/// How a failed read or listing ended: the errno of a system error, or a tool failure's reason.
fn worded(error: &Error) -> String {
    match error {
        Error::Refusal(refusal) => {
            assert_eq!(refusal.code(), Code::ToolFailure, "{refusal:?}");
            refusal.reason().to_owned()
        }
        Error::Os(error) => format!("errno {:?}", error.raw_os_error()),
        other => panic!("another class: {other:?}"),
    }
}

fn ended(listing: &Listing) -> Result<Vec<(String, String)>, String> {
    let digests = listing.digests().map_err(|error| worded(&error))?;
    let text = |value: &Value| match value {
        Value::String(text) => text.to_string(),
        other => panic!("{other:?} is no text"),
    };
    Ok(digests
        .iter()
        .map(|(name, digest)| (name.to_string(), text(digest)))
        .collect())
}

fn errno(code: i32) -> String {
    format!("errno {:?}", Some(code))
}

/// A name under `quint` is listed by its ending alone, whatever its entry is, and ahead of the
/// manifests; a name in a directory below `quint` is not.
#[test]
fn each_qnt_and_py_name_directly_under_quint_is_listed_by_name_ahead_of_the_manifests() {
    let built = built(
        &[
            ("quint/b.py", "b\n"),
            ("quint/a.qnt", "a\n"),
            ("quint/A.qnt", "A\n"),
            ("quint/.c.py", "c\n"),
            ("quint/.qnt", "d\n"),
            ("quint/a.qnt.bak", "e\n"),
            ("quint/qnt", "f\n"),
            ("quint/README.md", "g\n"),
            ("quint/below/deep.qnt", "h\n"),
        ],
        &[],
    );
    let named = [".c.py", ".qnt", "A.qnt", "a.qnt", "b.py"];
    assert_eq!(built.models(), named.map(|name| format!("quint/{name}")));
    let digests = built.digests().expect("each file reads");
    let sha = |text: &str| hexdigest(text.as_bytes());
    let models: Vec<&str> = digests[..5].iter().map(|(_, sha)| sha.as_str()).collect();
    assert_eq!(models, ["c\n", "d\n", "A\n", "a\n", "b\n"].map(sha));

    let quint = built.top.join(MODELS);
    fs::create_dir(quint.join("x.py")).expect("the directory is made");
    symlink("absent", quint.join("z.qnt")).expect("the link is made");
    let mut named: Vec<String> = named.map(|name| format!("quint/{name}")).to_vec();
    named.extend(["quint/x.py".to_owned(), "quint/z.qnt".to_owned()]);
    assert_eq!(built.models(), named);
    let refused = built.digests().unwrap_err();
    assert_eq!(refused, "quint/x.py is no regular file");
}

#[test]
fn a_quint_that_lists_as_no_directory_gives_no_entry() {
    let absent = built(&[], &[]);
    let quint = absent.top.join(MODELS);
    let none: [&str; 0] = [];
    assert_eq!(absent.models(), none);
    fs::write(&quint, "a file\n").expect("the file is written");
    assert_eq!(absent.models(), none);
    fs::remove_file(&quint).expect("the file leaves");
    for target in ["absent", MODELS] {
        symlink(target, &quint).expect("the link is made");
        assert_eq!(absent.models(), none, "a link to {target}");
        fs::remove_file(&quint).expect("the link leaves");
    }
    written(&absent.top, &[("elsewhere/a.qnt", "a\n")]);
    symlink("elsewhere", &quint).expect("the link is made");
    assert_eq!(absent.models(), ["quint/a.qnt"]);
}

#[test]
fn a_quint_that_can_be_searched_and_not_listed_ends_the_listing_with_its_error() {
    if real_uid() == 0 {
        println!("the mode of the directory does not bind this process");
        return;
    }
    let built = built(&[("quint/a.qnt", "a\n")], &[]);
    let quint = built.top.join(MODELS);
    let mode = |mode| {
        fs::set_permissions(&quint, Permissions::from_mode(mode)).expect("the mode is set");
    };
    mode(0o311);
    let model = fs::read(quint.join("a.qnt"));
    let listed = model_files(&built.top, &built.environ);
    mode(0o700);
    assert_eq!(model.expect("the model reads by its name"), b"a\n");
    let refused = listed.expect_err("the listing is refused");
    assert_eq!(worded(&refused), errno(libc::EACCES));
    assert_eq!(built.models(), ["quint/a.qnt"]);
}

/// The tracked files sort by their paths' components, so `a/b` stands ahead of `a-b/c` and `a.b`.
/// The writer's files are listed beside the compiled packages', and a tracked file elsewhere or an
/// untracked one is not. Both package manifests are listed again where the index tracks them, and
/// the digests hold each path once.
#[test]
fn the_manifests_stand_ahead_of_the_tracked_files_which_sort_by_components() {
    let tracked = [
        "crates/kestrike/src/a.b",
        "crates/kestrike/src/a-b/c",
        "crates/kestrike/src/a/b",
        "crates/kestrike/with space\nline",
        "crates/spdk-sys/build.rs",
        "crates/kestrike/Cargo.toml",
        "crates/spdk-sys/Cargo.toml",
        "crates/kestrike-tools/src/lib.rs",
        "scripts/tool.sh",
        "Cargo.lock",
        "scripts/rust-lane.sh",
        "crates/other/lib.rs",
    ];
    let mut files: Vec<(&str, &str)> = tracked.iter().map(|name| (*name, "t\n")).collect();
    files.push(("crates/kestrike/untracked.rs", "u\n"));
    let built = built(&files, &tracked);
    let wanted = [
        "Cargo.toml",
        "crates/kestrike/Cargo.toml",
        "crates/spdk-sys/Cargo.toml",
        "Cargo.lock",
        "crates/kestrike/Cargo.toml",
        SOURCE,
        "crates/kestrike/src/a/b",
        "crates/kestrike/src/a-b/c",
        "crates/kestrike/src/a.b",
        "crates/kestrike/with space\nline",
        "crates/kestrike-tools/src/lib.rs",
        "crates/spdk-sys/Cargo.toml",
        "crates/spdk-sys/build.rs",
        "scripts/tool.sh",
    ];
    assert_eq!(built.files(), wanted.map(PathBuf::from));
    let digests = built.digests().expect("each file reads");
    let names: Vec<&str> = digests.iter().map(|(name, _)| name.as_str()).collect();
    let mut once = wanted.to_vec();
    once.remove(11);
    once.remove(4);
    assert_eq!(names, once);
}

#[test]
fn a_listing_git_refuses_is_a_tool_failure() {
    let refused = |built: &Built| {
        let refused = model_files(&built.top, &built.environ);
        worded(&refused.expect_err("the listing is refused"))
    };
    let cannot = "git ls-files cannot list the compiled packages: ";
    let alone = unversioned(&[("quint/a.qnt", "a\n")]);
    assert!(refused(&alone).starts_with(cannot), "{}", refused(&alone));
    let mut absent = built(&[], &[]);
    absent.environ[0].1 = absent.top.clone().into();
    assert!(refused(&absent).starts_with(cannot), "{}", refused(&absent));
    let raw = built(&[], &[]);
    let name = OsStr::from_bytes(b"crates/kestrike/\xff.rs");
    fs::write(raw.top.join(name), "r\n").expect("the file is written");
    let add = [OsStr::new("add"), OsStr::new("--"), name];
    git(&raw.top, &raw.environ, &add);
    let lists = "git ls-files lists a compiled path that is not UTF-8: ";
    assert!(refused(&raw).starts_with(lists), "{}", refused(&raw));
}

/// The digests end with the first failed read in the listing's order.
#[test]
fn a_listed_file_that_cannot_be_read_ends_the_digests() {
    let (other, model) = ("crates/kestrike/other.rs", "quint/a.qnt");
    let built = built(&[(other, "o\n"), (model, "a\n")], &[other]);
    let digests = built.digests().expect("each file reads");
    assert_eq!(digests.len(), 6);
    let (path, model) = (built.top.join(other), built.top.join(model));
    fs::remove_file(&path).expect("the tracked file leaves");
    assert_eq!(built.digests(), Err(errno(libc::ENOENT)));
    symlink("lib.rs", &path).expect("the link is made");
    let linked = built.digests().unwrap_err();
    assert!(linked.contains(other), "{linked}");
    if real_uid() != 0 {
        fs::set_permissions(&model, Permissions::from_mode(0o0)).expect("the mode is set");
        assert_eq!(built.digests(), Err(errno(libc::EACCES)));
    }
    fs::remove_file(&model).expect("the model leaves");
    fs::remove_file(built.top.join("Cargo.toml")).expect("the manifest leaves");
    assert_eq!(built.digests(), Err(errno(libc::ENOENT)));
}

fn checkout() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// `tracked` returns what `git ls-files -z` lists for `roots` of the checkout, sorted.
fn tracked(roots: &[&str]) -> Vec<PathBuf> {
    let child = git_spawned(&caller_environ(), |git| {
        git.arg("-C")
            .arg(checkout())
            .args(["ls-files", "-z", "--"])
            .args(roots)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        Ok(())
    })
    .expect("git starts");
    let output = process::captured_within(child, GIT_LIMIT, &Interrupt::new())
        .expect("no signal is recorded")
        .expect("the capture ends")
        .expect("git ends within the bound");
    assert!(output.status.success());
    let mut names: Vec<PathBuf> = output
        .stdout
        .split(|byte| *byte == 0)
        .filter(|name| !name.is_empty())
        .map(|name| PathBuf::from(OsStr::from_bytes(name)))
        .collect();
    names.sort();
    names
}

#[test]
fn the_checkout_lists_every_model_under_quint_the_manifests_and_the_tracked_files() {
    let top = checkout();
    let files = model_files(&top, &caller_environ()).expect("the checkout lists");
    let mut quint: Vec<PathBuf> = fs::read_dir(top.join(MODELS))
        .expect("quint lists")
        .map(|entry| entry.expect("quint lists").file_name())
        .filter(|name| {
            let name = name.as_bytes();
            name.ends_with(b".qnt") || name.ends_with(b".py")
        })
        .map(|name| Path::new(MODELS).join(name))
        .collect();
    quint.sort_by_cached_key(|path| Text::from_os(path.as_os_str()));
    let born = crate::quint_check::names_tests::born();
    let born: Vec<String> = born.into_iter().flat_map(|family| family.models).collect();
    assert_eq!(quint.len(), 49 + born.len());
    for model in &born {
        assert!(quint.contains(&Path::new(MODELS).join(model)), "{model}");
    }
    assert!(
        quint
            .iter()
            .all(|path| path.extension() == Some(OsStr::new("qnt")))
    );
    assert!(quint.iter().any(|path| path.ends_with("detect.qnt")));
    let mut wanted = quint;
    wanted.extend(MANIFESTS.iter().map(PathBuf::from));
    let roots: Vec<&str> = COMPILED.iter().chain(&WRITER).copied().collect();
    wanted.extend(tracked(&roots));
    assert_eq!(files, wanted);
    for bound in [
        "crates/kestrike-tools/Cargo.toml",
        "crates/kept-threads/Cargo.toml",
        "crates/unit-test-attribute/src/lib.rs",
        "scripts/tool.sh",
        "Cargo.lock",
        ".cargo/config.toml",
        ".github/workflows/agent-checks.yml",
    ] {
        assert!(files.contains(&PathBuf::from(bound)), "{bound}");
    }
    for fixture in ["incident.itf.json", "conflict_ab.itf.json"] {
        let path = Path::new("crates/kestrike/src/failover/detect_route_fixtures").join(fixture);
        assert!(files.contains(&path), "{}", path.display());
    }
    let digests = model_digests(&top, &files)
        .digests()
        .expect("each listed file reads");
    let mut distinct = files.clone();
    distinct.sort();
    distinct.dedup();
    assert_eq!(digests.len(), distinct.len());
}

/// The listing keeps each failed read's error beside the digests of the reads that succeed, and
/// `digests` returns the first failure in the listing's order.
#[test]
fn the_listing_keeps_each_failed_read_and_digests_returns_the_first() {
    let scratch = Scratch::new("models");
    let top = scratch.0.as_path();
    written(top, &[("a", "a\n"), ("d/e", ""), ("z", "z\n")]);
    let files: Vec<PathBuf> = ["a", "missing", "d", "z", "a"].map(PathBuf::from).to_vec();
    let listing = model_digests(top, &files);
    let entries: Vec<(String, Result<String, String>)> = listing
        .entries()
        .map(|(name, read)| {
            let read = read.map(str::to_owned).map_err(worded);
            (name.to_string(), read)
        })
        .collect();
    let (a, z) = (hexdigest(b"a\n"), hexdigest(b"z\n"));
    assert_eq!(
        entries,
        [
            ("a".to_owned(), Ok(a.clone())),
            ("missing".to_owned(), Err(errno(libc::ENOENT))),
            ("d".to_owned(), Err("d is no regular file".to_owned())),
            ("z".to_owned(), Ok(z.clone())),
        ]
    );
    for _ in 0..2 {
        assert_eq!(ended(&listing), Err(errno(libc::ENOENT)));
    }
    let read = model_digests(top, &files[3..]);
    let wanted = vec![("z".to_owned(), z), ("a".to_owned(), a)];
    assert_eq!(ended(&read), Ok(wanted));
}

/// The standalone byte `0x80` decodes to U+DC80, which sorts after `é` (U+00E9), where its byte
/// sorts ahead of the bytes `0xC3 0xA9` that spell `é`.
#[test]
fn the_quint_names_sort_by_code_point_with_each_undecodable_byte_as_its_surrogate() {
    let built = built(&[("quint/a.py", "m\n")], &[]);
    let quint = built.top.join(MODELS);
    for name in [&b"\x80.qnt"[..], "\u{e9}.qnt".as_bytes()] {
        fs::write(quint.join(OsStr::from_bytes(name)), b"m\n").expect("the model is written");
    }
    let files = model_files(&built.top, &built.environ).expect("the tree lists");
    let quint: Vec<&[u8]> = files[..3]
        .iter()
        .map(|path| path.as_os_str().as_bytes())
        .collect();
    assert_eq!(
        quint,
        [
            &b"quint/a.py"[..],
            "quint/\u{e9}.qnt".as_bytes(),
            b"quint/\x80.qnt"
        ]
    );
    let listing = model_digests(&built.top, &files);
    let names: Vec<&Text> = listing.entries().take(3).map(|(name, _)| name).collect();
    let wanted: Vec<Text> = files[..3]
        .iter()
        .map(|path| Text::from_os(path.as_os_str()))
        .collect();
    assert_eq!(names, wanted.iter().collect::<Vec<_>>());
}

/// The reader returns success on a retry, so a second read of `missing` would replace its initial
/// `ENOENT`.
#[test]
fn each_distinct_path_is_read_once_in_the_order_of_its_first_place() {
    let files: Vec<PathBuf> = ["a", "missing", "a", "missing", "z"]
        .map(PathBuf::from)
        .to_vec();
    let mut asked: Vec<PathBuf> = Vec::new();
    let listing = digests_by(&files, &mut |path| {
        let again = asked.iter().any(|seen| seen == path);
        asked.push(path.to_path_buf());
        match (path.to_str(), again) {
            (_, true) => Ok("read again".to_owned()),
            (Some("missing"), false) => {
                Err(Error::Os(std::io::Error::from_raw_os_error(libc::ENOENT)))
            }
            (_, false) => Ok(format!("first read of {}", path.display())),
        }
    });
    assert_eq!(asked, ["a", "missing", "z"].map(PathBuf::from));
    let entries: Vec<(String, Result<String, Option<i32>>)> = listing
        .entries()
        .map(|(name, read)| {
            let read = read.map(str::to_owned).map_err(|error| match error {
                Error::Os(error) => error.raw_os_error(),
                other => panic!("{other:?}"),
            });
            (name.to_string(), read)
        })
        .collect();
    assert_eq!(
        entries,
        [
            ("a".to_owned(), Ok("first read of a".to_owned())),
            ("missing".to_owned(), Err(Some(libc::ENOENT))),
            ("z".to_owned(), Ok("first read of z".to_owned())),
        ]
    );
}

/// `holds` answers for a name whose read gave a digest and for one whose read failed, and for no
/// other name; the listing of the checkout holds each source of the judge, so the receipt takes
/// each from the listing's one read and its own loop over those sources reads none of them.
#[test]
fn the_listing_holds_each_name_it_read_and_each_source_of_the_judge_on_the_checkout() {
    let files = [PathBuf::from("a"), PathBuf::from("missing")];
    let listing = digests_by(&files, &mut |path| match path.to_str() {
        Some("missing") => Err(Error::Os(std::io::Error::from_raw_os_error(libc::ENOENT))),
        _ => Ok("read".to_owned()),
    });
    let held: Vec<bool> = ["a", "missing", "z", "a/b", ""]
        .iter()
        .map(|name| listing.holds(&Text::from(*name)))
        .collect();
    assert_eq!(held, [true, true, false, false, false]);
    let top = checkout();
    let files = model_files(&top, &caller_environ()).expect("the checkout lists");
    let listing = digests_by(&files, &mut |_| Ok(String::new()));
    let sources = judge_files();
    assert!(sources.len() > 1);
    for path in sources {
        let name = Text::from_os(path.as_os_str());
        assert!(listing.holds(&name), "{name}");
    }
}

/// A failed reservation carries a kind and no system error code; `digests` gives it back with
/// that kind and its words.
#[test]
fn a_failed_reservation_is_rebuilt_with_its_kind_and_words() {
    let listing = digests_by(&[PathBuf::from("a")], &mut |_| {
        Err(Error::Os(std::io::Error::new(
            std::io::ErrorKind::OutOfMemory,
            "the buffer cannot be reserved",
        )))
    });
    for _ in 0..2 {
        match listing.digests() {
            Err(Error::Os(error)) => {
                assert_eq!(error.kind(), std::io::ErrorKind::OutOfMemory);
                assert_eq!(error.raw_os_error(), None);
                assert_eq!(error.to_string(), "the buffer cannot be reserved");
            }
            other => panic!("{other:?} is no rebuilt reservation"),
        }
    }
}
