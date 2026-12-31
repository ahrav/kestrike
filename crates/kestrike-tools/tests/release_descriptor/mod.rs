#![cfg(target_os = "linux")]
//! The cases of the tool `release-descriptor` over the fixture
//! `crates/kestrike/tests/support/release_descriptor/`. Each case starts the built binary with
//! the build record of the fixture `crates/kestrike/tests/support/build_record/`, site files
//! and laid files that the case wrote into a scratch directory of its own, and an output path
//! in an empty directory beside them. The laid files are the scripts of the build record's
//! fixture, which stand in for a build's outputs: no case builds a program, starts an output
//! or names a digest of a real build. The fixture's `descriptor` is written by hand: its
//! digests are what `sha256sum` prints for the record, the site files and the scripts, and the
//! whole run is held to it byte for byte.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::build_record::{programs, sha256sum};
use crate::paths::tests::Scratch;
use crate::scratch_support::scratch_root;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");

/// The digests of four outputs of the build record's fixture, written out: the owner's, which
/// is the target, the binder's, the inspector's and the client's.
const OWNER: &str = "3c11e1e66cd8a544d0bd38e4a7ff4735d11d7bfbca2b9ebb9f403b76198f49ca";
const BINDER: &str = "3af29e0852d11728a785fea909afba3ce63e4fe6ccef0c9466703c589d32d55b";
const INSPECTOR: &str = "a83c21db39f510ac3cfe3453ef0773404d188029ad01c6b20d95c28f8fce4e7a";
const CLIENT: &str = "d1781260bdead674d5bad55d80765b52c307fb1e7e9448aa2fa50e0720136d0c";

/// The files the fixture's deployment laid: on `host-a` the owner, the binder and the
/// inspector, on `host-b` the owner and the inspector.
const LAID: [(&str, &str); 5] = [
    ("host-a", "kestrike-owner"),
    ("host-a", "kestrike-bind"),
    ("host-a", "kestrike-inspect"),
    ("host-b", "kestrike-owner"),
    ("host-b", "kestrike-inspect"),
];

/// The file `name` of a fixture's directory `fixture` in the checkout.
fn fixture(fixture: &str, name: &str) -> PathBuf {
    let support = Path::new(env!("CARGO_MANIFEST_DIR")).join("../kestrike/tests/support");
    support.join(fixture).join(name)
}

/// The text of the file `name` of the descriptor's fixture.
fn text(name: &str) -> String {
    fs::read_to_string(fixture("release_descriptor", name)).expect("a file of the fixture reads")
}

/// What one run of the tool left: its exit status and its two streams.
type Said = (Option<i32>, String, String);

/// A run that refused its inputs: status 1 with `lines` on standard output, each ended by a
/// line feed, and nothing on standard error.
fn refused(lines: &[&str]) -> Said {
    (Some(1), lines.join("\n") + "\n", String::new())
}

/// A run that ended 2 with the one sentence `line` behind the tool's name on standard error.
fn fault(line: &str) -> Said {
    (
        Some(2),
        String::new(),
        format!("release-descriptor: {line}\n"),
    )
}

/// One case's scratch directory, removed with the value. It holds the build record `record`,
/// the site files `deployment`, `host-a` and `host-b`, the laid files under a directory of
/// each host's name, and the empty directory `out` for the descriptor.
struct Case(Scratch);

impl Case {
    /// A case that holds the fixture's record, its site files and its laid files.
    fn new(label: &str) -> Self {
        let scratch = Scratch::within(scratch_root(), &format!("release-descriptor-{label}"));
        let case = Self(scratch);
        for name in ["host-a.laid", "host-b.laid", "out"] {
            fs::create_dir(case.path(name)).expect("a directory of the case is made");
        }
        let record = fs::read_to_string(fixture("build_record", "record"));
        case.write("record", &record.expect("the fixture's record reads"));
        for name in ["deployment", "host-a", "host-b"] {
            case.write(name, &text(name));
        }
        for (host, name) in LAID {
            case.write(&format!("{host}.laid/{name}"), &programs::text(name));
        }
        case
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.0.join(name)
    }

    fn text(&self, name: &str) -> String {
        let path = self.path(name).into_os_string();
        path.into_string().expect("the scratch path is UTF-8")
    }

    fn write(&self, name: &str, text: &str) {
        fs::write(self.path(name), text).expect("a file of the case is written");
    }

    /// The file `name` with its one `from` replaced by `to`.
    fn rewrite(&self, name: &str, from: &str, to: &str) {
        let text = fs::read_to_string(self.path(name)).expect("the file reads");
        let stands = text.matches(from).count();
        assert_eq!(stands, 1, "premise: {from:?} stands once in {name}");
        self.write(name, &text.replacen(from, to, 1));
    }

    /// The tool's run with `words` behind its name, under an empty environment and with no
    /// standard input.
    fn said(&self, words: &[&str]) -> Said {
        let mut tool = Command::new(BINARY);
        tool.arg(&self.0.0).arg("release-descriptor").args(words);
        tool.env_clear().stdin(Stdio::null());
        let done = tool.output().expect("the tool starts");
        let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
        (done.status.code(), text(&done.stdout), text(&done.stderr))
    }

    /// The words of `write` over the case's record, the site files `sites` and the laid files
    /// `laid`, with the output `out/descriptor`.
    fn words(&self, sites: &[&str], laid: &[(&str, &str)]) -> Vec<String> {
        let mut words = vec![
            "write".to_owned(),
            "--record".to_owned(),
            self.text("record"),
        ];
        for site in sites {
            words.extend(["--deployment".to_owned(), self.text(site)]);
        }
        for (host, name) in laid {
            let path = self.text(&format!("{host}.laid/{name}"));
            words.extend(["--laid".to_owned(), (*host).to_owned(), path]);
        }
        words.extend(["--output".to_owned(), self.text("out/descriptor")]);
        words
    }

    /// The run of `write` over `sites` and `laid`.
    fn written_from(&self, sites: &[&str], laid: &[(&str, &str)]) -> Said {
        let words = self.words(sites, laid);
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        self.said(&words)
    }

    /// The run of `write` over the fixture's three site files and its five laid files.
    fn written(&self) -> Said {
        self.written_from(&["deployment", "host-a", "host-b"], &LAID)
    }

    /// Each file of the case's directory, by its path from the directory, with its bytes, and
    /// each empty directory with none, in the order of the paths.
    fn standing(&self) -> Vec<(PathBuf, Option<Vec<u8>>)> {
        fn walk(top: &Path, directory: &Path, standing: &mut Vec<(PathBuf, Option<Vec<u8>>)>) {
            let entries = fs::read_dir(directory).expect("the directory lists");
            let mut paths: Vec<PathBuf> = entries
                .map(|entry| entry.expect("an entry reads").path())
                .collect();
            paths.sort_unstable();
            if paths.is_empty() {
                let held = directory.strip_prefix(top).expect("a path of the case");
                standing.push((held.to_owned(), None));
            }
            for path in paths {
                if path.is_dir() {
                    walk(top, &path, standing);
                } else {
                    let bytes = fs::read(&path).expect("a file of the case reads");
                    let held = path.strip_prefix(top).expect("a path of the case");
                    standing.push((held.to_owned(), Some(bytes)));
                }
            }
        }
        let mut standing = Vec::new();
        walk(&self.0.0, &self.0.0, &mut standing);
        standing
    }

    /// Holds the run `said` to the refusal `expected` and to leaving the case's directory as
    /// `before` shows it: no descriptor, no file under its first name, and every input as it
    /// stood.
    #[track_caller]
    fn left_unchanged(&self, said: Said, expected: Said, before: &[(PathBuf, Option<Vec<u8>>)]) {
        assert_eq!(said, expected);
        assert_eq!(self.standing(), before, "the run changed the directory");
    }
}

/// The whole run writes the fixture's descriptor byte for byte, as the one new file of the
/// output's directory, and prints the descriptor's SHA-256, as `sha256sum` prints it for the
/// fixture's file, and its path. The fixture's deployment gives each kind of ground: the
/// binder's digest is reported by `host-a` and startable there; the client's is reported by
/// `host-b` alone, in a report its record calls stale, and has its entry on that ground; the
/// inspector's file is startable on both hosts and has one entry with both grounds, as the
/// owner's, the target's, has beside its `ground=target`; and the soak program's digest stands
/// under `ran=` alone and has no entry. A writer that kept the last host's ground for a
/// digest, that passed over a stale report, that listed a build on its history, or that left
/// out the five sentences would write other bytes. The premises hold the fixture to the case:
/// each digest the fixture's files name is what `sha256sum` prints for the file the case
/// wrote.
#[test]
fn a_whole_run_writes_the_fixture_s_descriptor_byte_for_byte_and_prints_its_digest_and_path() {
    let case = Case::new("whole");
    let expected = text("descriptor");
    for (name, kind) in [
        ("record", "build-record"),
        ("deployment", "deployment-record"),
        ("host-a", "host-record"),
        ("host-b", "host-record"),
    ] {
        let source = format!(" source={kind}:{}:", sha256sum(&case.path(name)));
        assert!(
            expected.contains(&source),
            "premise: the fixture holds{source}"
        );
    }
    for (name, digest) in [("kestrike-owner", OWNER), ("kestrike-inspect", INSPECTOR)] {
        for host in ["host-a", "host-b"] {
            let laid = case.path(&format!("{host}.laid/{name}"));
            assert_eq!(
                sha256sum(&laid),
                digest,
                "premise: the laid {name} of {host}"
            );
        }
    }
    let laid = sha256sum(&case.path("host-a.laid/kestrike-bind"));
    assert_eq!(laid, BINDER, "premise: the laid binder");
    let line = format!(
        "release-descriptor-sha256={} path={}\n",
        sha256sum(&fixture("release_descriptor", "descriptor")),
        case.text("out/descriptor")
    );
    assert_eq!(case.written(), (Some(0), line, String::new()));
    let written = fs::read_to_string(case.path("out/descriptor"));
    assert_eq!(written.expect("the descriptor reads"), expected);
    let listed = fs::read_dir(case.path("out")).expect("the directory lists");
    assert_eq!(
        listed.count(),
        1,
        "the descriptor is the directory's one entry"
    );
}

/// A deployment whose one host can start the owner's file alone gives a list that holds the
/// owner's entry alone, and the writer writes it as it is: `entries=1`, the target's entry
/// with its `ground=target` and the host's `startable`, the inspector's rows under the owner's
/// digest, and the trailer. The inspector printed the owner's set and has no ground of its
/// own, so it has no entry: a writer that padded the list with the printer would write a
/// second entry. The deployment record states an id and no further member, so the three
/// members behind the target are each written as having no source. The expected text is
/// written out here over the digests `sha256sum` prints for the case's files.
#[test]
fn a_list_that_holds_the_owner_alone_is_written_as_it_is_and_the_printer_gets_no_entry() {
    let case = Case::new("owner-only");
    let fixture = text("deployment");
    let lines: Vec<&str> = fixture.lines().collect();
    assert!(lines[4].starts_with("release-id=41") && lines[8] == "host=host-a");
    let deployment = format!("{}\n{}\n", lines[..5].join("\n"), lines[8]);
    case.write("deployment", &deployment);
    let host = format!("host-record=1\ndeployment=rehearsal-one\nhost=host-a\nstartable={OWNER}\n");
    case.write("host-a", &host);
    let record = sha256sum(&case.path("record"));
    let sentences: Vec<String> = text("descriptor")
        .lines()
        .skip(7)
        .take(5)
        .map(str::to_owned)
        .collect();
    let rows = fs::read_to_string(crate::build_record::fixture().join("rows"));
    let expected = format!(
        "release-descriptor=1\n\
         id=41 source=deployment-record:{deployment}:5\n\
         target-sha256={OWNER} source=build-record:{record}:6\n\
         configuration-sha256 source=none\n\
         policy source=none\n\
         color-order source=none\n\
         entries=1\n\
         {sentences}\n\
         entry={OWNER} output=kestrike-owner printer=kestrike-inspect set-printed-by={INSPECTOR} \
         source=build-record:{record}:6 grounds=2 rows=26\n\
         ground=target source=build-record:{record}:6\n\
         ground=startable host=host-a source=host-record:{host}:4\n\
         format-set=1\n\
         executable-sha256={OWNER}\n\
         {rows}\
         end-release-descriptor=1\n",
        deployment = sha256sum(&case.path("deployment")),
        host = sha256sum(&case.path("host-a")),
        sentences = sentences.join("\n"),
        rows = rows.expect("the fixture's rows read"),
    );
    assert!(sentences[0].starts_with("The target runs no owner."));
    let said = case.written_from(&["deployment", "host-a"], &[("host-a", "kestrike-owner")]);
    assert_eq!(said.0, Some(0), "{said:?}");
    let written = fs::read_to_string(case.path("out/descriptor"));
    assert_eq!(written.expect("the descriptor reads"), expected);
}

/// The fixture's deployment without the owner: the host records without their `startable=`
/// line of the owner's digest, and the laid files without the owner's.
fn without_the_owner(case: &Case) -> Vec<(&'static str, &'static str)> {
    for host in ["host-a", "host-b"] {
        case.rewrite(host, &format!("startable={OWNER}\n"), "");
    }
    let laid = LAID
        .into_iter()
        .filter(|(_, name)| *name != "kestrike-owner");
    laid.collect()
}

/// A build record that names no `kestrike-owner` gives no target, and the run writes no
/// descriptor: it ends 1 with the one line of the missing entry and leaves the directory as it
/// stood. The record is the fixture's without the owner's line, which is a record of its form,
/// and the deployment neither lays nor starts the owner, so every other entry of the list is
/// bound and grounded. A writer that took a list without its target for a whole list would
/// write the binder's, the inspector's and the client's entries.
#[test]
fn a_record_that_names_no_owner_gives_no_target_and_no_list_without_it_is_written() {
    let case = Case::new("missing");
    let owner = format!(
        "output=kestrike-owner executable-sha256={OWNER} set-printed-by={INSPECTOR} \
         because=it-prints-none\n"
    );
    case.rewrite("record", &owner, "");
    let laid = without_the_owner(&case);
    let before = case.standing();
    let line = "refused: the build record names no output kestrike-owner, whose digest is the \
                target: the target's entry is required and missing";
    let said = case.written_from(&["deployment", "host-a", "host-b"], &laid);
    case.left_unchanged(said, refused(&[line]), &before);
}

/// The print of the binder's digest, as the fixture's record holds it: the form line, the
/// digest line and the 26 rows.
fn print_of(digest: &str) -> String {
    let rows = fs::read_to_string(crate::build_record::fixture().join("rows"));
    let rows = rows.expect("the fixture's rows read");
    format!("format-set=1\nexecutable-sha256={digest}\n{rows}")
}

/// A build record that holds no print for the binder's digest leaves that entry with no bound
/// set, and the run writes no descriptor: it ends 1 with the line that names the output's
/// line and its digest, and leaves the directory as it stood. The record still holds five
/// prints of the same 26 rows, the inspector's among them: a writer that borrowed another
/// output's print for the binder would write the fixture's descriptor byte for byte.
#[test]
fn a_record_that_holds_no_print_for_an_entry_s_digest_is_refused_and_no_print_is_borrowed() {
    let case = Case::new("unbound");
    case.rewrite("record", &print_of(BINDER), "");
    let before = case.standing();
    let line = format!(
        "refused: the build record {}: line 3 names the print of {BINDER} as the set of \
         kestrike-bind, and the record holds no set of that digest: a digest with no bound set \
         returns the question to the ruling",
        case.text("record")
    );
    assert_eq!(
        case.written(),
        refused(&[&line]),
        "an entry's set is taken from another output's print where the record holds none for it"
    );
    assert_eq!(case.standing(), before, "the run changed the directory");
}

/// A build record that holds two sets of the inspector's digest, the second with one row
/// changed, is refused, and the run writes no descriptor: it ends 1 with the line of the
/// second set, which opens behind the record's 177 lines, and leaves the directory as it
/// stood. The inspector's print is the set of two entries, its own and the owner's: a writer
/// that took the first set of a digest would write the fixture's descriptor, and one that
/// took the last would write the changed row into both entries.
#[test]
fn a_record_that_holds_two_sets_of_one_digest_is_refused_and_neither_set_is_taken() {
    let case = Case::new("conflict");
    let record = fs::read_to_string(case.path("record")).expect("the record reads");
    assert_eq!(record.lines().count(), 177, "premise: the record's lines");
    let frame = "family=Frame reads=3-3 writes=3-3\n";
    let second = print_of(INSPECTOR).replace(frame, "family=Frame reads=3-4 writes=3-4\n");
    assert_ne!(second, print_of(INSPECTOR), "premise: one row of the frame");
    case.write("record", &format!("{record}{second}"));
    let before = case.standing();
    let line = format!(
        "refused: the build record {}: line 178 opens a second set of the digest {INSPECTOR}: \
         two sets of one digest conflict",
        case.text("record")
    );
    case.left_unchanged(case.written(), refused(&[&line]), &before);
}

/// Each fault of what a site file or a laid file holds is refused by its own line, and the run
/// writes no descriptor and leaves the directory as it stood: a deployment record that states
/// another revision than the build record, one that states no release id, and one that does
/// not state `customers=none`; a roster host with no host record; a laid owner whose bytes
/// differ from the record's output, which also leaves that host's `startable` with no laid
/// file; a deployment that lays no owner, so that no laid bytes verify the target; a binder
/// that `host-a` can start by its record and that is not laid there; a digest that `host-b`
/// reports and that is no output of the record, here the SHA-256 of the fixture's rows; and a
/// host record with a `startable=` line that states no digest. A writer that left out one of
/// these checks would write a descriptor for that row: for a build of another revision, with
/// an id of no source, for a deployment that may serve customers, without a host's grounds,
/// over bytes the build did not make, or with an entry that no set is bound to.
#[test]
fn each_fault_of_a_site_file_or_of_a_laid_file_is_refused_by_its_line_and_writes_nothing() {
    let sites = ["deployment", "host-a", "host-b"];
    let source = |case: &Case, host: &str, line: usize| {
        format!("host-record:{}:{line}", sha256sum(&case.path(host)))
    };
    let unlaid = |case: &Case, host: &str, digest: &str, line: usize| {
        format!(
            "refused: the host {host} can start {digest} by its record ({}), and no laid file \
             of that host holds those bytes",
            source(case, host, line)
        )
    };

    let case = Case::new("fault-revision");
    let commit = "4203e75750356301cee51d23affda72c71fe6414";
    let other = "5203e75750356301cee51d23affda72c71fe6414";
    case.rewrite("deployment", commit, other);
    let before = case.standing();
    let line = format!(
        "refused: the deployment record states the revision {other}, and the build record the \
         revision {commit}: a descriptor describes one build of one revision"
    );
    case.left_unchanged(case.written(), refused(&[&line]), &before);

    let case = Case::new("fault-id");
    case.rewrite("deployment", "release-id=41\n", "");
    let before = case.standing();
    let line = "refused: the deployment record states no release id, and a build record states \
                none: where no record states the id, nothing is written";
    case.left_unchanged(case.written(), refused(&[line]), &before);

    let case = Case::new("fault-customers");
    case.rewrite("deployment", "customers=none\n", "customers=some\n");
    let before = case.standing();
    let line = "refused: the deployment record states customers=some: a descriptor is written \
                for a deployment that serves no customer";
    case.left_unchanged(case.written(), refused(&[line]), &before);

    let case = Case::new("fault-roster");
    let before = case.standing();
    let line = "refused: the roster names the host host-b, and no host record of it is given: \
                every roster record is required";
    let said = case.written_from(&["deployment", "host-a"], &LAID[..3]);
    case.left_unchanged(said, refused(&[line]), &before);

    let case = Case::new("fault-laid-bytes");
    let laid = "host-b.laid/kestrike-owner";
    case.write(laid, &format!("{}\n", programs::text("kestrike-owner")));
    let before = case.standing();
    let differs = format!(
        "refused: the laid file {} holds the SHA-256 {}, and the build record names \
         kestrike-owner by {OWNER}",
        case.text(laid),
        sha256sum(&case.path(laid))
    );
    let lines = [differs, unlaid(&case, "host-b", OWNER, 5)];
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    case.left_unchanged(case.written(), refused(&lines), &before);

    let case = Case::new("fault-no-owner-laid");
    let before = case.standing();
    let laid: Vec<(&str, &str)> = LAID
        .into_iter()
        .filter(|(_, name)| *name != "kestrike-owner")
        .collect();
    let unverified = format!(
        "refused: no laid file is named kestrike-owner: the target {OWNER} is verified by the \
         SHA-256 of no laid bytes"
    );
    let lines = [
        unverified,
        unlaid(&case, "host-a", OWNER, 5),
        unlaid(&case, "host-b", OWNER, 5),
    ];
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    case.left_unchanged(case.written_from(&sites, &laid), refused(&lines), &before);

    let case = Case::new("fault-unlaid");
    let before = case.standing();
    let laid: Vec<(&str, &str)> = LAID
        .into_iter()
        .filter(|(_, name)| *name != "kestrike-bind")
        .collect();
    let line = unlaid(&case, "host-a", BINDER, 6);
    case.left_unchanged(case.written_from(&sites, &laid), refused(&[&line]), &before);

    let case = Case::new("fault-digest");
    let rows = sha256sum(&crate::build_record::fixture().join("rows"));
    let record = fs::read_to_string(case.path("record")).expect("the record reads");
    assert!(
        !record.contains(&rows),
        "premise: no output has the digest of the rows"
    );
    case.rewrite("host-b", CLIENT, &rows);
    let before = case.standing();
    let line = format!(
        "refused: the digest {rows}, which the host host-b reports ({}), is no output of the \
         build record: it has no set bound by the build's record, and a digest with no bound \
         set returns the question to the ruling",
        source(&case, "host-b", 4)
    );
    case.left_unchanged(case.written(), refused(&[&line]), &before);

    let case = Case::new("fault-form");
    case.rewrite(
        "host-a",
        &format!("startable={BINDER}\n"),
        "startable=the-binder\n",
    );
    let before = case.standing();
    let line = format!(
        "refused: the site file {}: line 6 is no line of a site file in its place",
        case.text("host-a")
    );
    case.left_unchanged(case.written(), refused(&[&line]), &before);
}

/// A run that fails ahead of a judgment ends 2 with one line on standard error, prints nothing
/// on standard output and leaves the directory as it stood: a command line outside the form,
/// with the usage; an output path that is not absolute; an output path at which a file
/// stands, whose bytes the run leaves; a build record that does not stand; and a laid path
/// that is a directory. A writer that linked its text over a standing file would replace it,
/// and one that found the standing file only at the link would leave its first name,
/// `descriptor.writing`, beside it.
#[test]
fn a_refused_command_line_a_standing_output_and_an_unread_file_end_2_and_write_nothing() {
    let case = Case::new("faults");
    let before = case.standing();
    let whole = case.words(&["deployment", "host-a", "host-b"], &LAID);
    let record = case.text("record");
    let without = |option: &str, operands: usize| -> Vec<String> {
        let at = whole.iter().position(|word| word == option);
        let at = at.expect("premise: the option stands in the words");
        let mut words = whole.clone();
        words.drain(at..=at + operands);
        words
    };
    let mut twice = whole.clone();
    twice.extend(["--record".to_owned(), record.clone()]);
    let mut unknown = whole.clone();
    unknown.extend(["--directory".to_owned(), case.text("out")]);
    let mut short = whole.clone();
    short.extend(["--laid".to_owned(), "host-a".to_owned()]);
    let outside: [Vec<String>; 8] = [
        Vec::new(),
        vec!["write".to_owned()],
        whole[1..].to_vec(),
        without("--record", 1),
        without("--output", 1),
        twice,
        unknown,
        short,
    ];
    for words in &outside {
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        let (status, out, err) = case.said(&words);
        assert_eq!((status, out.as_str()), (Some(2), ""), "{words:?}");
        let usage = "usage: release-descriptor write --record RECORD --deployment FILE --laid \
                     HOST FILE --output NEW\n";
        assert!(err.starts_with(usage), "{words:?}: {err}");
        assert_eq!(
            case.standing(),
            before,
            "{words:?}: the run changed the directory"
        );
    }
    let with_output = |output: &str| -> Vec<String> {
        let mut words = without("--output", 1);
        words.extend(["--output".to_owned(), output.to_owned()]);
        words
    };
    let run = |words: &[String]| {
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        case.said(&words)
    };
    let line = "the output out/descriptor is refused: the path is not absolute";
    case.left_unchanged(run(&with_output("out/descriptor")), fault(line), &before);
    let line = format!("the output {record} is refused: an entry stands at that path");
    case.left_unchanged(run(&with_output(&record)), fault(&line), &before);
    let absent = case.text("no-record");
    let mut words = without("--record", 1);
    words.extend(["--record".to_owned(), absent.clone()]);
    let line = format!("the file {absent} is not read: No such file or directory (os error 2)");
    case.left_unchanged(run(&words), fault(&line), &before);
    let mut words = whole.clone();
    words.extend(["--laid".to_owned(), "host-a".to_owned(), case.text("out")]);
    let line = format!(
        "the laid file {} is not read: not a regular file",
        case.text("out")
    );
    case.left_unchanged(run(&words), fault(&line), &before);
}
