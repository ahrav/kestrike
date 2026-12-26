//! Program-header reading over synthetic ELF64 files: the interpreter, an
//! audit request in the dynamic section, and malformed files; and the
//! archive of a static file and of one whose interpreter is a test
//! script.

use std::cell::Cell;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use super::elf::interpreter;
use super::publish_tests::{assert_full, built_from, flip_keeping_mtime, reads, traced};
use super::{Archive, Error, Invalid, Unfinished, publish};
use crate::step::Step;
use crate::store::fixture::{Case, observed, observed_stamped, processes, stamped};
use crate::store::open_host;

/// Under [`stamped`], every identity reports `STAMP` as its status-change
/// time, so a rewrite that keeps a file's device, inode, size and
/// modification time keeps its whole identity.
const STAMP: (i64, i64) = (1, 0);

const PT_INTERP: u32 = 3;
const PT_DYNAMIC: u32 = 2;
const DT_NEEDED: u64 = 1;
const DT_RPATH: u64 = 15;
const DT_RUNPATH: u64 = 29;
const DT_DEPAUDIT: u64 = 0x6fff_fefb;
const DT_AUDIT: u64 = 0x6fff_fefc;

/// An ELF64 little-endian file whose program headers name `segments`, each
/// a type and its bytes, placed after the header table.
fn elf(segments: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let segments: Vec<_> = segments
        .iter()
        .cloned()
        .chain((!segments.is_empty()).then_some((1, vec![0; 1])))
        .collect();
    let mut header = vec![0; 64];
    header[..6].copy_from_slice(b"\x7fELF\x02\x01");
    header[16..18].copy_from_slice(&2u16.to_le_bytes());
    header[18..20].copy_from_slice(&native().to_le_bytes());
    header[32..40].copy_from_slice(&64u64.to_le_bytes());
    header[54..56].copy_from_slice(&56u16.to_le_bytes());
    let count = u16::try_from(segments.len()).expect("few segments");
    header[56..58].copy_from_slice(&count.to_le_bytes());
    let mut offset = 64 + 56 * segments.len() as u64;
    let mut body = Vec::new();
    for (kind, bytes) in &segments {
        let mut entry = vec![0; 56];
        entry[..4].copy_from_slice(&kind.to_le_bytes());
        entry[8..16].copy_from_slice(&offset.to_le_bytes());
        if *kind == 1 {
            entry[4..8].copy_from_slice(&1u32.to_le_bytes());
            let address = 0x400000 + offset;
            entry[16..24].copy_from_slice(&address.to_le_bytes());
            header[24..32].copy_from_slice(&address.to_le_bytes());
        }
        entry[32..40].copy_from_slice(&(bytes.len() as u64).to_le_bytes());
        header.extend(entry);
        body.extend_from_slice(bytes);
        offset += bytes.len() as u64;
    }
    header.extend(body);
    header
}

/// This host's `e_machine`.
fn native() -> u16 {
    match std::env::consts::ARCH {
        "x86_64" => 62,
        "aarch64" => 183,
        "riscv64" => 243,
        arch => panic!("no ELF machine number for {arch}"),
    }
}

fn dynamic(tags: &[u64]) -> (u32, Vec<u8>) {
    let bytes = tags
        .iter()
        .flat_map(|&tag| [tag.to_le_bytes(), [0; 8]])
        .flatten()
        .collect();
    (PT_DYNAMIC, bytes)
}

fn interp(path: &[u8]) -> (u32, Vec<u8>) {
    (PT_INTERP, path.to_vec())
}

fn read(case: &Case, bytes: &[u8]) -> Result<Option<String>, Invalid> {
    let path = case.root.join("executable");
    fs::write(&path, bytes).expect("it is written");
    interpreter(&open_host(&path).expect("it opens"))
}

/// The interpreter path is read without its terminator, a static file
/// names none, a `RUNPATH` is admitted, and an audit or dependency-audit
/// entry or an `RPATH` before the dynamic section's end is refused; one
/// after its end is not read.
#[test]
fn the_interpreter_is_read_and_an_audit_request_is_refused() {
    let case = Case::new();
    let ld = interp(b"/lib/ld.so\0");
    let linked = elf(&[ld.clone(), dynamic(&[DT_NEEDED, 0])]);
    assert_eq!(
        read(&case, &linked).expect("it reads").as_deref(),
        Some("/lib/ld.so")
    );
    assert_eq!(read(&case, &elf(&[dynamic(&[0])])).expect("it reads"), None);
    let runpath = elf(&[ld.clone(), dynamic(&[DT_NEEDED, DT_RUNPATH, 0])]);
    assert_eq!(
        read(&case, &runpath)
            .expect("RUNPATH is accepted")
            .as_deref(),
        Some("/lib/ld.so")
    );
    for tags in [[DT_RPATH, DT_RUNPATH, 0], [DT_RUNPATH, DT_RPATH, 0]] {
        assert_eq!(
            read(&case, &elf(&[ld.clone(), dynamic(&tags)]))
                .expect("RUNPATH disables RPATH")
                .as_deref(),
            Some("/lib/ld.so")
        );
    }
    let rpath = elf(&[ld.clone(), dynamic(&[DT_NEEDED, DT_RPATH, 0])]);
    assert!(
        matches!(read(&case, &rpath), Err(Invalid::Elf(why)) if why.contains("RPATH")),
        "an RPATH is refused"
    );
    for tag in [DT_AUDIT, DT_DEPAUDIT] {
        let audited = elf(&[ld.clone(), dynamic(&[DT_NEEDED, tag, 0])]);
        assert!(
            matches!(read(&case, &audited), Err(Invalid::Audit)),
            "{tag:x}"
        );
    }
    let ended = elf(&[ld, dynamic(&[DT_NEEDED, 0, DT_AUDIT, DT_RPATH])]);
    assert_eq!(
        read(&case, &ended)
            .expect("tags after NULL are ignored")
            .as_deref(),
        Some("/lib/ld.so")
    );
}

/// Another file kind, a 32-bit or big-endian file, a relocatable object,
/// a file for another machine, program headers of another size than
/// ELF64's or none, a segment past its read bound, a truncated header or
/// segment, an unterminated, relative or second interpreter path, a file
/// that needs libraries and names no interpreter, and a dynamic section
/// with no terminating entry or a partial one are refused, each for its
/// own reason.
#[test]
fn malformed_executables_are_refused() {
    let case = Case::new();
    let linked = elf(&[interp(b"/lib/ld.so\0")]);
    let mut narrow = linked.clone();
    narrow[4] = 1;
    let mut big = linked.clone();
    big[5] = 2;
    let mut object = linked.clone();
    object[16] = 1;
    let mut foreign = linked.clone();
    foreign[18..20].copy_from_slice(&(native() ^ 1).to_le_bytes());
    let mut short = linked.clone();
    short[54..56].copy_from_slice(&39u16.to_le_bytes());
    let mut long = linked.clone();
    long[54..56].copy_from_slice(&64u16.to_le_bytes());
    let mut oversize = linked.clone();
    oversize[64 + 32..64 + 40].copy_from_slice(&((1u64 << 20) + 1).to_le_bytes());
    let mut many = linked.clone();
    many[56..58].copy_from_slice(&1171u16.to_le_bytes());
    let mut xnum = linked.clone();
    xnum[56..58].copy_from_slice(&u16::MAX.to_le_bytes());
    let mut far = linked.clone();
    far[32..40].copy_from_slice(&u64::MAX.to_le_bytes());
    let mut far_segment = linked.clone();
    far_segment[72..80].copy_from_slice(&(1u64 << 63).to_le_bytes());
    let (_, mut partial) = dynamic(&[1, 0]);
    partial.truncate(24);
    for (label, bytes, reason) in [
        ("script", b"#!/bin/sh\n".repeat(8), "no ELF64"),
        ("32-bit", narrow, "no ELF64"),
        ("big-endian", big, "no ELF64"),
        ("object", object, "no executable"),
        ("foreign", foreign, "built for machine"),
        ("short entries", short, "another size"),
        ("long entries", long, "another size"),
        ("no headers", elf(&[]), "no program header"),
        ("too many", many, "headers past"),
        ("extended count", xnum, "headers past"),
        ("far table", far, "truncated"),
        ("far segment", far_segment, "truncated"),
        (
            "short final header",
            linked[..64 + 56 + 40].to_vec(),
            "truncated",
        ),
        (
            "needs",
            elf(&[dynamic(&[DT_NEEDED, 0])]),
            "names no interpreter",
        ),
        ("oversize", oversize, "read bound"),
        ("short header", linked[..40].to_vec(), "truncated"),
        (
            "short segment",
            linked[..linked.len() - 2].to_vec(),
            "truncated",
        ),
        (
            "unterminated",
            elf(&[interp(b"/lib/ld.so")]),
            "unterminated",
        ),
        ("relative", elf(&[interp(b"ld.so\0")]), "is relative"),
        ("dotted", elf(&[interp(b"./ld.so\0")]), "is relative"),
        (
            "two interpreters",
            elf(&[interp(b"/lib/ld.so\0"), interp(b"/lib/other.so\0")]),
            "more than one",
        ),
        ("unended", elf(&[dynamic(&[1, 1])]), "no terminating"),
        ("partial", elf(&[(PT_DYNAMIC, partial)]), "no terminating"),
    ] {
        let refused = read(&case, &bytes);
        assert!(
            matches!(&refused, Err(Invalid::Elf(why)) if why.contains(reason)),
            "{label}: {refused:?}"
        );
    }
}

/// A static file names no interpreter, so its archive records no loader
/// and no library, and verifies before and after a use.
#[test]
fn a_static_executable_archives_with_no_loader_or_library() {
    let _processes = processes();
    let case = Case::new();
    let path = case.root.join("static");
    fs::write(&path, elf(&[dynamic(&[0])])).expect("it is written");
    let output = case.root.join("archive");
    let mut archive = publish(&output, &built_from(&path)).expect("it publishes");
    assert_eq!(archive.record().loader, None);
    assert!(archive.record().libraries.is_empty());
    archive
        .verify()
        .expect("it verifies")
        .finish()
        .expect("it verifies after the use");
}

/// An executable that requests an audit module is refused before the
/// archive's directory is created.
#[test]
fn an_audited_executable_is_refused_before_anything_is_written() {
    let case = Case::new();
    let path = case.root.join("audited");
    fs::write(
        &path,
        elf(&[interp(b"/lib/ld.so\0"), dynamic(&[DT_AUDIT, 0])]),
    )
    .expect("it is written");
    let built = super::publish_tests::built_from(&path);
    let output = case.root.join("archive");
    let refused = publish(&output, &built).expect_err("it is refused");
    assert!(
        matches!(refused, Error::Invalid(Invalid::Audit)),
        "{refused:?}"
    );
    assert!(!Path::new(&output).exists());
}

/// A dynamic executable whose interpreter is the shell script `script`,
/// in `case.root`: the script's path and the executable's.
fn scripted_worker(case: &Case, script: &str) -> (PathBuf, PathBuf) {
    let loader = case.root.join("loader");
    fs::write(&loader, script).expect("it is written");
    fs::set_permissions(&loader, fs::Permissions::from_mode(0o700)).expect("it is chmodded");
    let mut terminated = loader
        .to_str()
        .expect("the path is UTF-8")
        .as_bytes()
        .to_vec();
    terminated.push(0);
    let worker = case.root.join("dynamic");
    fs::write(&worker, elf(&[interp(&terminated), dynamic(&[0])])).expect("it is written");
    (loader, worker)
}

/// Each row names one file a verification digests: a label, and the
/// file's path in the archive of [`library_archive`], or `None` for the
/// host interpreter.
const DIGESTED: [(&str, Option<&str>); 6] = [
    ("interpreter", None),
    ("executable", Some("worker")),
    ("record", Some("build")),
    ("lockfile", Some("Cargo.lock")),
    ("first library", Some("lib/liba.so.1")),
    ("last library", Some("lib/libb.so.1")),
];

fn distinct_library(name: &str) -> Vec<u8> {
    let mut bytes = elf(&[dynamic(&[0])]);
    bytes.push(name.as_bytes()[3]);
    bytes
}

/// `library_archive` publishes a dynamic executable with the libraries
/// `liba.so.1` and `libb.so.1` under `case.root` and returns the
/// interpreter's path and the archive's. The interpreter is a test
/// script that runs the shell line `first`, lists both libraries from
/// its search path and exits 0.
fn library_archive(case: &Case, first: &str) -> (PathBuf, PathBuf) {
    let root = case.root.canonicalize().expect("it resolves");
    let sources = root.join("sources");
    fs::create_dir(&sources).expect("it is made");
    for library in ["liba.so.1", "libb.so.1"] {
        fs::write(sources.join(library), distinct_library(library)).expect("it is written");
    }
    let script = format!(
        "#!/bin/sh\n\
         d=\"${{LD_LIBRARY_PATH:-/missing-search-path}}\"\n\
         {first}\n\
         echo \"liba.so.1 => $d/liba.so.1 (0x1)\"\n\
         echo \"libb.so.1 => $d/libb.so.1 (0x2)\"\n\
         exit 0\n"
    );
    let (loader, worker) = scripted_worker(case, &script);
    let output = root.join("archive");
    super::publish::publish_with(&output, &built_from(&worker), Some(sources.as_os_str()))
        .expect("it publishes");
    (loader, output)
}

/// Each verification rereads the archive's files. If a same-size rewrite
/// preserves the host interpreter's identity under [`stamped`], `verify`
/// returns `Invalid::Digest` with the interpreter's path before the
/// rewritten interpreter runs.
#[test]
fn every_verification_reads_the_files_and_refuses_a_changed_interpreter() {
    let _processes = processes();
    let case = Case::new();
    let marker = case.root.join("ran");
    let script = format!("#!/bin/sh\n{}\nexit 0\n", count(&marker));
    let (loader, worker) = scripted_worker(&case, &script);
    let output = case.root.join("archive");
    publish(&output, &built_from(&worker)).expect("it publishes");
    let mut archive = Archive::load(&output).expect("it loads");
    assert!(
        archive.record().loader.is_some(),
        "the archive records the interpreter"
    );
    assert!(
        archive.record().libraries.is_empty(),
        "the interpreter's empty listing gives an empty library set"
    );
    let start = runs(&marker);
    let (first, full) = traced(|| archive.verify().map(drop));
    first.expect("it verifies");
    assert!(reads(&full) > 0, "the first verification reads the files");
    let once = runs(&marker);
    assert_eq!(
        once,
        start + 1,
        "the first verification runs the interpreter once"
    );
    let (second, again) = traced(|| archive.verify().map(drop));
    second.expect("it verifies");
    assert_full(&full, &again, "the second verification");
    assert_eq!(
        runs(&marker),
        once + 1,
        "the second verification runs the interpreter once"
    );
    let rewrite = changed_under_stamp(
        &mut archive,
        &loader,
        &marker,
        Point::BeforeUse,
        flip_keeping_mtime,
    );
    assert!(rewrite.held, "the rewrite keeps the interpreter's identity");
    assert!(
        rewrite.control,
        "the verification before the rewrite runs it"
    );
    let named = loader.display().to_string();
    let refused = &rewrite.refused;
    assert!(
        matches!(refused, Err(Invalid::Digest(entry)) if *entry == named),
        "{refused:?}"
    );
    assert!(!rewrite.rerun, "the rewritten interpreter does not run");
}

/// The indices of the read steps of one undisturbed verification of
/// `archive`, which its next verification takes at the same indices.
fn read_steps(archive: &mut Archive) -> Vec<usize> {
    let (first, reached) = traced(|| archive.verify().map(drop));
    first.expect("it verifies");
    let reads = reached.iter().enumerate();
    let reads: Vec<usize> = reads
        .filter_map(|(index, &step)| (step == Step::Read).then_some(index))
        .collect();
    assert!(!reads.is_empty(), "a verification reads");
    reads
}

/// Verifies `archive` with `act` run once, ahead of step `at`, and
/// requires that the verification reached that step.
fn verified_with_at(
    archive: &mut Archive,
    at: usize,
    act: impl FnOnce() + 'static,
) -> Result<(), Invalid> {
    let fired = Rc::new(Cell::new(false));
    let (noted, mut index, mut act) = (Rc::clone(&fired), 0, Some(act));
    let result = observed(
        move |_| {
            if index == at {
                act.take().expect("a step is reached once")();
                noted.set(true);
            }
            index += 1;
        },
        || archive.verify().map(drop),
    );
    assert!(fired.get(), "the verification ended ahead of step {at}");
    result
}

/// A test interpreter that appends a byte to `matched` for each listing
/// of a file whose bytes are those of `kept`, and to `other` for each
/// listing of another file.
fn comparing(kept: &Path, matched: &Path, other: &Path) -> String {
    format!(
        "#!/bin/sh\nif cmp -s \"$2\" {kept:?}; then {}; else {}; fi\nexit 0\n",
        count(matched),
        count(other)
    )
}

/// The listing starts the interpreter the verification read. Another file
/// takes the interpreter's name ahead of each read of a verification in
/// turn. The substitute never runs, and every such verification is
/// refused as changed: one whose interpreter opens as the substitute
/// before any listing, and one whose digest was read from the first file
/// behind a listing that ran that file. The last read of a verification
/// follows the interpreter's digest, so there the first file lists once,
/// behind the replacement.
#[test]
fn an_interpreter_replaced_at_any_read_of_a_verification_does_not_run() {
    let _processes = processes();
    let mut index = 0;
    loop {
        let case = Case::new();
        let (read, substituted) = (case.root.join("read"), case.root.join("substituted"));
        let script = format!("#!/bin/sh\n{}\nexit 0\n", count(&read));
        let (loader, worker) = scripted_worker(&case, &script);
        let output = case.root.join("archive");
        publish(&output, &built_from(&worker)).expect("it publishes");
        let mut archive = Archive::load(&output).expect("it loads");
        let steps = read_steps(&mut archive);
        let substitute = case.root.join("substitute");
        let script = format!("#!/bin/sh\n{}\nexit 0\n", count(&substituted));
        fs::write(&substitute, script).expect("it is written");
        fs::set_permissions(&substitute, fs::Permissions::from_mode(0o700))
            .expect("it is chmodded");
        let before = runs(&read);
        let at_swap = Rc::new(Cell::new(None));
        let (noted, counted) = (Rc::clone(&at_swap), read.clone());
        let refused = verified_with_at(&mut archive, steps[index], move || {
            noted.set(Some(runs(&counted)));
            fs::rename(&substitute, &loader).expect("the substitute takes the name");
        });
        let row = format!("read {index} of {}", steps.len());
        assert_eq!(
            runs(&substituted),
            0,
            "{row}: the listing ran the substitute"
        );
        assert!(
            matches!(refused, Err(Invalid::Changed)),
            "{row}: {refused:?}"
        );
        assert_eq!(
            at_swap.get(),
            Some(before),
            "{row}: a listing ahead of the read"
        );
        let listed = runs(&read) - before;
        let last = index + 1 == steps.len();
        assert!(
            listed == u64::from(last) || !last && listed <= 1,
            "{row}: {listed}"
        );
        if last {
            break;
        }
        index += 1;
    }
}

/// The listing lists the executable the verification read. Another
/// executable takes the worker's name ahead of each read of a
/// verification in turn. The interpreter is never given a file of other
/// bytes than the published executable's, and every such verification is
/// refused as changed. At the last read, which follows every digest, the
/// interpreter lists the published executable once, behind the
/// replacement.
#[test]
fn an_executable_replaced_at_any_read_of_a_verification_is_not_listed() {
    let _processes = processes();
    let mut index = 0;
    loop {
        let case = Case::new();
        let (kept, matched, other) = (
            case.root.join("kept"),
            case.root.join("matched"),
            case.root.join("other"),
        );
        let (_, worker) = scripted_worker(&case, &comparing(&kept, &matched, &other));
        fs::copy(&worker, &kept).expect("the executable is copied");
        let output = case.root.join("archive");
        publish(&output, &built_from(&worker)).expect("it publishes");
        let mut archive = Archive::load(&output).expect("it loads");
        let steps = read_steps(&mut archive);
        let substitute = case.root.join("substitute");
        let mut bytes = fs::read(&kept).expect("it reads");
        bytes.push(0);
        fs::write(&substitute, bytes).expect("it is written");
        fs::set_permissions(&substitute, fs::Permissions::from_mode(0o500))
            .expect("it is chmodded");
        let before = runs(&matched);
        let at_swap = Rc::new(Cell::new(None));
        let (noted, counted) = (Rc::clone(&at_swap), matched.clone());
        let archived = output.join("worker");
        let refused = verified_with_at(&mut archive, steps[index], move || {
            noted.set(Some(runs(&counted)));
            fs::rename(&substitute, &archived).expect("the substitute takes the name");
        });
        let row = format!("read {index} of {}", steps.len());
        assert_eq!(
            runs(&other),
            0,
            "{row}: the listing read another executable"
        );
        assert!(
            matches!(refused, Err(Invalid::Changed)),
            "{row}: {refused:?}"
        );
        assert_eq!(
            at_swap.get(),
            Some(before),
            "{row}: a listing ahead of the read"
        );
        let listed = runs(&matched) - before;
        let last = index + 1 == steps.len();
        assert!(
            listed == u64::from(last) || !last && listed <= 1,
            "{row}: {listed}"
        );
        if last {
            break;
        }
        index += 1;
    }
}

/// A publication's listing starts the interpreter whose digest the record
/// names. Another file takes the interpreter's name at the publication's
/// last read ahead of its first directory creation, counted among its
/// reads: that read follows the interpreter's digest and precedes the
/// listing. The listing runs the
/// first file once and the substitute never runs; the publication's
/// closing verification then refuses the name's new file.
#[test]
fn an_interpreter_replaced_behind_a_publication_s_digest_does_not_run() {
    let _processes = processes();
    let dry = Case::new();
    let (_, worker) = scripted_worker(&dry, "#!/bin/sh\nexit 0\n");
    let (first, reached) = traced(|| publish(&dry.root.join("archive"), &built_from(&worker)));
    first.expect("it publishes");
    let created = reached
        .iter()
        .position(|&step| step == Step::Mkdir)
        .expect("a publication creates its directory");
    let reads = |steps: &[Step]| steps.iter().filter(|&&step| step == Step::Read).count();
    let last = reads(&reached[..created]);
    assert!(last > 0, "a publication reads the interpreter");
    let case = Case::new();
    let (read, substituted) = (case.root.join("read"), case.root.join("substituted"));
    let script = format!("#!/bin/sh\n{}\nexit 0\n", count(&read));
    let (loader, worker) = scripted_worker(&case, &script);
    let substitute = case.root.join("substitute");
    let script = format!("#!/bin/sh\n{}\nexit 0\n", count(&substituted));
    fs::write(&substitute, script).expect("it is written");
    fs::set_permissions(&substitute, fs::Permissions::from_mode(0o700)).expect("it is chmodded");
    let built = built_from(&worker);
    let at_swap = Rc::new(Cell::new(None));
    let (noted, counted) = (Rc::clone(&at_swap), read.clone());
    let (mut read_steps, output) = (0, case.root.join("archive"));
    let published = observed(
        move |step| {
            read_steps += usize::from(step == Step::Read);
            if step == Step::Read && read_steps == last {
                noted.set(Some(runs(&counted)));
                fs::rename(&substitute, &loader).expect("the substitute takes the name");
            }
        },
        || publish(&output, &built).map(drop),
    );
    assert_eq!(
        at_swap.get(),
        Some(0),
        "the replacement, ahead of the listing"
    );
    assert_eq!(runs(&substituted), 0, "the substitute ran: {published:?}");
    assert_eq!(runs(&read), 1, "the first file's listing: {published:?}");
    assert!(
        matches!(&published, Err(Error::Incomplete(why)) if why.contains("the published archive")),
        "{published:?}"
    );
}

/// Each digest is read from the file the opening identities name. A file
/// of the same bytes takes the worker's name ahead of one step of a
/// verification, and the first file is back, with the directory's
/// modification time restored, ahead of the next step, under
/// [`observed_stamped`], so both readings of the identities agree. The
/// case moves that pair of steps from the record's read to the end of
/// the check's reads. The test interpreter records the inode of each file
/// it lists: every listing is of the published worker's inode, and where
/// the pair spans the worker's open the verification refuses the file it
/// opened as changed.
#[test]
fn a_file_of_the_same_bytes_at_the_worker_s_name_is_refused_at_its_open() {
    let _processes = processes();
    let refusals = refusals_with_a_stand_in(
        "worker",
        |reached| {
            let last = reached.iter().rposition(|&step| step == Step::Read);
            first_read(reached)..last.expect("it reads")
        },
        copied,
    );
    assert!(refusals > 0, "no pair of steps spanned the worker's open");
}

fn refusals_with_a_stand_in(
    entry: &str,
    steps: fn(&[Step]) -> std::ops::Range<usize>,
    stand_in: fn(&Path, &Path),
) -> usize {
    use std::os::unix::fs::MetadataExt;
    let (mut index, mut refusals) = (0, 0);
    loop {
        let case = Case::new();
        let listed = case.root.join("listed");
        let script = format!("#!/bin/sh\nstat -L -c %i \"$2\" >> {listed:?}\nexit 0\n");
        let (_, worker) = scripted_worker(&case, &script);
        let output = case.root.join("archive");
        publish(&output, &built_from(&worker)).expect("it publishes");
        let mut archive = Archive::load(&output).expect("it loads");
        let (first, reached) = stamped(STAMP, || traced(|| archive.verify().map(drop)));
        first.expect("it verifies");
        let steps: Vec<usize> = steps(&reached).collect();
        // A small XFS directory stores the inode numbers of `..` and of its entries in 4 bytes each,
        // or in 8 where one is past 32 bits, and its size, which its identity holds, follows. So
        // the entry moves aside below a parent of the archive's width, and a stand-in of the
        // entry's width takes its name: each new directory gets its number elsewhere on the disk.
        let wide = |at: &Path| fs::metadata(at).expect("it exists").ino() > u64::from(u32::MAX);
        let mut parents = (0..256).map(|number| case.root.join(format!("beside-{number}")));
        let beside = parents.find(|at| {
            fs::create_dir(at).expect("a parent is made");
            wide(at) == wide(&output)
        });
        let beside = beside.expect("a parent of the archive's width");
        let (archived, aside) = (output.join(entry), beside.join("aside"));
        let stood = beside.join("stood");
        let inode = fs::metadata(output.join("worker"))
            .expect("it exists")
            .ino();
        fs::write(&listed, "").expect("the listings start empty");
        let modified = fs::metadata(&output)
            .expect("it exists")
            .modified()
            .expect("it has an mtime");
        let (at, mut step, directory) = (steps[index], 0, output.clone());
        let moved = Rc::new(Cell::new(0));
        let noted = Rc::clone(&moved);
        let refused = observed_stamped(
            STAMP,
            move |_| {
                if step == at {
                    fs::rename(&archived, &aside).expect("the entry moves aside");
                    stand_in(&aside, &archived);
                    for spare in 0..256 {
                        if wide(&archived) == wide(&aside) {
                            break;
                        }
                        let spare = beside.join(format!("spare-{spare}"));
                        fs::rename(&archived, spare).expect("a stand-in moves away");
                        stand_in(&aside, &archived);
                    }
                } else if step == at + 1 {
                    fs::rename(&archived, &stood).expect("the stand-in moves away");
                    fs::rename(&aside, &archived).expect("the entry moves back");
                }
                if step == at || step == at + 1 {
                    let held = fs::File::open(&directory).expect("the directory opens");
                    held.set_modified(modified).expect("its mtime is restored");
                    noted.set(noted.get() + 1);
                }
                step += 1;
            },
            || archive.verify().map(drop),
        );
        assert_eq!(moved.get(), 2, "step {at}: both renames ran");
        let listings = fs::read_to_string(&listed).expect("the listings read");
        let other: Vec<&str> = (listings.lines())
            .filter(|line| *line != inode.to_string())
            .collect();
        assert!(other.is_empty(), "step {at}: listed {other:?}, {refused:?}");
        match refused {
            Ok(()) => assert_eq!(listings.lines().count(), 1, "step {at}"),
            Err(Invalid::Changed) => refusals += 1,
            refused => panic!("step {at}: {refused:?}"),
        }
        index += 1;
        if index == steps.len() {
            break;
        }
    }
    refusals
}

fn copied(aside: &Path, name: &Path) {
    fs::copy(aside, name).expect("a copy takes the name");
}

fn first_read(reached: &[Step]) -> usize {
    let reads = reached.iter().position(|&step| step == Step::Read);
    reads.expect("it reads")
}

fn record_s_open(reached: &[Step]) -> std::ops::Range<usize> {
    let read = first_read(reached);
    let opened = &reached[read - 2..read];
    assert_eq!(opened, [Step::Open, Step::Stat], "the record's open");
    read - 2..read
}

#[test]
fn a_file_of_the_same_bytes_at_the_record_s_name_is_refused_at_its_read() {
    let _processes = processes();
    let refusals = refusals_with_a_stand_in("build", record_s_open, copied);
    assert_eq!(refusals, 1, "the pair that spans the record's open");
}

#[test]
fn a_file_past_the_record_s_bound_at_the_record_s_name_is_refused_as_changed() {
    let _processes = processes();
    let refusals = refusals_with_a_stand_in("build", record_s_open, |_, name| {
        let oversize = fs::File::create(name).expect("a file takes the name");
        let past = crate::record::BOUND + 1;
        oversize.set_len(past).expect("it grows past the bound");
    });
    assert_eq!(refusals, 1, "the pair that spans the record's open");
}

#[test]
fn a_second_empty_directory_at_the_library_directory_s_name_is_refused_at_each_open_of_the_name() {
    let _processes = processes();
    let refusals = refusals_with_a_stand_in(
        "lib",
        |reached| 0..reached.len() - 1,
        |aside, name| {
            let mode = fs::metadata(aside).expect("it exists").permissions();
            fs::create_dir(name).expect("an empty directory takes the name");
            fs::set_permissions(name, mode).expect("it is chmodded");
        },
    );
    let opens = "each reading's lookup and open of the name, and the check's open";
    assert_eq!(refusals, 5, "{opens}");
}

/// The executable's owner execute permission is read from its descriptor
/// behind its digest and the libraries' reads. A permission removed at
/// the check's listing of the library directory, which follows the
/// executable's digest, is refused for the permission, ahead of the
/// interpreter's listing.
#[test]
fn a_permission_removed_behind_the_worker_s_digest_is_refused_ahead_of_the_listing() {
    let _processes = processes();
    let case = Case::new();
    let marker = case.root.join("ran");
    let (_, output) = library_archive(&case, &count(&marker));
    let mut archive = Archive::load(&output).expect("it loads");
    let (first, reached) = traced(|| archive.verify().map(drop));
    first.expect("it verifies");
    let listing = reached
        .iter()
        .rposition(|&step| step == Step::List)
        .expect("the library directory is listed");
    let before = runs(&marker);
    let archived = output.join("worker");
    let refused = verified_with_at(&mut archive, listing, move || {
        fs::set_permissions(&archived, fs::Permissions::from_mode(0o400))
            .expect("the permission is removed");
    });
    assert!(
        matches!(&refused, Err(Invalid::Elf(why)) if why.contains("owner execute")),
        "{refused:?}"
    );
    assert_eq!(runs(&marker), before, "the listing ran");
}

/// `verify` returns `Invalid::Changed` when the archived executable loses
/// owner execute permission at the final read after `verify` first checks
/// the mode.
#[test]
fn a_permission_removed_behind_the_check_s_reading_of_the_mode_is_refused_as_changed() {
    let _processes = processes();
    let case = Case::new();
    let (_, worker) = scripted_worker(&case, "#!/bin/sh\nexit 0\n");
    let output = case.root.join("archive");
    publish(&output, &built_from(&worker)).expect("it publishes");
    let mut archive = Archive::load(&output).expect("it loads");
    let (first, reached) = stamped(STAMP, || traced(|| archive.verify().map(drop)));
    first.expect("it verifies");
    let reads = reached.iter().rposition(|&step| step == Step::Read);
    let last = reads.expect("it reads");
    let archived = output.join("worker");
    let identity = || stamped(STAMP, || open_host(&archived).expect("it opens").identity());
    let before = identity();
    let (mut step, removed) = (0, Rc::new(Cell::new(false)));
    let (noted, changed) = (Rc::clone(&removed), archived.clone());
    let refused = observed_stamped(
        STAMP,
        move |_| {
            if step == last {
                fs::set_permissions(&changed, fs::Permissions::from_mode(0o400))
                    .expect("the permission is removed");
                noted.set(true);
            }
            step += 1;
        },
        || archive.verify().map(drop),
    );
    assert!(removed.get(), "premise: the verification reached that read");
    assert_eq!(identity(), before, "premise: the change keeps the identity");
    assert!(matches!(refused, Err(Invalid::Changed)), "{refused:?}");
}

/// `count` returns a shell line that appends one byte to `marker`, so
/// `marker`'s length counts the interpreter's runs.
fn count(marker: &Path) -> String {
    format!("printf x >> {marker:?}")
}

fn runs(marker: &Path) -> u64 {
    match fs::metadata(marker) {
        Ok(status) => status.len(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => 0,
        Err(error) => panic!("the marker reads: {error}"),
    }
}

/// A rewrite falls ahead of a use, between two verifications, or inside
/// one, between a verification and its `finish`.
#[derive(Clone, Copy, Debug)]
enum Point {
    BeforeUse,
    DuringUse,
}

/// `control` establishes that verification runs the original interpreter;
/// `rerun` detects a run after the change.
struct Change {
    held: bool,
    control: bool,
    rerun: bool,
    refused: Result<(), Invalid>,
}

fn changed_under_stamp(
    archive: &mut Archive,
    path: &Path,
    marker: &Path,
    point: Point,
    change: impl FnOnce(&Path),
) -> Change {
    stamped(STAMP, || {
        let start = runs(marker);
        let approved = archive.verify().expect("it verifies");
        let ran = runs(marker);
        let before = open_host(path).expect("it opens").identity();
        change(path);
        let after = open_host(path).expect("it opens").identity();
        let refused = match point {
            Point::BeforeUse => archive.verify().map(drop),
            Point::DuringUse => approved.finish().map_err(|Unfinished(why)| why),
        };
        Change {
            held: before == after,
            control: ran > start,
            rerun: runs(marker) > ran,
            refused,
        }
    })
}

/// Under [`stamped`], a same-size rewrite of the host interpreter, the
/// archived executable, the build record, the lockfile or either library
/// preserves the file's whole identity. The next `verify` rejects a
/// rewrite ahead of a use, and `finish` rejects one inside a use; each
/// returns `Invalid::Digest` with the entry's name before the interpreter
/// runs.
#[test]
fn a_rewrite_that_keeps_every_identity_is_refused_by_its_digest() {
    let _processes = processes();
    let mut wrong = Vec::new();
    for point in [Point::BeforeUse, Point::DuringUse] {
        for (row, entry) in DIGESTED {
            let case = Case::new();
            let marker = case.root.join("ran");
            let (loader, output) = library_archive(&case, &count(&marker));
            let rewritten = entry.map_or(loader, |entry| output.join(entry));
            let named = match entry {
                Some(entry) => entry.rsplit('/').next().expect("it has a name").to_owned(),
                None => rewritten.display().to_string(),
            };
            let mut archive = Archive::load(&output).expect("it loads");
            let rewrite =
                changed_under_stamp(&mut archive, &rewritten, &marker, point, flip_keeping_mtime);
            assert!(
                rewrite.held,
                "{row}, {point:?}: the rewrite keeps the file's identity"
            );
            assert!(
                rewrite.control,
                "{row}, {point:?}: the control runs the interpreter"
            );
            let refused = &rewrite.refused;
            let digest = matches!(refused, Err(Invalid::Digest(entry)) if *entry == named);
            if !digest || rewrite.rerun {
                wrong.push(format!(
                    "{row}, {point:?}: {refused:?}, rerun: {}",
                    rewrite.rerun
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// Under [`stamped`], removing the archived executable's owner execute
/// permission preserves the file's identity. The next `verify` rejects
/// the change ahead of a use, and `finish` rejects it inside a use; each
/// returns `Invalid::Elf` naming the permission before the interpreter
/// runs.
#[test]
fn a_permission_change_that_keeps_every_identity_is_refused() {
    let _processes = processes();
    let rows = [0o400, 0o411]
        .into_iter()
        .flat_map(|mode| [(mode, Point::BeforeUse), (mode, Point::DuringUse)]);
    for (mode, point) in rows {
        let row = format!("mode {mode:o}, {point:?}");
        let case = Case::new();
        let marker = case.root.join("ran");
        let (_, output) = library_archive(&case, &count(&marker));
        let mut archive = Archive::load(&output).expect("it loads");
        let worker = output.join("worker");
        let change = changed_under_stamp(&mut archive, &worker, &marker, point, |worker| {
            fs::set_permissions(worker, fs::Permissions::from_mode(mode)).expect("it is chmodded");
        });
        assert!(change.held, "{row}: the change keeps the identity");
        assert!(change.control, "{row}: the control runs the interpreter");
        let refused = &change.refused;
        assert!(
            matches!(refused, Err(Invalid::Elf(why)) if why.contains("execute permission")),
            "{row}: {refused:?}"
        );
        assert!(!change.rerun, "{row}: the interpreter does not run");
    }
}

#[test]
fn a_traced_verification_inside_a_stamp_leaves_the_stamp_in_place() {
    let _processes = processes();
    let case = Case::new();
    let (loader, output) = library_archive(&case, ":");
    let mut archive = Archive::load(&output).expect("it loads");
    let measured = open_host(&loader).expect("it opens").identity();
    stamped(STAMP, || {
        let stamp = open_host(&loader).expect("it opens").identity();
        assert_ne!(stamp, measured, "the stamp replaces the measured time");
        let (verified, reached) = traced(|| archive.verify().map(drop));
        verified.expect("it verifies");
        assert!(reads(&reached) > 0, "the inner trace holds its own steps");
        let after = open_host(&loader).expect("it opens").identity();
        assert_eq!(after, stamp, "the stamp holds behind the inner run");
    });
}

/// `touch` advances `path`'s modification time by one second, changing
/// the file's identity while preserving its contents.
fn touch(path: &Path) {
    let file = fs::File::open(path).expect("it opens");
    let modified = file
        .metadata()
        .expect("it has a status")
        .modified()
        .expect("it has an mtime");
    let later = modified + std::time::Duration::from_secs(1);
    file.set_times(fs::FileTimes::new().set_modified(later))
        .expect("the mtime moves");
}

/// Advancing an entry's modification time changes its identity and
/// preserves its contents. `verify` returns `Invalid::Changed` when the
/// time advances after the verification's last file read, and `finish`
/// returns it when the time advances during a use. `verify` reads
/// identities for both digested files and directories.
#[test]
fn a_file_touched_during_a_verification_or_a_use_is_refused_as_changed() {
    let _processes = processes();
    let directories = [
        ("archive directory", Some(".")),
        ("library directory", Some("lib")),
    ];
    for (row, entry) in DIGESTED.into_iter().chain(directories) {
        let case = Case::new();
        let (loader, output) = library_archive(&case, ":");
        let touched = entry.map_or(loader, |entry| output.join(entry));
        let mut archive = Archive::load(&output).expect("it loads");
        let (first, reached) = traced(|| archive.verify().map(drop));
        first.expect("it verifies");
        let last = reached
            .iter()
            .rposition(|&step| step == Step::Read)
            .expect("it reads");
        let path = touched.clone();
        let fired = Rc::new(Cell::new(false));
        let touch_fired = Rc::clone(&fired);
        let mut index = 0;
        let refused = observed(
            move |_| {
                if index == last {
                    touch(&path);
                    touch_fired.set(true);
                }
                index += 1;
            },
            || archive.verify().map(drop),
        );
        assert!(
            fired.get(),
            "{row}: the verification reaches the first one's last read"
        );
        assert!(
            matches!(refused, Err(Invalid::Changed)),
            "{row}, during a verification: {refused:?}"
        );
        let approved = archive.verify().expect("it verifies");
        touch(&touched);
        let refused = approved.finish();
        assert!(
            matches!(refused, Err(Unfinished(Invalid::Changed))),
            "{row}, during a use: {refused:?}"
        );
    }
    let case = Case::new();
    let armed = case.root.join("armed");
    let line = format!("[ ! -e {armed:?} ] || touch -m -d @1 \"$d/liba.so.1\"");
    let (_, output) = library_archive(&case, &line);
    let mut archive = Archive::load(&output).expect("it loads");
    archive.verify().map(drop).expect("it verifies");
    fs::write(&armed, "").expect("it is written");
    let refused = archive.verify().map(drop);
    assert!(
        matches!(refused, Err(Invalid::Changed)),
        "first library, during the listing: {refused:?}"
    );
}

#[test]
fn a_file_touched_after_its_closing_status_call_is_refused_by_finish() {
    let _processes = processes();
    let case = Case::new();
    let (_, output) = library_archive(&case, ":");
    let touched = output.join("worker");
    let mut archive = Archive::load(&output).expect("it loads");
    let (first, reached) = traced(|| archive.verify().map(drop));
    first.expect("it verifies");
    // Each reading of the identities starts with `Step::Check`, and the
    // last reading runs to the trace's end. `last` is the final step of
    // the second reading, the one that closes the check.
    let readings: Vec<usize> = (0..reached.len())
        .filter(|&index| reached[index] == Step::Check)
        .collect();
    let reading = reached.len() - readings.last().expect("it reads the identities");
    let last = readings[1] + reading - 1;
    let mut index = 0;
    let borrowed = &mut archive;
    let approved = observed(
        move |_| {
            if index == last {
                touch(&touched);
            }
            index += 1;
        },
        move || borrowed.verify(),
    );
    let refused = approved.expect("the verification passes").finish();
    assert!(
        matches!(refused, Err(Unfinished(Invalid::Changed))),
        "the check after the use: {refused:?}"
    );
}

/// An interpreter whose listing exits 0 but writes a diagnostic, such as a
/// missing symbol version, refuses the publication before anything is
/// written.
#[test]
fn a_listing_with_a_diagnostic_is_refused() {
    let _processes = processes();
    let case = Case::new();
    let script = "#!/bin/sh\necho 'version GLIBC_9 not found' >&2\nexit 0\n";
    let (_, worker) = scripted_worker(&case, script);
    let output = case.root.join("archive");
    let refused = publish(&output, &built_from(&worker)).expect_err("it is refused");
    assert!(
        matches!(&refused, Error::Invalid(Invalid::Resolution(why)) if why.contains("GLIBC_9")),
        "{refused:?}"
    );
    assert!(!output.exists());
}

/// The test interpreter lists both libraries from the archive's library
/// directory when that directory is the search path and from the source
/// directory otherwise. Publication archives and records both libraries,
/// and each verification rereads the files and runs the resolution.
#[test]
fn every_library_is_archived_and_every_verification_reads_the_files_and_resolves() {
    let _processes = processes();
    let case = Case::new();
    let side = case.root.join("side");
    fs::write(&side, "").expect("it is written");
    let (_, output) = library_archive(&case, &format!("cat {side:?}"));
    let archived = output.join("lib");
    let mut archive = Archive::load(&output).expect("it loads");
    let names: Vec<&str> = archive
        .record()
        .libraries
        .keys()
        .map(|name| name.as_str())
        .collect();
    assert_eq!(names, ["liba.so.1", "libb.so.1"]);
    for library in ["liba.so.1", "libb.so.1"] {
        let copied = fs::read(archived.join(library)).expect("it is archived");
        assert_eq!(copied, distinct_library(library));
    }
    let (first, full) = traced(|| archive.verify().map(drop));
    first.expect("it verifies");
    assert!(reads(&full) > 0, "the first verification reads the files");
    let (second, again) = traced(|| archive.verify().map(drop));
    second.expect("it verifies");
    assert_full(&full, &again, "the second verification");
    fs::write(&side, "\t/elsewhere/libpre.so (0x3)\n").expect("it is written");
    let (refused, before_resolution) = traced(|| archive.verify().map(drop));
    assert_eq!(
        reads(&before_resolution),
        reads(&full),
        "the refused verification reads every file before the resolution"
    );
    assert!(
        matches!(&refused, Err(Invalid::Resolution(why)) if why.contains("libpre.so")),
        "{refused:?}"
    );
    fs::write(&side, "").expect("it is emptied");
    let approved = archive.verify().expect("it verifies again");
    fs::write(&side, "\t/elsewhere/libpre.so (0x3)\n").expect("it is written");
    let refused = approved.finish();
    assert!(
        matches!(&refused, Err(Unfinished(Invalid::Resolution(why))) if why.contains("libpre.so")),
        "the check after a use: {refused:?}"
    );
    fs::write(&side, "").expect("it is emptied");
    flip_keeping_mtime(&archived.join("libb.so.1"));
    let refused = archive.verify().map(drop);
    assert!(
        matches!(&refused, Err(Invalid::Digest(entry)) if entry == "libb.so.1"),
        "{refused:?}"
    );
}

#[test]
fn a_dependency_free_dso_requires_an_executable_entry() {
    let case = Case::new();
    let mut bytes = elf(&[dynamic(&[0])]);
    bytes[16..18].copy_from_slice(&3u16.to_le_bytes());
    bytes[24..32].fill(0);
    assert!(matches!(read(&case, &bytes), Err(Invalid::Elf(why)) if why.contains("entry point")));
}

#[test]
fn a_library_rpath_is_refused_before_publication() {
    let _processes = processes();
    let case = Case::new();
    let library = case.root.join("liba.so");
    for tags in [[DT_RPATH, 0], [DT_AUDIT, 0]] {
        fs::write(&library, elf(&[dynamic(&tags)])).expect("library written");
        let script = format!("#!/bin/sh\necho 'liba.so => {} (0x1)'\n", library.display());
        let (_, worker) = scripted_worker(&case, &script);
        let output = case.root.join("archive");
        let refused = publish(&output, &built_from(&worker)).expect_err("library refused");
        assert_eq!(refused.exit(), crate::exit::Sim::Rejected);
        assert!(!output.exists());
        assert!(matches!(
            refused,
            Error::Invalid(Invalid::Audit | Invalid::Elf(_))
        ));
    }
}

#[test]
fn a_missing_listed_library_is_incomplete_before_writing() {
    let _processes = processes();
    let case = Case::new();
    let (_, worker) = scripted_worker(
        &case,
        "#!/bin/sh\necho 'libmissing.so => /missing-library.so (0x1)'\n",
    );
    let output = case.root.join("archive");
    let failed = publish(&output, &built_from(&worker)).expect_err("library missing");
    assert_eq!(failed.exit(), crate::exit::Sim::Incomplete);
    assert!(
        failed
            .to_string()
            .contains("/missing-library.so is unreadable"),
        "{failed}"
    );
    assert!(!output.exists());
}

#[cfg(target_arch = "x86_64")]
#[test]
fn a_static_worker_runs_from_its_verified_archive() {
    let _processes = processes();
    let case = Case::new();
    let mut bytes = vec![0u8; 120];
    bytes[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
    bytes[16..18].copy_from_slice(&2u16.to_le_bytes());
    bytes[18..20].copy_from_slice(&62u16.to_le_bytes());
    bytes[20..24].copy_from_slice(&1u32.to_le_bytes());
    bytes[24..32].copy_from_slice(&(0x400000u64 + 120).to_le_bytes());
    bytes[32..40].copy_from_slice(&64u64.to_le_bytes());
    bytes[52..54].copy_from_slice(&64u16.to_le_bytes());
    bytes[54..56].copy_from_slice(&56u16.to_le_bytes());
    bytes[56..58].copy_from_slice(&1u16.to_le_bytes());
    bytes[64..68].copy_from_slice(&1u32.to_le_bytes());
    bytes[68..72].copy_from_slice(&5u32.to_le_bytes());
    bytes[80..88].copy_from_slice(&0x400000u64.to_le_bytes());
    bytes[112..120].copy_from_slice(&0x1000u64.to_le_bytes());
    bytes.extend_from_slice(&[0xb8, 60, 0, 0, 0, 0x31, 0xff, 0x0f, 0x05]);
    let size = bytes.len() as u64;
    bytes[96..104].copy_from_slice(&size.to_le_bytes());
    bytes[104..112].copy_from_slice(&size.to_le_bytes());
    let worker = case.root.join("worker");
    fs::write(&worker, bytes).expect("static worker written");
    let mut archive = publish(&case.root.join("archive"), &built_from(&worker)).expect("published");
    assert!(archive.record().loader.is_none());
    let approved = archive.verify().expect("verified");
    assert!(
        approved
            .command()
            .status()
            .expect("static worker runs")
            .success()
    );
    approved.finish().expect("archive verifies after use");
}
