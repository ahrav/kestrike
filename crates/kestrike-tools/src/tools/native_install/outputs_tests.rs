use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::mpsc::channel;
use std::time::Duration;

use super::{
    FILES, RULE, Refused, named, named_output, read, recorded_in, standing_by, tree_by, tree_word,
    unnamed, unnamed_outputs,
};
use crate::paths::tests::Scratch;
use crate::red_green::evidence::tests::mkfifo;
use crate::tools::json_field::document::Stop;

const KEPT: &str = "0123456789abcdef";
const HEAD: &str = "Target: t. Flags: -Inative\nHeader digest: 1\n";

#[track_caller]
fn refusal(answer: Result<String, Stop>) -> String {
    let stop = answer.expect_err("the word is refused");
    assert_eq!(
        (stop.code, stop.named, stop.stdout.as_str()),
        (1, true, ""),
        "{}",
        stop.stderr
    );
    stop.stderr
}

#[test]
fn a_record_names_the_output_of_its_one_output_line_under_either_line_ending() {
    let both = format!("{HEAD}Output: {KEPT}\n").replace('\n', "\r\n");
    let rows: [(&str, Vec<u8>); 5] = [
        ("line feeds", format!("{HEAD}Output: {KEPT}\n").into()),
        ("carriage returns and line feeds", both.into()),
        ("no last line feed", format!("{HEAD}Output: {KEPT}").into()),
        ("the first line", format!("Output: {KEPT}\n{HEAD}").into()),
        (
            "a byte that is no UTF-8 in another line",
            [b"Note: \xff\n".as_slice(), b"Output: 0123456789abcdef\n"].concat(),
        ),
    ];
    for (row, bytes) in rows {
        assert_eq!(named(&bytes), Some("0123456789abcdef"), "{row}");
    }
}

#[test]
fn a_record_of_another_form_names_no_output() {
    let other = "fedcba9876543210";
    let rows: [(&str, String); 20] = [
        ("no bytes", String::new()),
        ("no output line", HEAD.to_owned()),
        ("an empty value", format!("{HEAD}Output: \n")),
        (
            "two values",
            format!("{HEAD}Output: {other}\nOutput: {KEPT}\n"),
        ),
        (
            "one value twice",
            format!("{HEAD}Output: {KEPT}\nOutput: {KEPT}\n"),
        ),
        (
            "an empty second line",
            format!("{HEAD}Output: {KEPT}\nOutput: \n"),
        ),
        (
            "an empty first line",
            format!("{HEAD}Output: \nOutput: {KEPT}\n"),
        ),
        (
            "a space in the value",
            format!("{HEAD}Output: 01234567 9abcdef\n"),
        ),
        (
            "a space behind the value",
            format!("{HEAD}Output: {KEPT} \n"),
        ),
        ("a path of the name", format!("{HEAD}Output: ./{KEPT}\n")),
        (
            "a slash behind the name",
            format!("{HEAD}Output: {KEPT}/\n"),
        ),
        (
            "upper-case digits",
            format!("{HEAD}Output: 0123456789ABCDEF\n"),
        ),
        ("15 digits", format!("{HEAD}Output: 0123456789abcde\n")),
        ("17 digits", format!("{HEAD}Output: {KEPT}0\n")),
        (
            "a NUL for a digit",
            format!("{HEAD}Output: 0123456\x0089abcdef\n"),
        ),
        (
            "a NUL among 16 digits",
            format!("{HEAD}Output: 01234567\x0089abcdef\n"),
        ),
        (
            "a carriage return ahead of an output field",
            format!("Source: s\rOutput: {other}\n{HEAD}Output: {KEPT}\n"),
        ),
        ("a last carriage return", format!("{HEAD}Output: {KEPT}\r")),
        (
            "a last carriage return behind a line that follows the digits",
            format!("{HEAD}Output: {KEPT}\nSource: s\r"),
        ),
        (
            "two carriage returns at a line's end",
            format!("{HEAD}Output: {KEPT}\r\r\n"),
        ),
    ];
    for (row, text) in rows {
        assert_eq!(named(text.as_bytes()), None, "{row}");
    }
}

fn bounded<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static, fifo: &Path) -> T {
    let (sender, receiver) = channel();
    std::thread::spawn(move || sender.send(work()));
    let answer = receiver.recv_timeout(Duration::from_secs(20));
    // Opening the FIFO for reading and writing releases a reader blocked in its open.
    let _ = fs::OpenOptions::new().read(true).write(true).open(fifo);
    answer.expect("the read returns without a writer at the FIFO")
}

#[test]
fn a_read_takes_a_regular_file_and_refuses_a_link_a_fifo_and_a_directory_without_a_wait() {
    let scratch = Scratch::new("outputs-read");
    let root = scratch.0.clone();
    fs::write(root.join("file"), "bytes").unwrap();
    symlink("file", root.join("link")).unwrap();
    fs::create_dir(root.join("directory")).unwrap();
    mkfifo(&root.join("fifo"));
    assert_eq!(read(&root.join("file")).ok(), Some(b"bytes".to_vec()));
    for name in ["link", "directory", "fifo"] {
        let entry = root.join(name);
        let refused = bounded(move || read(&entry), &root.join("fifo"));
        assert!(
            matches!(refused, Err(Refused::Irregular)),
            "{name}: {refused:?}"
        );
    }
    let absent = read(&root.join("absent"));
    assert!(matches!(absent, Err(Refused::Unread(_))), "{absent:?}");
}

struct Tree {
    _scratch: Scratch,
    generated: PathBuf,
}

impl Tree {
    fn record(&self, name: &str, text: &str) -> PathBuf {
        let record = self.generated.join("installs").join(name);
        fs::write(&record, text).unwrap();
        record
    }

    fn output(&self, name: &str) -> PathBuf {
        let output = self.generated.join("outputs").join(name);
        fs::create_dir(&output).unwrap();
        for file in FILES {
            fs::write(output.join(file), file).unwrap();
        }
        output
    }

    fn answer(&self) -> Result<String, Stop> {
        let own = self.generated.join("installs/own");
        unnamed_outputs(self.generated.as_os_str(), own.as_os_str())
    }
}

const OTHER: &str = "fedcba9876543210";
const UNNAMED: &str = "00000000000000aa";

fn tree(label: &str) -> Tree {
    let scratch = Scratch::new(label);
    let generated = scratch.0.join("generated");
    for directory in ["installs", "outputs"] {
        fs::create_dir_all(generated.join(directory)).unwrap();
    }
    let tree = Tree {
        _scratch: scratch,
        generated,
    };
    tree.record("own", &format!("{HEAD}Output: {KEPT}\n"));
    tree.record(".hidden", &format!("{HEAD}Output: {OTHER}\r\n"));
    for name in [KEPT, OTHER, UNNAMED] {
        tree.output(name);
    }
    tree
}

#[test]
fn the_answer_is_each_output_that_no_record_names_in_byte_order() {
    let tree = tree("outputs-unnamed");
    assert_eq!(tree.answer(), Ok(format!("{UNNAMED}\n")));
    tree.output("00000000000000a9");
    assert_eq!(tree.answer(), Ok(format!("00000000000000a9\n{UNNAMED}\n")));
    fs::remove_file(tree.generated.join("installs/.hidden")).unwrap();
    let three = format!("00000000000000a9\n{UNNAMED}\n{OTHER}\n");
    assert_eq!(tree.answer(), Ok(three));
    let names = unnamed(&tree.generated, &tree.generated.join("installs/own")).unwrap();
    assert!(
        !names.contains(KEPT),
        "the run's own output is named: {names:?}"
    );
}

#[test]
fn a_directory_short_of_a_file_is_answered_where_no_record_names_it_and_refused_where_one_does() {
    for kept in 0..FILES.len() {
        let tree = tree("outputs-short");
        for name in [UNNAMED, OTHER] {
            for file in &FILES[kept..] {
                fs::remove_file(tree.generated.join("outputs").join(name).join(file)).unwrap();
            }
        }
        assert_eq!(
            refusal(tree.answer()),
            other_entries(&tree, OTHER),
            "a named output of {kept} files"
        );
        fs::remove_file(tree.generated.join("installs/.hidden")).unwrap();
        assert_eq!(
            tree.answer(),
            Ok(format!("{UNNAMED}\n{OTHER}\n")),
            "two unnamed directories of {kept} files"
        );
    }
}

#[test]
fn an_output_that_two_records_name_stays_while_one_of_them_names_it() {
    let tree = tree("outputs-twins");
    let twin = tree.record("twin", &format!("{HEAD}Output: {KEPT}\n"));
    assert_eq!(tree.answer(), Ok(format!("{UNNAMED}\n")));
    tree.record("own", &format!("{HEAD}Output: {OTHER}\n"));
    assert_eq!(tree.answer(), Ok(format!("{UNNAMED}\n")));
    fs::remove_file(twin).unwrap();
    assert_eq!(tree.answer(), Ok(format!("{UNNAMED}\n{KEPT}\n")));
}

#[test]
fn a_listing_of_the_records_that_fails_behind_its_first_entries_is_refused() {
    let tree = tree("outputs-cut-listing");
    let installs = tree.generated.join("installs");
    let (own, hidden) = (installs.join("own"), installs.join(".hidden"));
    let listed = [Ok(own.clone()), Ok(hidden.clone())];
    let whole = recorded_in(&installs, &own, Ok(listed.into_iter()));
    let names = [(KEPT.to_owned(), own.clone()), (OTHER.to_owned(), hidden)];
    assert_eq!(whole, Ok(names.into()));
    let cut = [
        Ok(own.clone()),
        Err(std::io::Error::other("the listing was cut")),
    ];
    let refused = recorded_in(&installs, &own, Ok(cut.into_iter()));
    let unlisted = format!(
        "{} cannot be listed, so every output stays: ",
        installs.display()
    );
    assert_eq!(refused, Err(format!("{unlisted}the listing was cut")));
    let unopened = Err::<std::iter::Empty<_>, _>(std::io::Error::other("no open"));
    let refused = recorded_in(&installs, &own, unopened);
    assert_eq!(refused, Err(format!("{unlisted}no open")));
}

#[test]
fn a_mount_that_differs_or_that_the_kernel_does_not_report_is_refused_on_one_device() {
    let made = tree("outputs-mounts");
    let generated = &made.generated;
    let outputs = generated.join("outputs");
    let one = |_: &Path| Ok(Some(1));
    assert_eq!(tree_by(generated, "", &one), Ok(()));
    let standing = standing_by(&outputs, &one).map(|names| names.len());
    assert_eq!(standing, Ok(3));
    let unreported = |_: &Path| Ok(None);
    let no_mount = "the kernel's statx reports no mount ID";
    assert_eq!(
        tree_by(generated, "", &unreported),
        Err(format!(
            "{} cannot be listed: {no_mount}",
            generated.display()
        ))
    );
    assert_eq!(
        standing_by(&outputs, &unreported),
        Err(format!(
            "{} cannot be listed, so every output stays: {no_mount}",
            outputs.display()
        ))
    );
    let entry_unreported = |path: &Path| Ok((!path.ends_with(UNNAMED)).then_some(1));
    assert_eq!(
        standing_by(&outputs, &entry_unreported),
        Err(format!(
            "reading the output {} failed, so every output stays: {no_mount}",
            outputs.join(UNNAMED).display()
        ))
    );
    let outputs_elsewhere = |path: &Path| Ok(Some(if path.ends_with("outputs") { 2 } else { 1 }));
    assert_eq!(
        tree_by(generated, "", &outputs_elsewhere),
        Err(format!(
            "{} stands on another mount than {}",
            outputs.display(),
            generated.display()
        ))
    );
    let entry_elsewhere = |path: &Path| Ok(Some(if path.ends_with(UNNAMED) { 2 } else { 1 }));
    assert_eq!(
        standing_by(&outputs, &entry_elsewhere),
        Err(no_output(&made, UNNAMED))
    );
}

#[test]
fn tree_takes_three_directories_and_refuses_a_link_a_file_and_an_absent_one_by_its_name() {
    let made = tree("outputs-tree");
    let generated = &made.generated;
    assert_eq!(tree_word(generated.as_os_str()), Ok(String::new()));
    let elsewhere = generated.with_file_name("elsewhere");
    for name in ["installs", "outputs"] {
        let directory = generated.join(name);
        let no_directory = format!("{} is no directory", directory.display());
        fs::rename(&directory, &elsewhere).unwrap();
        let reason = refusal(tree_word(generated.as_os_str()));
        let head = format!("{} cannot be listed: ", directory.display());
        assert!(reason.starts_with(&head), "an absent {name}: {reason}");
        symlink(&elsewhere, &directory).unwrap();
        let linked = refusal(tree_word(generated.as_os_str()));
        assert_eq!(linked, no_directory, "a linked {name}");
        fs::remove_file(&directory).unwrap();
        fs::write(&directory, "").unwrap();
        let file = refusal(tree_word(generated.as_os_str()));
        assert_eq!(file, no_directory, "a file at {name}");
        fs::remove_file(&directory).unwrap();
        fs::rename(&elsewhere, &directory).unwrap();
    }
    let linked = generated.with_file_name("linked");
    symlink(generated, &linked).unwrap();
    assert_eq!(
        refusal(tree_word(linked.as_os_str())),
        format!("{} is no directory", linked.display())
    );
    assert_eq!(tree_word(generated.as_os_str()), Ok(String::new()));
    assert_eq!(made.answer(), Ok(format!("{UNNAMED}\n")));
}

type Planted = fn(&Tree) -> String;

fn irregular(tree: &Tree, name: &str) -> String {
    let record = tree.generated.join("installs").join(name);
    format!(
        "the install record {} is no regular file, so every output stays",
        record.display()
    )
}

fn no_output(tree: &Tree, name: &str) -> String {
    let entry = tree.generated.join("outputs").join(name);
    format!(
        "the entry {} is no output, so every output stays: an output is a directory of the mount \
         of {}, named by 16 lowercase hexadecimal digits",
        entry.display(),
        tree.generated.join("outputs").display()
    )
}

fn other_entries(tree: &Tree, name: &str) -> String {
    let output = tree.generated.join("outputs").join(name);
    format!(
        "the output {} holds other entries than the regular files bindings.rs, layout.inc, \
         layout_table.rs, so every output stays",
        output.display()
    )
}

fn no_directory(tree: &Tree, name: &str) -> String {
    let directory = tree.generated.join(name);
    format!(
        "{} is no directory, so every output stays",
        directory.display()
    )
}

const REFUSED: [(&str, Planted); 16] = [
    ("a linked installs directory", |tree| {
        let installs = tree.generated.join("installs");
        fs::rename(&installs, tree.generated.join("elsewhere")).unwrap();
        symlink("elsewhere", &installs).unwrap();
        no_directory(tree, "installs")
    }),
    ("a linked outputs directory", |tree| {
        let outputs = tree.generated.join("outputs");
        fs::rename(&outputs, tree.generated.join("elsewhere")).unwrap();
        symlink("elsewhere", &outputs).unwrap();
        no_directory(tree, "outputs")
    }),
    ("a linked record", |tree| {
        symlink("own", tree.generated.join("installs/linked")).unwrap();
        irregular(tree, "linked")
    }),
    ("a FIFO among the records", |tree| {
        mkfifo(&tree.generated.join("installs/fifo"));
        irregular(tree, "fifo")
    }),
    ("a directory among the records", |tree| {
        fs::create_dir(tree.generated.join("installs/directory")).unwrap();
        irregular(tree, "directory")
    }),
    ("a record with an empty second output line", |tree| {
        let text = format!("{HEAD}Output: {KEPT}\nOutput: \n");
        let record = tree.record("twice", &text);
        let shown = record.display();
        format!("the install record {shown} names no output, so every output stays: {RULE}")
    }),
    ("a listing that lacks the run's record", |tree| {
        let installs = tree.generated.join("installs");
        fs::rename(installs.join("own"), installs.join("moved")).unwrap();
        format!(
            "{} lists no install record {}, so every output stays",
            installs.display(),
            installs.join("own").display()
        )
    }),
    ("a record that names an output the tree lacks", |tree| {
        let outputs = tree.generated.join("outputs");
        fs::remove_dir_all(outputs.join(OTHER)).unwrap();
        format!(
            "the install record {} names the output {OTHER}, which {} lacks, so every output stays",
            tree.generated.join("installs/.hidden").display(),
            outputs.display()
        )
    }),
    ("a kept output with a linked file", |tree| {
        let file = tree.generated.join("outputs").join(KEPT).join("layout.inc");
        fs::rename(&file, tree.generated.join("layout.inc")).unwrap();
        symlink("../../layout.inc", &file).unwrap();
        other_entries(tree, KEPT)
    }),
    ("an unnamed output with a linked file", |tree| {
        let file = tree
            .generated
            .join("outputs")
            .join(UNNAMED)
            .join("bindings.rs");
        fs::remove_file(&file).unwrap();
        symlink(
            tree.generated
                .join("outputs")
                .join(KEPT)
                .join("bindings.rs"),
            &file,
        )
        .unwrap();
        other_entries(tree, UNNAMED)
    }),
    ("an upper-case directory name", |tree| {
        tree.output("0123456789ABCDEF");
        no_output(tree, "0123456789ABCDEF")
    }),
    ("a file among the outputs", |tree| {
        fs::write(tree.generated.join("outputs/README"), "").unwrap();
        no_output(tree, "README")
    }),
    ("a link to an output among the outputs", |tree| {
        symlink(KEPT, tree.generated.join("outputs/00000000000000ab")).unwrap();
        no_output(tree, "00000000000000ab")
    }),
    ("a further file in an output", |tree| {
        fs::write(
            tree.generated.join("outputs").join(UNNAMED).join("notes"),
            "",
        )
        .unwrap();
        other_entries(tree, UNNAMED)
    }),
    ("an output short of a file", |tree| {
        fs::remove_file(
            tree.generated
                .join("outputs")
                .join(KEPT)
                .join("layout_table.rs"),
        )
        .unwrap();
        other_entries(tree, KEPT)
    }),
    ("a directory in an output", |tree| {
        fs::create_dir(tree.generated.join("outputs").join(OTHER).join("nested")).unwrap();
        other_entries(tree, OTHER)
    }),
];

fn entries(generated: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut ahead = vec![generated.to_path_buf()];
    while let Some(directory) = ahead.pop() {
        for entry in fs::read_dir(&directory).unwrap() {
            let entry = entry.unwrap();
            if entry.file_type().unwrap().is_dir() {
                ahead.push(entry.path());
            }
            found.push(entry.path());
        }
    }
    found.sort();
    found
}

#[test]
fn a_tree_of_another_form_is_refused_by_its_entry_s_name_with_every_entry_in_place() {
    for (row, planted) in REFUSED {
        let tree = tree("outputs-refused");
        let expected = planted(&tree);
        let standing = entries(&tree.generated);
        let fifo = tree.generated.join("installs/fifo");
        let (generated, own) = (tree.generated.clone(), tree.generated.join("installs/own"));
        let answer = bounded(
            move || unnamed_outputs(generated.as_os_str(), own.as_os_str()),
            &fifo,
        );
        assert!(answer.is_err(), "{row}: {answer:?}");
        assert_eq!(refusal(answer), expected, "{row}");
        assert_eq!(entries(&tree.generated), standing, "{row}");
    }
}

#[test]
fn a_directory_that_cannot_be_listed_or_holds_no_record_is_refused() {
    let tree = tree("outputs-unlisted");
    let installs = tree.generated.join("installs");
    let head = format!(
        "{} cannot be listed, so every output stays: ",
        installs.display()
    );
    fs::set_permissions(&installs, fs::Permissions::from_mode(0o300)).unwrap();
    let listed = fs::read_dir(&installs).is_ok();
    let refused = tree.answer();
    fs::set_permissions(&installs, fs::Permissions::from_mode(0o700)).unwrap();
    if listed {
        eprintln!("skipped: this user lists a mode 0300 directory, as root does");
    } else {
        let reason = refusal(refused);
        assert!(reason.starts_with(&head), "{reason}");
    }
    for record in ["own", ".hidden"] {
        fs::remove_file(installs.join(record)).unwrap();
    }
    let empty = format!(
        "{} lists no install record {}, so every output stays",
        installs.display(),
        installs.join("own").display()
    );
    assert_eq!(refusal(tree.answer()), empty);
    fs::remove_dir(&installs).unwrap();
    let reason = refusal(tree.answer());
    assert!(reason.starts_with(&head), "{reason}");
}

#[test]
fn named_output_prints_the_name_of_a_record_and_refuses_a_file_of_another_form() {
    let tree = tree("outputs-named");
    let own = tree.generated.join("installs/own");
    assert_eq!(named_output(own.as_os_str()), Ok(format!("{KEPT}\n")));
    let rows = [
        ("returned", format!("{HEAD}Output: {KEPT}\r")),
        (
            "lineage",
            format!("{HEAD}Output: {KEPT}\nSource: s\rOutput: {OTHER}\n"),
        ),
    ];
    for (name, text) in rows {
        let record = tree.record(name, &text);
        let expected = format!("{} is no install record: {RULE}", record.display());
        assert_eq!(
            refusal(named_output(record.as_os_str())),
            expected,
            "{name}"
        );
    }
    let link = tree.generated.join("installs/linked");
    symlink("own", &link).unwrap();
    let expected = format!("{} is no regular file", link.display());
    assert_eq!(refusal(named_output(link.as_os_str())), expected);
    let absent = tree.generated.join("installs/absent");
    let head = format!("reading {} failed: ", absent.display());
    let reason = refusal(named_output(absent.as_os_str()));
    assert!(reason.starts_with(&head), "{reason}");
}
