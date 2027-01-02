//! Links the pinned SPDK install and its bundled DPDK statically and compiles
//! the C shims, the registry tests' probe program and the ENA probe tests'
//! program against the same headers and flags.
//!
//! For an AArch64 Linux target the build also compiles `native/cpu.c` with
//! `-mcpu=generic` after the install's flags, archives that object alone as
//! `libspdk_sys_cpu.a` and links the archive with `+whole-archive`, so every
//! executable and shared library that links this crate holds the CPU check.
//!
//! Discovery reads only the install's static pkg-config metadata, from
//! `SPDK_PKG_CONFIG_PATH` (default `/usr/local/lib/pkgconfig`), through the
//! reader of `pkg-config`'s answers, the tools crate's
//! `src/tools/native_install/reader.rs`, which this script includes by its path:
//! it starts each query, holds the answer to
//! the closed form that file states as a table, and fails the build by the
//! query's name for every other answer, so each step below takes an answer's
//! words and splits none. The variable is unset only where it is absent: a
//! value that is no UTF-8 fails the build by the variable's name, where the
//! script runs; Cargo keys such a value as unset, so a change between it and
//! no value reruns no script. Every SPDK and
//! DPDK archive links with a scoped `+whole-archive` modifier, in the order the
//! metadata reports, because the NVMe PCIe transport, the PCI bus, the ENA PMD
//! and the ring mempool handlers register from constructors that a plain
//! static link drops without a link error. The build fails, naming the
//! prerequisite, when the metadata, an archive, the pinned version or the
//! headers the checked-in bindings were generated from are absent or differ,
//! and reruns when the metadata, a linked archive or an installed header
//! changes. The headers differ where the digest of the install's headers is
//! not the selected record's, by the stream the paragraph on the header check
//! below states, and the check claims no more. The `cc` that `PATH` names must
//! be GCC, whose form of a listing alone `native/header-digest.sh` reads: the
//! build fails by row L1 of that script's table for a driver whose probe fails
//! or answers otherwise than GCC's does, and the row proves no more of the
//! driver. A change
//! of `PATH` alone, and a header that appears in the crate directory, where a
//! compiler looks for a forced include first, rerun no script: the script's
//! next run reads them.
//!
//! The build reads the symbols of the ENA driver's archive for marks
//! that patches of `native/patches` define: one beside the driver's two reads
//! of extended statistics, one beside the reset of its failed probe. It hands
//! the crate each mark's name and whether the linked archive defines it, which
//! the library holds as `ENA_STATISTICS_MARK` and `ENA_STATISTICS_MARKED`, and
//! as `ENA_PROBE_MARK` and `ENA_PROBE_MARKED`, and the crate compiles with
//! `cfg(spdk_sys_ena_probe_marked)` where the archive defines the probe's
//! mark, under which its case on the driver's failed probe is compiled. An
//! archive that `nm` cannot list fails the build.
//!
//! The build checks one archive symbol per patch in `metadata::MARKED_PATCHES`:
//! the three marks in the ENA driver's archive and
//! `eal_memalloc_set_page_hold` in the EAL's archive. An install lacks a
//! patch when the linked archive does not define the patch's symbol. Cargo
//! sets `PROFILE` to `debug` for `dev` and its derived profiles, and to
//! `release` for `release` and its derived profiles. When `PROFILE` is
//! `debug`, the build continues and prints one `cargo::warning` line that
//! names each absent patch file. For every other value of `PROFILE`, the
//! build stops with the same line before it writes the shim, the published
//! copies or the link plan. Only the required archive symbols and `PROFILE`
//! determine the build's response.
//!
//! The build hands the crate two digests of a patch set, which the library
//! holds as `INSTALL_PATCHES` and `COMMIT_PATCHES`. The install's is the
//! `Patches` line of the build record `native/install.sh build` wrote into
//! the install, `share/spdk-sys/build.txt` under a prefix whose `lib` is the
//! library directory the archives link from, and an install that gives none
//! is no failure of the build. The build names the record's directory and
//! the record as rerun inputs, and Cargo reruns it for a named path whose
//! modification time is newer than its last run: a record written, changed
//! or removed is read at the next build, and so is one exchanged by a
//! rename, which moves its directory's time. One that keeps an older time,
//! written in place and set back to it or made unreadable, is read at the
//! script's next rerun, which a new target directory
//! brings. Where the install holds no such directory at
//! the build's run and holds `share`, the build names `share`, so it reads a
//! record that is created later; an install
//! that holds no `share` either names no such input where the lane states
//! its measure. The build hands the
//! digest on only where the record describes the linked archives: where the
//! lane that starts it states their measure in `SPDK_SYS_ARCHIVES`, the
//! SHA-256 of the record's `Archive: ` lines is that value, and with the
//! variable unset, or set to a value that is no UTF-8, which Cargo keys as
//! unset, a record with no such line is bound to the archives by its place
//! under the prefix alone. Under either, the digest is handed on only where the
//! library directory resolves, through links, to the `lib` of the resolved
//! prefix and each linked archive to a file under it, as does each entry
//! in that directory under the archive name of a library the link takes by
//! a bare name, which is besides a regular file whose copy opens with the magic
//! of an archive that holds its members: a thin archive, a directory and an
//! entry whose lookup fails other than as not found give no digest, and so
//! does an entry `lib<name>.so` of such a library in that directory. Where
//! the build hands the digest on, it makes a copy of each such archive in
//! a directory of that run's own, beside a link to each of the plan's
//! copies, and links that directory's files: it names the copy's link name,
//! which carries the SHA-256 of the copy's bytes, on the library's
//! link line and in the link plan,
//! and names two link search paths, the copies'
//! directory and its output directory: the link then takes from the library
//! directory no archive that the script's run did not read, but for a bare
//! name whose archive was absent at that run, where a search path that the
//! script does not name reaches the directory: one of the linker's own, a
//! directory of `LIBRARY_PATH`, or a path of the Rust flags or of another
//! build script. Where it hands on none, the library
//! directory is a third path behind those two, and the copies' directory
//! holds the plan's copies alone: the directory of the bare names' copies
//! is then named by no line and not linked. Where the record holds
//! `Archive: ` lines, under a stated measure and with none, the
//! digest is handed on only where besides the SHA-256 of each copy, the
//! plan's and the bare names', stands in the record's one line of
//! the archive's name, no such line names a bare name's archive that
//! does not stand, and no name stands on two of the lines. The build names the install's library directory as a
//! rerun input, with the variable set and unset, so an entry made, removed
//! or exchanged in that directory reruns the script at the next build; a
//! file rewritten in place under its old time reruns nothing. With the
//! variable unset it names the install's prefix as well: Cargo scans a
//! prefix that the build's user may list, so an entry made, removed or
//! exchanged in `share` or in the prefix itself then reruns the script,
//! and reads a prefix that the user may search and not list by the
//! prefix's own time alone. On a host other than Linux on AArch64 or x86-64,
//! and on one whose C library is musl, the build
//! opens no file beneath a directory, and an install gives no digest. The prefix
//! is resolved once, ahead of the record's read, and the directory at the
//! resolved path is opened and held: the record's file is
//! resolved under it, with each link followed, and read only where the
//! resolved file stands under the resolved prefix and opens beneath the held
//! directory with no link followed, so a name of its resolved path that is
//! exchanged for a link behind the resolution gives no digest; each linked
//! archive is opened the same way, the archives are staged
//! from the files that check opened, and the digest is handed on behind
//! the staging. The second,
//! `COMMIT_PATCHES`, is taken of the `native/patches` the build reads, the
//! files of the checkout it runs in and no commit's objects, by the rule of
//! the tool `native-install`, which
//! gives that line, and has no absent form: the build fails, naming the
//! path, where that directory or a patch in it cannot be read, where a
//! selected entry is no regular file, and where a selected name is no UTF-8
//! or holds a carriage return, in a bindings-only build as well. The build
//! compares the two digests with nothing and refuses no install for them.
//!
//! When the build receives `SPDK_SYS_ARCHIVE_ROWS`, it requires each linked
//! archive copy's SHA-256 digest to match the digest in its row.
//!
//! Each supported install has a record in `src/generated/installs`, named
//! `<target triple>-<core>`, or `<target triple>-<core>-asan` for an install
//! built with `--enable-asan`, where the core is the one the install's
//! compile flags name. The record holds the install's target, sanitizer and
//! exact flags, the digest of its headers and the name of the output under
//! `src/generated/outputs` its headers generate; installs whose headers
//! generate the same bindings and layout tables share one output. The build
//! selects the record of the target, the sanitizer and the install's flags,
//! with the install's include root normalized, and an install no record
//! names fails the build. The header digest is taken with the install's
//! prefix replaced by the record's in each quoted path that opens with it,
//! so an install that holds the record's headers under another prefix passes
//! this check. The digest is the SHA-256 of the stream of each header's
//! name, a NUL byte and the header's bytes, and the check claims no more
//! than that the install's stream is the record's. A path that a header holds as a
//! fixed literal under one of the two prefixes is read the same way, and
//! "Prerequisite install" of `src/lib.rs` states which installs that refuses
//! and which it accepts.
//!
//! Under an ASan install every shim and probe compiles with address
//! sanitizer and frame pointers, the `asan` system library the install's
//! metadata names is dropped because the Rust sanitizer runtime supplies it,
//! the registry probes and the ENA probe tests' program carry the target and
//! sanitizer flags, and the crate compiles with `cfg(spdk_sys_asan)`.
//!
//! With `SPDK_SYS_BINDINGS_ONLY` naming an install record of a target other
//! than the build host, the build does none of this: it emits that record's
//! generated output, `cfg(spdk_sys_asan)` where the record states the
//! sanitizer, the commit's patch set with no install's, the ENA driver's
//! marks as absent and a library that does not exist.
//! A bindings-only build skips archive inspection and patch checks. A link of
//! the crate fails there, since the named library is missing.

use std::env;
use std::ffi::OsStr;
use std::fmt::Write as _;
use std::fs;
use std::io::{self, Read as _, Seek as _};
use std::iter;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

// `asked` starts the build's queries and `word_byte` holds a record's target line to the answers'
// bytes. `LANE` and `listed` are dead code here: they serve the word `answer` of the tool
// `native-install`, which looks up the query a script asks.
#[expect(dead_code)]
#[path = "../kestrike-tools/src/tools/native_install/reader.rs"]
mod answer;
#[path = "native/metadata.rs"]
mod metadata;
#[path = "native/select.rs"]
mod select;
// `hex` takes the digests of the commit's patch set. `is_hex` is dead code here: `native/select.rs`
// holds the form of an install's digest by a rule of its own, since the library's cases compile
// that file with no `sha256` module beside it.
#[expect(dead_code)]
#[path = "../kestrike-tools/src/measure/sha256.rs"]
mod sha256;

const DEFAULT_PKG_CONFIG_PATH: &str = "/usr/local/lib/pkgconfig";
const PREREQUISITE: &str = "spdk-sys needs the SPDK v25.05.1 install with its bundled DPDK 25.03.0 \
     static archives (with the Kestrike native patches applied), headers and pkg-config metadata \
     (see crates/spdk-sys/src/lib.rs)";
/// The install records and generated outputs, relative to the crate.
const GENERATED: &str = "src/generated";
/// The patch set the build reads, relative to the crate: the checkout's files, which are its commit's
/// where the checkout holds no other patch.
const PATCHES: &str = "native/patches";
/// The linker searches `OUT_DIR/archives` for the plan's checked archives.
const COPIES: &str = "archives";
const STAGED: &str = "archives.staged";
/// A run makes the bare names' copies in `OUT_DIR/archives.attempt`, beside links to the plan's.
const ATTEMPT: &str = "archives.attempt";
/// The compiler reads the selected output from `OUT_DIR/generated`, the copy [`captured`] takes.
const CAPTURED: &str = "generated";
const CAPTURING: &str = "generated.staged";
const OUTPUT_FILES: [&str; 3] = ["bindings.rs", "layout.inc", "layout_table.rs"];

struct Archive {
    copy: PathBuf,
    installed: PathBuf,
}

fn main() {
    println!("cargo::rerun-if-env-changed=SPDK_PKG_CONFIG_PATH");
    println!("cargo::rerun-if-env-changed=SPDK_SYS_BINDINGS_ONLY");
    println!("cargo::rerun-if-env-changed=SPDK_SYS_ARCHIVES");
    println!("cargo::rerun-if-env-changed=SPDK_SYS_ARCHIVE_ROWS");
    // With only search permission on `native`, Cargo reads the time of that directory alone.
    // A patch rewritten in place then reruns the script through the input `PATCHES`.
    for path in ["build.rs", "native", PATCHES, "regenerate.sh", GENERATED] {
        println!("cargo::rerun-if-changed={path}");
    }
    println!(
        "cargo::rustc-env=SPDK_SYS_COMMIT_PATCHES={}",
        commit_patches()
    );
    let target = env::var("TARGET").unwrap_or_default();
    if let Ok(name) = env::var("SPDK_SYS_BINDINGS_ONLY") {
        return bindings_only(&name, &target);
    }
    // The variable is unset only where it is absent. A value that is no UTF-8 names no path this
    // script can print to Cargo, and read as unset it would turn the queries to the default
    // directory, so it is refused by the variable's name.
    let pc_path = match env::var("SPDK_PKG_CONFIG_PATH") {
        Ok(path) => path,
        Err(env::VarError::NotPresent) => DEFAULT_PKG_CONFIG_PATH.into(),
        Err(env::VarError::NotUnicode(_)) => fail(
            "SPDK_PKG_CONFIG_PATH holds a value that is no UTF-8; name each metadata directory \
             by an absolute path of plain ASCII, or unset the variable",
        ),
    };
    for directory in env::split_paths(&pc_path) {
        if !directory.is_absolute() {
            fail(&format!(
                "SPDK_PKG_CONFIG_PATH is `{pc_path}`, whose entry `{}` is no absolute path; name \
                 each metadata directory by its absolute path",
                directory.display()
            ));
        }
        println!("cargo::rerun-if-changed={}", directory.display());
    }

    // The reader starts the queries and holds each answer to its closed form, and
    // `metadata::answers` names the words the build keeps of each.
    let asked = answer::asked(OsStr::new(&pc_path), &answer::BUILD);
    let metadata::Answers {
        libdir,
        includedir,
        prefix,
        cflags,
        spdk_libs,
        dpdk_libs,
        module_dirs,
    } = metadata::answers(asked).unwrap_or_else(|reason| {
        fail(&format!(
            "no usable pkg-config metadata in {pc_path}, the value of SPDK_PKG_CONFIG_PATH or its \
             default ({reason}); crates/spdk-sys/native/install.sh build PREFIX makes the install, \
             and SPDK_PKG_CONFIG_PATH=PREFIX/lib/pkgconfig names it"
        ))
    });
    let record = select::record_directory(&prefix, &libdir);
    let libdir = PathBuf::from(libdir);
    metadata::modules_link_from(&libdir, &module_dirs).unwrap_or_else(|reason| fail(&reason));
    select::include_root(&cflags, &includedir).unwrap_or_else(|reason| fail(&reason));
    let sanitizer =
        select::sanitizer(&dpdk_libs, &rustflags()).unwrap_or_else(|reason| fail(&reason));
    emit_sanitizer(&target, sanitizer);
    let reading = select::shared(Path::new(GENERATED), select::LOCK_WAIT)
        .unwrap_or_else(|e| fail(&format!("locking {GENERATED}/{}: {e}", select::LOCK)));
    let install = select_install(&target, sanitizer, &cflags);
    let selected = Path::new(GENERATED)
        .join(select::OUTPUTS)
        .join(&install.output);
    let out = PathBuf::from(env::var("OUT_DIR").unwrap_or_else(|_| fail("OUT_DIR is unset")));
    let generated = captured(Path::new(GENERATED), &install, &out);
    drop(reading);
    let manifest_dir =
        env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| fail("CARGO_MANIFEST_DIR is unset"));
    println!(
        "cargo::rustc-env=SPDK_SYS_GENERATED={}",
        generated.display()
    );
    println!(
        "cargo::rustc-env=SPDK_SYS_INSTALL={}",
        Path::new(&manifest_dir).join(&install.record).display()
    );
    // Cargo reruns the script for a named path whose modification time is newer than the script's
    // last run, and on every build for a named path that is missing. So the script names what stands:
    // the record's directory and, since a directory the build's user may search and not list shows
    // Cargo its own time alone, the record in it; or, where the install holds no such directory,
    // `share` above it, so that a record created there later reruns the script. Cargo scans a named
    // directory, with all it holds, at each build. With the lane's measure stated the script names no
    // directory above `share` but the library directory, which it names below under either state;
    // with none stated it names the prefix there as well. A record that keeps an older time is
    // read at the script's next rerun: one written in place and set back to its old time, and one
    // made unreadable. One exchanged by a rename moves its directory's time and reruns the script.
    // The record is read in the one arm that names it as
    // a rerun input and nowhere else, behind the one check of its directory, so no digest comes from
    // a place Cargo was not told of.
    //
    // The install is resolved once, ahead of the record's read: its prefix, which stands two levels
    // above the record's directory, with each link followed, and the directory at the resolved
    // prefix is opened and held. The record's file is resolved once
    // under that place, each link at `share`, at the record's directory and at `build.txt` followed,
    // and the resolved file is the one read, only where it stands under the resolved prefix: a record
    // that a link leads to outside the prefix gives no digest and fails no build. It is opened
    // beneath the held directory with no link followed, as each archive is below, so a name of the
    // resolved path that is exchanged for a link behind the resolution is not followed. The library
    // directory and each archive are held to the prefix below, and the archives are staged from the
    // files that check opened. A prefix or an archive that is a link, turned to another
    // install between two reads of one run, then gives no digest of the one for archives of the
    // other.
    let directory = record.as_deref().filter(|held| Path::new(held).is_dir());
    let held = directory
        .and_then(|directory| Path::new(directory).ancestors().nth(2))
        .and_then(select::Held::open);
    let recorded = match directory {
        Some(directory) => {
            println!("cargo::rerun-if-changed={directory}");
            let file = select::record_file(directory);
            if fs::metadata(&file).is_ok_and(|entry| entry.is_file()) {
                println!("cargo::rerun-if-changed={file}");
                let opened = held.as_ref().and_then(select::Held::record);
                opened.and_then(select::install_patches)
            } else {
                None
            }
        }
        None => {
            let share = record.as_deref().and_then(|held| Path::new(held).parent());
            if let Some(share) = share.filter(|share| share.is_dir()) {
                println!("cargo::rerun-if-changed={}", share.display());
            }
            None
        }
    };
    let version = Path::new(&includedir).join("spdk/version.h");
    let declared = fs::read_to_string(&version)
        .unwrap_or_else(|e| fail(&format!("reading {}: {e}", version.display())));
    metadata::check_spdk_version(&version, &declared).unwrap_or_else(|reason| fail(&reason));
    println!("cargo::rerun-if-changed={includedir}");
    // The digest is taken with the install's prefix replaced by the record's,
    // so an install that holds the record's headers under another prefix has
    // the record's digest.
    let headers = Digest::start(
        "native/header-digest.sh",
        select::digest_words(&prefix, &includedir, &install.target)
            .into_iter()
            .chain(cflags.iter().map(String::as_str)),
    );
    let generator = Digest::start("native/generator-digest.sh", iter::empty::<&str>());

    let plan = metadata::link_plan(&spdk_libs, &dpdk_libs, &libdir, sanitizer)
        .unwrap_or_else(|reason| fail(&reason));
    // The record under the prefix describes the linked archives only where they are the prefix's
    // own: the library directory resolves, through links, to the `lib` of the resolved prefix, and
    // each archive of the link plan to a file under it. A library the plan names bare is left to the
    // link's search, the paths that others name and the linker's own directories, where the library
    // directory holds no entry of its archive's name or of its shared
    // object's; an entry under the archive's name is held by `bare_archives` to a regular file
    // of the prefix's own, and its copy to an archive that holds its members. Each planned archive
    // is resolved once here and
    // opened beneath the held prefix, and the staging copies from the files this check opened.
    let named = |name: &String| libdir.join(format!("lib{name}.a"));
    let planned = plan.archives.iter().chain(&plan.bundled);
    let opened = |name: &String| held.as_ref()?.archive(&named(name));
    let sources: Vec<Option<fs::File>> = planned.map(opened).collect();
    let bare = held.as_ref().and_then(|held| {
        let own = fs::canonicalize(&libdir).is_ok_and(|resolved| resolved == held.lib());
        let own = own && sources.iter().all(Option::is_some);
        own.then(|| bare_archives(held, &libdir, &plan.system))?
    });
    // The lane's measure of the linked archives, where the lane states one, is held to the record's
    // own `Archive: ` lines. The variable is handed on as the environment holds it and read as Cargo
    // keys the rerun on it: as text, so a value that is no UTF-8 states no measure.
    let measured = env::var_os("SPDK_SYS_ARCHIVES");
    let stated = measured
        .as_ref()
        .is_some_and(|value| value.to_str().is_some());
    // No changed value reruns the script for a change of the library directory, which the check
    // above reads at this run alone. So that directory is named to Cargo under either state of
    // the lane's measure: a directory's own time moves when an entry in it is made, removed or
    // exchanged, whatever the entry's time, and the next build reruns the script. A file that is
    // rewritten in place under its old time moves no named time and reruns nothing. Where the
    // lane states no measure, no changed value reruns the script for `share` or the record's
    // directory switched to a tree of older files either, so the prefix is named there as well;
    // Cargo scans a prefix that the build's user may list whole, and reads one that the user may
    // search and not list by the prefix's own time.
    println!("cargo::rerun-if-changed={}", libdir.display());
    if !stated {
        let prefix = record
            .as_deref()
            .and_then(|held| Path::new(held).ancestors().nth(2));
        if let Some(prefix) = prefix {
            println!("cargo::rerun-if-changed={}", prefix.display());
        }
    }
    // Under either, the archive of a bare name that stands in the library directory as a regular
    // file is a rerun input whatever this run makes of it, so one that is refused and then
    // rewritten in place reruns the script; a directory under that name is named by no line.
    for file in plan.system.iter().map(named) {
        if fs::metadata(&file).is_ok_and(|entry| entry.is_file()) {
            println!("cargo::rerun-if-changed={}", file.display());
        }
    }
    // The record's digest, its `Archive: ` lines and the open archives of the bare names, where the
    // record describes the linked archives by the lane's measure or, with none stated, by its place.
    let agreed = recorded.zip(bare).and_then(|(recorded, bare)| {
        let lines = recorded.archives.as_bytes();
        let lines = (!lines.is_empty()).then(|| sha256::hex(lines));
        let patches = select::agreed(recorded.patches, lines.as_deref(), measured.as_deref())?;
        Some((patches, recorded.archives, bare))
    });
    // Where the record so describes the archives, each archive of a bare name is copied into a
    // directory of this run's own, beside a link to each of the plan's copies, and its copy is
    // held to the archive's magic as the
    // plan's copies are. The copy's link name carries the SHA-256 of the copy's bytes, so a file
    // of another build under that name holds the same bytes. Where the record holds `Archive: ` lines, each copy in that directory, the plan's and the
    // bare names', is held to the record's one row of its archive by the SHA-256 of the copy, whatever
    // the lane states, and each record row for a bare-name archive requires a copy. The digest comes with
    // the bare names whose copies the link then takes, each with its copy's SHA-256.
    let (staged, copies) = staged_archives(&libdir, &plan, sources, &out);
    let attempt = out.join(ATTEMPT);
    let installed = agreed.and_then(|(patches, rows, bare)| {
        let batch = staged_bare(&attempt, &copies, bare)?;
        // Each of the plan's copies is read where it stands in the attempt's directory.
        let described = |(copy, name): &(PathBuf, String)| {
            let copy = copy.file_name().map(|file| attempt.join(file));
            let digest = copy.and_then(|copy| fs::read(copy).ok());
            let digest = digest.map(|archive| sha256::hex(&archive));
            digest.is_some_and(|digest| select::states(&rows, name, &digest))
        };
        let stated = |(name, digest): &(String, String)| {
            select::states(&rows, &format!("lib{name}.a"), digest)
        };
        let standing = |name: &&String| !batch.iter().any(|(staged, _)| staged == *name);
        let mut absent = plan.system.iter().filter(standing);
        let gone = absent.any(|name| select::names(&rows, &format!("lib{name}.a")));
        let once = !select::repeats(&rows);
        let held = once && copies.iter().all(described) && batch.iter().all(stated) && !gone;
        let held = rows.is_empty() || held;
        held.then_some((patches, batch))
    });
    // The digest is handed on behind the staging: a run that fails at a step ahead hands on none.
    let withheld = installed.is_none();
    // The checks below and the link take the attempt's directory where its whole batch passed,
    // and the plan's own otherwise. The other is cleared as far as the file system lets it, and
    // no line names it.
    let (staged, other) = match withheld {
        true => (staged, attempt),
        false => (attempt, staged),
    };
    let _ = fs::remove_dir_all(other);
    let (patches, copied) = installed.unwrap_or_default();
    // When `SPDK_SYS_ARCHIVE_ROWS` is set and the digest is withheld, each linked archive copy
    // must match the SHA-256 digest in its row.
    let rows = lane_rows(measured.as_deref()).unwrap_or_else(|reason| fail(&reason));
    if let Some(rows) = rows.filter(|_| withheld) {
        let digest = |copy: &Path| fs::read(copy).map(|archive| sha256::hex(&archive));
        select::each_measured(&rows, &libdir, &copies, digest)
            .unwrap_or_else(|reason| fail(&reason));
    }
    println!("cargo::rustc-env=SPDK_SYS_INSTALL_PATCHES={patches}");
    // The link name of the copy of the plan's archive `name`: the copy's file name between `lib`
    // and `.a`, which carries the SHA-256 of the copy's bytes. An archive that the plan does not
    // hold has no copy, and a check of it reads a file that does not stand.
    let checked = |name: &str| {
        let file = format!("lib{name}.a");
        let copy = copies.iter().find(|(_, installed)| *installed == file);
        let stem = copy.and_then(|(copy, _)| copy.file_stem()?.to_str()?.strip_prefix("lib"));
        stem.unwrap_or_default().to_owned()
    };
    let copy_file = |name: &str| format!("lib{}.a", checked(name));
    let archive = |name: &str| Archive {
        copy: staged.join(copy_file(name)),
        installed: libdir.join(format!("lib{name}.a")),
    };
    let nvme_archive = archive("spdk_nvme");
    archive_symbols(&nvme_archive)
        .and_then(|symbols| {
            check_nvme_listener(&nvme_archive, &symbols)?;
            metadata::check_doorbell_request(&nvme_archive.installed, prefix.as_bytes(), &symbols)?;
            metadata::check_kept_controllers(&nvme_archive.installed, prefix.as_bytes(), &symbols)?;
            metadata::check_reap_completions(&nvme_archive.installed, prefix.as_bytes(), &symbols)
        })
        .unwrap_or_else(|reason| fail(&reason));
    let env_archive = archive("spdk_env_dpdk");
    archive_symbols(&env_archive)
        .and_then(|symbols| {
            metadata::check_env_init_log(&env_archive.installed, &symbols)?;
            metadata::check_sigbus_chain(&env_archive.installed, prefix.as_bytes(), &symbols)
        })
        .unwrap_or_else(|reason| fail(&reason));
    let ena_archive = archive(metadata::ENA_ARCHIVE);
    let disassembly = ["--disassemble", "--no-show-raw-insn"];
    listing("objdump", "code", &ena_archive, &disassembly)
        .and_then(|code| {
            metadata::check_ena_queue_release(&ena_archive.installed, &code)?;
            metadata::check_ena_metrics_result(&ena_archive.installed, prefix.as_bytes(), &code)
        })
        .unwrap_or_else(|reason| fail(&reason));
    let symbols = archive_symbols(&ena_archive).unwrap_or_else(|reason| fail(&reason));
    emit_ena_marks(
        metadata::ena_marked(&symbols, metadata::ENA_STATISTICS_MARK),
        metadata::ena_marked(&symbols, metadata::ENA_PROBE_MARK),
        metadata::ena_marked(&symbols, metadata::ENA_START_MARK),
    );
    let eal = archive_symbols(&archive(metadata::EAL_ARCHIVE)).unwrap_or_else(|e| fail(&e));
    let listings = [
        (metadata::ENA_ARCHIVE, symbols.as_str()),
        (metadata::EAL_ARCHIVE, eal.as_str()),
    ];
    let absent = metadata::absent_patches(&listings);
    let profile = env::var("PROFILE").unwrap_or_default();
    match metadata::lacking(&absent, &profile, &prefix) {
        Ok(None) => {}
        Ok(Some(line)) => println!("cargo::warning={line}"),
        Err(line) => fail(&line),
    }
    let linked = out.join(COPIES);
    println!("cargo::rustc-link-search=native={}", linked.display());
    let mut recorded = String::new();
    let tracked = |name: &str| {
        let file = libdir.join(format!("lib{name}.a"));
        println!("cargo::rerun-if-changed={}", file.display());
        let copy = linked.join(copy_file(name));
        println!("cargo::rerun-if-changed={}", copy.display());
        file
    };
    // The plan's line of an archive holds the copy's link name ahead of the archive's installed
    // path, so a reader of the plan links the copy by the name that the link line names.
    for archive in &plan.archives {
        let name = checked(archive);
        println!("cargo::rustc-link-lib=static:+whole-archive,-bundle={name}");
        let _ = writeln!(recorded, "archive {name} {}", tracked(archive).display());
    }
    for archive in &plan.bundled {
        let name = checked(archive);
        println!("cargo::rustc-link-lib=static:-bundle={name}");
        let _ = writeln!(recorded, "static {name} {}", tracked(archive).display());
    }
    // Under a digest the line of a bare name whose archive was staged names the copy's link name,
    // which carries the SHA-256 of the copy's bytes, and the plan's line of that library holds the
    // same name for the registry probe: a search path ahead of the script's that holds an archive
    // under the library's own name supplies nothing. Every other bare name is left to the link's
    // search.
    for lib in &plan.system {
        if let Some((_, digest)) = copied.iter().find(|(name, _)| name == lib) {
            let name = bare_name(lib, digest);
            println!("cargo::rustc-link-lib=static:-bundle={name}");
            let copy = linked.join(bare_file(lib, digest));
            println!("cargo::rerun-if-changed={}", copy.display());
            let _ = writeln!(recorded, "copy {name}");
        } else {
            println!("cargo::rustc-link-lib=dylib={lib}");
            let _ = writeln!(recorded, "system {lib}");
        }
    }
    if install.lineage.is_none() {
        println!(
            "cargo::warning={} records no lineage from a controlled native build",
            install.record.display()
        );
    }

    let cpu = checks_cpu(&target);
    let compiled = compile_shim(
        &out,
        &generated,
        &cflags,
        &archive("rte_bus_pci"),
        sanitizer,
        cpu,
    );
    // A header mismatch can also break the shim compile, so the
    // generation-input check reports before the compile error, naming the
    // installed headers' digest and the record it differs from, or the
    // generator digest and the bindings file it differs from.
    check_generation_inputs(headers, generator, &target, &install, &generated, &selected);
    if let Err(e) = compiled {
        fail(&format!("compiling the native shim: {e}"));
    }
    publish(&staged, &linked, &out.join("link-plan.txt"), &recorded);
    println!("cargo::rustc-link-search=native={}", out.display());
    println!("cargo::rustc-link-lib=static=spdk_sys_shim");
    if cpu {
        println!("cargo::rustc-link-lib=static:+whole-archive,-bundle=spdk_sys_cpu");
    }
    // With no digest handed on, a system library of the plan that stands in the library directory
    // links from there, behind the copies and the shim. Under a digest the script names no path of
    // that directory: a link then takes from it no archive that this run did not read, but for a
    // bare name whose archive was absent at this run, where another search path of the link, which
    // the script does not name, reaches the directory.
    if withheld {
        println!("cargo::rustc-link-search=native={}", libdir.display());
    }
    // The registry tests and the ENA probe tests link their programs with
    // the rustc that builds this crate.
    let rustc = env::var("RUSTC").unwrap_or_else(|_| fail("RUSTC is unset"));
    println!("cargo::rustc-env=SPDK_SYS_RUSTC={rustc}");
}

/// `lane_rows` returns `Some(rows)` for validated `SPDK_SYS_ARCHIVE_ROWS` and `None` when the
/// variable is unset or contains invalid UTF-8. `measured` is the value of
/// `SPDK_SYS_ARCHIVES`, which must be the SHA-256 of the rows.
fn lane_rows(measured: Option<&std::ffi::OsStr>) -> Result<Option<String>, String> {
    let stated = env::var_os("SPDK_SYS_ARCHIVE_ROWS");
    let Some(rows) = stated.and_then(|rows| rows.into_string().ok()) else {
        return Ok(None);
    };
    let digest = sha256::hex(rows.as_bytes());
    match measured.and_then(std::ffi::OsStr::to_str) {
        Some(stated) if stated == digest => Ok(Some(rows)),
        stated => Err(format!(
            "SPDK_SYS_ARCHIVE_ROWS holds rows with the SHA-256 {digest}, and SPDK_SYS_ARCHIVES \
             states {}; a lane exports both from one measure",
            stated.unwrap_or("none")
        )),
    }
}

/// The digest of the patch set the build reads, by the rule of the word `patches` of the tool
/// `native-install`, which gives an install's `Patches` line: the SHA-256 of one line for each
/// entry of [`PATCHES`] whose name ends in `.patch` and opens with no dot, in the byte order of
/// the names. A line is the SHA-256 of the file, two spaces, `patches/` with the name, and a
/// line feed; a name that holds a backslash or a line feed stands with both escaped, behind a
/// backslash that opens the line. As the word refuses them, the build fails for a selected name
/// that is no UTF-8 or holds a carriage return and for a selected entry that is no regular
/// file, with the path: no digest stands for a directory the word gives none for.
fn commit_patches() -> String {
    let unread = |path: &Path, reason: &dyn std::fmt::Display| -> ! {
        fail(&format!("reading {}: {reason}", path.display()))
    };
    let directory = Path::new(PATCHES);
    let mut names = Vec::new();
    for entry in fs::read_dir(directory).unwrap_or_else(|error| unread(directory, &error)) {
        let name = entry
            .unwrap_or_else(|error| unread(directory, &error))
            .file_name();
        let bytes = name.as_encoded_bytes();
        if bytes.starts_with(b".") || !bytes.ends_with(b".patch") {
            continue;
        }
        match name.to_str() {
            Some(name) if !name.contains('\r') => names.push(name.to_owned()),
            _ => unread(
                &directory.join(&name),
                &"the name is no UTF-8 or holds a carriage return",
            ),
        }
    }
    names.sort_unstable();
    let mut lines = String::new();
    for name in &names {
        let file = directory.join(name);
        let mut patch = Vec::new();
        let read = match select::regular(&file) {
            Ok(Some(mut opened)) => opened.read_to_end(&mut patch),
            Ok(None) => unread(&file, &"the entry is no regular file"),
            Err(error) => unread(&file, &error),
        };
        read.unwrap_or_else(|error| unread(&file, &error));
        if !name.contains('\n') {
            println!("cargo::rerun-if-changed={}", file.display());
        }
        let digest = sha256::hex(&patch);
        let _ = match name.contains(['\\', '\n']) {
            true => {
                let escaped = name.replace('\\', "\\\\").replace('\n', "\\n");
                writeln!(lines, "\\{digest}  patches/{escaped}")
            }
            false => writeln!(lines, "{digest}  patches/{name}"),
        };
    }
    sha256::hex(lines.as_bytes())
}

/// The open archives of the libraries of `system`, which the link takes by a bare name, that
/// stand in the library directory `libdir`; a library with no entry `lib<name>.a` in the
/// prefix's own `lib` has none. Each entry is asked beneath the held prefix and not by the
/// directory's path. `None` where such an entry is no archive of the prefix's own: one that
/// resolves, through links, to no regular file under the prefix's `lib`, a directory and a link
/// that leads nowhere among them, and one whose lookup fails other than as not found, which may
/// stand there. `None` as well where an entry `lib<name>.so` of such a library stands there, or
/// may: the linker takes it ahead of the archive in one directory, and a copy does not bind it.
fn bare_archives(
    held: &select::Held,
    libdir: &Path,
    system: &[String],
) -> Option<Vec<(String, fs::File)>> {
    let mut archives = Vec::new();
    for name in system {
        let archive = format!("lib{name}.a");
        if held.stands(&format!("lib{name}.so"))? {
            return None;
        }
        if held.stands(&archive)? {
            archives.push((name.clone(), held.archive(&libdir.join(archive))?));
        }
    }
    Some(archives)
}

/// Copies each planned archive into a new staging directory under `out`, once for a name that
/// the plan holds more than once. `sources` holds, in the
/// plan's order, the file that the build's one check of each archive opened beneath the held
/// prefix, and the copy is taken from that open file: an archive's name turned elsewhere behind
/// the check stages the checked file. An archive that the check opened no file for, for which no
/// digest is handed on, is opened by its name, and the build fails where that name leads to no
/// regular file. A copy is made under a name of its own in the staging directory, held to the
/// magic of an archive that holds its members, read once for its SHA-256 and then renamed there
/// to the name that carries the digest, so the name states the bytes of the file that every
/// later check reads and that the link takes. Returns the staging directory and each copy with
/// its archive's installed file name.
fn staged_archives(
    libdir: &Path,
    plan: &metadata::LinkPlan,
    sources: Vec<Option<fs::File>>,
    out: &Path,
) -> (PathBuf, Vec<(PathBuf, String)>) {
    let staged = out.join(STAGED);
    match fs::remove_dir_all(&staged) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            fail(&format!("emptying {}: {e}", staged.display()))
        }
        _ => {}
    }
    fs::create_dir(&staged).unwrap_or_else(|e| fail(&format!("making {}: {e}", staged.display())));
    let planned = plan.archives.iter().chain(&plan.bundled);
    let mut copies: Vec<(PathBuf, String)> = Vec::new();
    for (archive, source) in planned.zip(sources) {
        let file = format!("lib{archive}.a");
        if copies.iter().any(|(_, staged)| *staged == file) {
            continue;
        }
        let installed = libdir.join(&file);
        let created = staged.join(format!("{file}.created"));
        let named = || {
            let opened = select::regular(&installed)?;
            opened.ok_or_else(|| io::Error::other("the entry is no regular file"))
        };
        let opening = source
            .map_or_else(named, Ok)
            .and_then(|source| copied(source, &created))
            .unwrap_or_else(|e| fail(&format!("copying {}: {e}", installed.display())));
        metadata::check_archive_members(&installed, &opening)
            .unwrap_or_else(|reason| fail(&reason));
        let digest = fs::read(&created).map(|archive| sha256::hex(&archive));
        let copy = digest.and_then(|digest| {
            let name = metadata::copy_name(metadata::CopyKind::Planned, archive, &digest);
            let copy = staged.join(format!("lib{name}.a"));
            fs::rename(&created, &copy).map(|()| copy)
        });
        let copy = copy.unwrap_or_else(|e| {
            let installed = installed.display();
            fail(&format!("naming the copy of {installed} by its bytes: {e}"))
        });
        copies.push((copy, file));
    }
    (staged, copies)
}

/// The link name of the build script's copy of the archive of `name`, a library the link takes by
/// a bare name: a prefix of its own, the library's name, an underscore and `digest`, the SHA-256
/// of the copy's bytes. A file of another build under that name holds the same bytes, and no
/// archive's checked name is that name, since each of those opens with another prefix.
fn bare_name(name: &str, digest: &str) -> String {
    metadata::copy_name(metadata::CopyKind::Bare, name, digest)
}

/// The file name of that copy in the copies' directory.
fn bare_file(name: &str, digest: &str) -> String {
    format!("lib{}.a", bare_name(name, digest))
}

/// Makes the directory `attempt` anew and fills it with a link to each of `planned`, the plan's
/// checked copies, under the copy's own file name, and with a copy of each open
/// archive of `bare`, a library the link takes by a bare name. A copy of the plan that the file
/// system links by no second name is copied there from the checked copy, with its time and its
/// bits. Gives each library's name with the
/// SHA-256 of its copy's bytes, under which [`bare_file`] names the copy. `None` where a
/// directory of an earlier run stands at `attempt` and is not cleared, where the directory or a
/// plan's copy in it is not made, and where a bare name's copy is not
/// made, does not open with the magic of an archive that holds its members, as a thin archive's
/// does not, or takes no name: the install gives no digest, and the build goes on by the plan's
/// own directory, with the library directory
/// among its link search paths, where the link searches for the library by its own name. No
/// outcome rests on a removal: the files of an attempt that is given up stand in `attempt`
/// alone, which no line names.
fn staged_bare(
    attempt: &Path,
    planned: &[(PathBuf, String)],
    bare: Vec<(String, fs::File)>,
) -> Option<Vec<(String, String)>> {
    match fs::remove_dir_all(attempt) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return None,
        _ => {}
    }
    fs::create_dir(attempt).ok()?;
    for (checked, _) in planned {
        let copy = attempt.join(checked.file_name()?);
        if fs::hard_link(checked, &copy).is_err() {
            copied(fs::File::open(checked).ok()?, &copy).ok()?;
        }
    }
    let mut batch = Vec::new();
    for (name, source) in bare {
        let digest = bare_copy(attempt, planned, &name, source)?;
        batch.push((name, digest));
    }
    Some(batch)
}

/// Makes the copy of the open archive `source` of the bare name `name` in `attempt` and gives the
/// SHA-256 of the copy's bytes. The copy is created exclusively under a name of its own in that
/// directory, filled, read once for its digest, and then renamed in that directory to the name that
/// carries the digest, so the name states the bytes of the file that stands under it. Only a
/// file of that name and of the same bytes, made by this call, can stand at that name ahead of
/// the rename: the directory is new, and no copy of the plan takes a name of that prefix. `None`
/// where `planned`, the plan's copies, holds a copy of the library's archive, which the metadata
/// then names by its path and bare: such a library gives no digest.
fn bare_copy(
    attempt: &Path,
    planned: &[(PathBuf, String)],
    name: &str,
    source: fs::File,
) -> Option<String> {
    let file = format!("lib{name}.a");
    if planned.iter().any(|(_, archive)| *archive == file) {
        return None;
    }
    let created = attempt.join(format!("{file}.created"));
    let opening = copied(source, &created).ok()?;
    metadata::check_archive_members(Path::new(&file), &opening).ok()?;
    let digest = sha256::hex(&fs::read(&created).ok()?);
    fs::rename(&created, attempt.join(bare_file(name, &digest))).ok()?;
    Some(digest)
}

/// Copies the open archive `source` to the new file `copy`, which [`select::created`] makes
/// exclusively, under a mode at its creation that is no wider than its final bits, gives the
/// copy the archive's modification time behind its last byte, and returns
/// the copy's first eight bytes. The final bits are the permission
/// bits that the archive's metadata held when this call read it, with the owner's read bit.
/// Cargo reruns the build script when a path listed by
/// `rerun-if-changed` has a modification time later than the script's last start.
fn copied(mut source: fs::File, copy: &Path) -> io::Result<[u8; 8]> {
    let archive = source.metadata()?;
    let (mut written, mut opening) = (select::created(copy, &archive)?, [0; 8]);
    source.rewind()?;
    io::copy(&mut source, &mut written)?;
    written.rewind()?;
    written.read_exact(&mut opening)?;
    written.set_modified(archive.modified()?).map(|()| opening)
}

/// The build script calls `publish` only after all checks pass, so a failed check leaves the previous
/// successful run's archives and link plan intact.
fn publish(staged: &Path, linked: &Path, plan: &Path, recorded: &str) {
    match fs::remove_dir_all(linked) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            fail(&format!("emptying {}: {e}", linked.display()))
        }
        _ => {}
    }
    fs::rename(staged, linked)
        .unwrap_or_else(|e| fail(&format!("moving the checked copies into place: {e}")));
    let written = plan.with_extension("txt.staged");
    fs::write(&written, recorded)
        .and_then(|()| fs::rename(&written, plan))
        .unwrap_or_else(|e| fail(&format!("writing the link plan: {e}")));
}

/// Emits the bindings of the install record `name` and no native build. The
/// library it names does not exist, so a build that links the crate fails.
fn bindings_only(name: &str, target: &str) {
    let host = env::var("HOST").unwrap_or_default();
    let manifest_dir =
        env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| fail("CARGO_MANIFEST_DIR is unset"));
    let root = Path::new(&manifest_dir).join(GENERATED);
    let out = PathBuf::from(env::var("OUT_DIR").unwrap_or_else(|_| fail("OUT_DIR is unset")));
    let reading = select::shared(&root, select::LOCK_WAIT)
        .unwrap_or_else(|e| fail(&format!("locking {GENERATED}/{}: {e}", select::LOCK)));
    let all = select::recorded(&root).unwrap_or_else(|e| fail(&e.to_string()));
    let named = |install: &&select::Install| select::bindings_only(install, name, target, &host);
    let refused = format!("`{name}` is no record of {target}, or the build host is {target}");
    let install = all.iter().find(named).unwrap_or_else(|| fail(&refused));
    let output = captured(&root, install, &out);
    drop(reading);
    let (record, rustc) = (&install.record, env::var("RUSTC").unwrap_or_default());
    emit_sanitizer(target, select::recorded_sanitizer(install));
    println!("cargo::rustc-env=SPDK_SYS_GENERATED={}", output.display());
    println!("cargo::rustc-env=SPDK_SYS_INSTALL={}", record.display());
    println!("cargo::rustc-env=SPDK_SYS_INSTALL_PATCHES=");
    emit_ena_marks(false, false, false);
    println!("cargo::rustc-env=SPDK_SYS_PINS=bindings of {name}, no install read.");
    println!("cargo::rustc-env=SPDK_SYS_RUSTC={rustc}");
    println!("cargo::rustc-link-lib=static=spdk_sys_bindings_only");
}

/// Hands the crate the name of each of the ENA driver's marks and whether the linked driver's
/// archive defines it: the name once more for an archive that does, and no bytes for one that
/// does not. Where the archive defines the probe's mark the crate compiles with
/// `cfg(spdk_sys_ena_probe_marked)`, under which its case on the driver's failed probe stands.
fn emit_ena_marks(statistics: bool, probe: bool, start: bool) {
    for (name, mark, marked) in [
        ("STATISTICS", metadata::ENA_STATISTICS_MARK, statistics),
        ("PROBE", metadata::ENA_PROBE_MARK, probe),
        ("START", metadata::ENA_START_MARK, start),
    ] {
        println!("cargo::rustc-env=SPDK_SYS_ENA_{name}_MARK={mark}");
        println!(
            "cargo::rustc-env=SPDK_SYS_ENA_{name}_MARKED={}",
            if marked { mark } else { "" }
        );
    }
    for (configuration, marked) in [
        ("spdk_sys_ena_probe_marked", probe),
        ("spdk_sys_ena_start_marked", start),
    ] {
        println!("cargo::rustc-check-cfg=cfg({configuration})");
        if marked {
            println!("cargo::rustc-cfg={configuration}");
        }
    }
}

/// Emits what a build under `sanitizer` compiles with: `cfg(spdk_sys_asan)`
/// for a sanitized install, and the target and sanitizer flags of the
/// registry probes and of the ENA probe tests' program. A bindings-only build
/// takes `sanitizer` from the record it names,
/// so it reads the code the record's own build compiles.
fn emit_sanitizer(target: &str, sanitizer: Option<&str>) {
    println!("cargo::rustc-check-cfg=cfg(spdk_sys_asan)");
    if sanitizer.is_some() {
        println!("cargo::rustc-cfg=spdk_sys_asan");
    }
    println!(
        "cargo::rustc-env=SPDK_SYS_PROBE_FLAGS={}",
        probe_flags(target, sanitizer).join("\x1f")
    );
}

/// Sources archived into the shim library besides [`REGISTRY_SOURCE`].
const SHIM_SOURCES: [&str; 6] = [
    "shim.c",
    "log.c",
    "mbuf.c",
    "mbuf_free.c",
    "pages.c",
    "registers.c",
];
/// The registry query's source, which compiles with the installed PCI bus
/// object's size as `SPDK_SYS_PCI_BUS_SIZE`.
const REGISTRY_SOURCE: &str = "registry.c";
/// The registry tests' probe program, compiled beside the shims to
/// `OUT_DIR/probe.o` outside the shim archive.
const PROBE_SOURCE: &str = "probe.c";
/// The ENA probe tests' program, compiled to `OUT_DIR/ena_probe.o` outside
/// the shim archive. It reads the PCI bus object as the registry query does
/// and compiles with the same size.
const ENA_PROBE_SOURCE: &str = "ena_probe.c";
/// The build archives [`CPU_SOURCE`]'s object alone so `+whole-archive` applies specifically to
/// the CPU check.
const CPU_SOURCE: &str = "cpu.c";
/// A compile's last `-mcpu` selects its core, so this option after the install's flags compiles
/// [`CPU_SOURCE`] for the base architecture.
const BASE_CORE: &str = "-mcpu=generic";

/// `native/cpu.c` holds code for Linux on AArch64, so the build compiles and links the CPU check
/// for that target.
fn checks_cpu(target: &str) -> bool {
    let mut parts = target.split('-');
    parts.next() == Some("aarch64") && parts.any(|part| part == "linux")
}

/// Starts the shim sources and the probe, reads the PCI bus object's
/// size while they compile, then starts [`REGISTRY_SOURCE`] and
/// [`ENA_PROBE_SOURCE`] with it and archives the shim and registry objects
/// in `libspdk_sys_shim.a`; the objects of the two test programs stay out of
/// it. With `cpu` it also compiles [`CPU_SOURCE`] and archives that object in
/// `libspdk_sys_cpu.a`.
/// Per-function and per-object sections let
/// the final link drop unused shims, and `-pipe` overlaps each source's
/// assembly with its compilation. Compiler stderr becomes cargo warnings
/// only when every source compiles.
///
/// `native/header-digest.sh` starts its compiler in the form of these
/// compiles: in the crate directory, with `-Inative` ahead of the install's
/// flags and the source by its path under `native/`. A change of one of the
/// three here changes it there, since a forced include must be one file to
/// both; the script does not search the build's copy of the output, which
/// these compiles search between `-Inative` and the flags.
fn compile_shim(
    out: &Path,
    generated: &Path,
    cflags: &[String],
    bus: &Archive,
    sanitizer: Option<&str>,
    cpu: bool,
) -> Result<(), String> {
    let debug = env::var("DEBUG").as_deref() == Ok("true");
    let compile = |source: &'static str, last: Option<String>| {
        let object = out.join(source).with_extension("o");
        let mut cc = Command::new("cc");
        cc.env_clear()
            .envs(kept())
            .arg("-c")
            .arg(Path::new("native").join(source))
            .args(["-Inative", "-O2", "-fPIC", "-pipe"])
            .arg(format!("-I{}", generated.display()))
            .args(["-ffunction-sections", "-fdata-sections", "-Wall", "-Wextra"])
            .args(cflags)
            .args(last)
            .arg("-o")
            .arg(&object)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(sanitizer) = sanitizer {
            // Frame pointers keep the shim's frame in a sanitizer report's
            // stack, so a report names the shim that made the access.
            cc.arg(format!("-fsanitize={sanitizer}"))
                .arg("-fno-omit-frame-pointer");
        }
        if debug || sanitizer.is_some() {
            cc.arg("-g");
        }
        (source, object, cc.spawn())
    };
    let mut compiles: Vec<_> = SHIM_SOURCES
        .into_iter()
        .chain([PROBE_SOURCE])
        .map(|source| compile(source, None))
        .collect();
    if cpu {
        compiles.push(compile(CPU_SOURCE, Some(BASE_CORE.into())));
    }
    let mut failure = None;
    match pci_bus_size(bus) {
        Ok(size) => {
            let size = format!("-DSPDK_SYS_PCI_BUS_SIZE={size}");
            compiles.extend(
                [REGISTRY_SOURCE, ENA_PROBE_SOURCE]
                    .map(|source| compile(source, Some(size.clone()))),
            );
        }
        Err(reason) => failure = Some(reason),
    }
    let mut objects = Vec::new();
    let mut check = Vec::new();
    let mut warnings = String::new();
    for (source, object, child) in compiles {
        match child.and_then(Child::wait_with_output) {
            Ok(compiled) => {
                let diagnostics = String::from_utf8_lossy(&compiled.stderr);
                if !compiled.status.success() {
                    failure.get_or_insert_with(|| diagnostics.clone().into_owned());
                }
                warnings.push_str(&diagnostics);
            }
            Err(e) => {
                failure.get_or_insert_with(|| format!("running cc on native/{source}: {e}"));
            }
        }
        match source {
            PROBE_SOURCE | ENA_PROBE_SOURCE => {}
            CPU_SOURCE => check.push(object),
            _ => objects.push(object),
        }
    }
    if let Some(failure) = failure {
        return Err(failure);
    }
    for line in warnings.lines() {
        println!("cargo::warning={line}");
    }
    archived(&out.join("libspdk_sys_shim.a"), &objects)?;
    if cpu {
        archived(&out.join("libspdk_sys_cpu.a"), &check)?;
    }
    Ok(())
}

/// `ar r` retains unlisted members, so `archived` removes `archive` before writing `objects`.
fn archived(archive: &Path, objects: &[PathBuf]) -> Result<(), String> {
    let _ = fs::remove_file(archive);
    let archived = Command::new("ar")
        .arg(bfd_target())
        .arg("crsD")
        .arg(archive)
        .args(objects)
        .output()
        .map_err(|e| format!("running ar: {e}"))?;
    if !archived.status.success() {
        return Err(String::from_utf8_lossy(&archived.stderr).into_owned());
    }
    Ok(())
}

struct Digest {
    script: &'static str,
    child: Child,
}

/// The digest scripts and the shim compiler inherit the same filtered build environment.
const KEPT: [&str; 3] = ["PATH", "HOME", "TMPDIR"];

fn kept() -> impl Iterator<Item = (&'static str, std::ffi::OsString)> {
    KEPT.into_iter()
        .filter_map(|name| env::var_os(name).map(|value| (name, value)))
}

impl Digest {
    fn start<'a>(script: &'static str, args: impl IntoIterator<Item = &'a str>) -> Self {
        Command::new(script)
            .args(args)
            .env_clear()
            .envs(kept())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map(|child| Self { script, child })
            .unwrap_or_else(|e| fail(&format!("running {script}: {e}")))
    }

    fn finish(self) -> String {
        let script = self.script;
        let output = self
            .child
            .wait_with_output()
            .unwrap_or_else(|e| fail(&format!("running {script}: {e}")));
        if !output.status.success() {
            fail(&format!(
                "{script} failed: {}",
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    }
}

/// The flags the registry tests' probe and the ENA probe tests' program link
/// with: the target, and under a sanitizer its `-Zsanitizer` flag, so each
/// carries the configuration the archives were built for.
fn probe_flags(target: &str, sanitizer: Option<&str>) -> Vec<String> {
    iter::once(format!("--target={target}"))
        .chain(sanitizer.map(|sanitizer| format!("-Zsanitizer={sanitizer}")))
        .collect()
}

/// The Rust flags cargo passes to the compiler of this crate, read from
/// `CARGO_ENCODED_RUSTFLAGS`.
fn rustflags() -> Vec<String> {
    env::var("CARGO_ENCODED_RUSTFLAGS")
        .map(|flags| {
            flags
                .split('\x1f')
                .filter(|flag| !flag.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

/// The one record under `src/generated/installs` of `target`, `sanitizer`
/// and the install's compile flags, its include root normalized. An aarch64
/// install's flags name the core DPDK compiled for (`-mcpu=neoverse-v1` on
/// Graviton3; Graviton4 and Graviton5 builds with `-mcpu=neoverse-v2` share
/// one record) and an x86_64 install's name
/// `-march=native` or the portable `-march=x86-64-v2`, and an ASan install
/// records its sanitizer, so each keeps its own record; the header digest is
/// checked against the chosen record afterwards.
fn select_install(target: &str, sanitizer: Option<&str>, cflags: &[String]) -> select::Install {
    let wanted = select::flags_line(target, sanitizer, cflags);
    let root = Path::new(GENERATED);
    let recorded = select::recorded(root)
        .unwrap_or_else(|e| fail(&format!("reading {}: {e}", root.display())));
    match select::matching(&wanted, &recorded).as_slice() {
        [install] => (*install).clone(),
        [] => {
            let lines: Vec<&String> = recorded
                .iter()
                .map(|install| &install.target)
                .filter(|line| line.starts_with(&format!("Target: {target}. ")))
                .collect();
            fail(&format!(
                "no install record names `{wanted}` (recorded for {target}: {lines:?}); \
                 run crates/spdk-sys/regenerate.sh on a host with this install"
            ))
        }
        several => {
            let records: Vec<&Path> = several
                .iter()
                .map(|install| install.record.as_path())
                .collect();
            fail(&format!(
                "several install records name `{wanted}`: {records:?}"
            ))
        }
    }
}

/// [`captured`] publishes the three files from `selected` at `out/generated` only after all
/// three copies succeed. The caller holds the shared lock of the generated tree across the
/// call, so the three files belong to one output.
fn captured(root: &Path, install: &select::Install, out: &Path) -> PathBuf {
    let selected = root.join(select::OUTPUTS).join(&install.output);
    let files = OUTPUT_FILES.map(|name| selected.join(name));
    let records = [root.join(select::INSTALLS), install.record.clone()];
    for watched in records.iter().chain(&files) {
        println!("cargo::rerun-if-changed={}", watched.display());
    }
    let (staged, copy) = (out.join(CAPTURING), out.join(CAPTURED));
    let emptied = |directory: &Path| match fs::remove_dir_all(directory) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => {
            fail(&format!("emptying {}: {e}", directory.display()))
        }
        _ => {}
    };
    emptied(&staged);
    fs::create_dir(&staged).unwrap_or_else(|e| fail(&format!("making {}: {e}", staged.display())));
    for (name, file) in OUTPUT_FILES.iter().zip(&files) {
        let copied = select::regular(file).and_then(|opened| {
            let mut from =
                opened.ok_or_else(|| io::Error::other("the entry is no regular file"))?;
            io::copy(&mut from, &mut fs::File::create_new(staged.join(name))?)
        });
        copied.unwrap_or_else(|e| fail(&format!("copying {}: {e}", file.display())));
    }
    emptied(&copy);
    fs::rename(&staged, &copy)
        .unwrap_or_else(|e| fail(&format!("moving the copy of {}: {e}", selected.display())));
    copy
}

fn check_generation_inputs(
    headers: Digest,
    generator: Digest,
    target: &str,
    install: &select::Install,
    generated: &Path,
    selected: &Path,
) {
    let path = selected.join("bindings.rs");
    let copy = generated.join("bindings.rs");
    let bindings = fs::read_to_string(&copy)
        .unwrap_or_else(|e| fail(&format!("reading {}: {e}", copy.display())));
    let recorded = |prefix: &str| {
        bindings
            .lines()
            .find_map(|line| line.strip_prefix(prefix))
            .unwrap_or_else(|| fail(&format!("{} records no `{prefix}` line", path.display())))
    };
    let header_digest = headers.finish();
    if install.header_digest != header_digest {
        fail(&format!(
            "the installed headers (digest {header_digest}) differ from the ones {} records; \
             install the pinned release or regenerate the bindings",
            install.record.display()
        ));
    }
    let generator_digest = generator.finish();
    if recorded("// Generator digest: ") != generator_digest {
        fail(&format!(
            "{} was generated from other versions of the files native/generator-digest.sh \
             lists (current digest {generator_digest}); run crates/spdk-sys/regenerate.sh on a \
             host of {target}",
            path.display()
        ));
    }
    println!(
        "cargo::rustc-env=SPDK_SYS_PINS=SPDK {} DPDK {} header digest {header_digest}, \
         generator digest {generator_digest}.",
        recorded("// SPDK "),
        recorded("// Bundled DPDK "),
    );
}

fn check_nvme_listener(archive: &Archive, symbols: &str) -> Result<(), String> {
    let installed = archive.installed.display();
    let mut driver = false;
    for record in symbols.lines() {
        let mut fields = record.split_whitespace();
        match (fields.next(), fields.next()) {
            (Some("nvme_driver_init"), Some("T")) => driver = true,
            (Some("spdk_pci_event_listen"), Some(_)) => {
                return Err(format!(
                    "{installed} holds the PCI uevent listener symbol; {}",
                    metadata::ANOTHER_INSTALL
                ));
            }
            _ => {}
        }
    }
    if !driver {
        return Err(format!("{installed} defines no nvme_driver_init"));
    }
    Ok(())
}

/// `archive_symbols` returns the UTF-8 `nm --format=posix` listing of
/// `archive` on success. A failed run, nonempty stderr and a listing that is
/// not UTF-8 are errors.
fn archive_symbols(archive: &Archive) -> Result<String, String> {
    listing("nm", "symbols", archive, &["--format=posix"])
}

/// `listing` returns the UTF-8 stdout of GNU `nm` or `objdump` run on the
/// copy of `archive`. A failed run, nonempty stderr and non-UTF-8 output are
/// errors. Each error names the installed archive, and `read` names what
/// `program` lists.
fn listing(
    program: &str,
    read: &str,
    archive: &Archive,
    options: &[&str],
) -> Result<String, String> {
    let installed = archive.installed.display().to_string();
    let output = Command::new(program)
        .env("LC_ALL", "C")
        .arg(bfd_target())
        .args(options)
        .arg(&archive.copy)
        .output()
        .map_err(|e| format!("running {program} on {installed}: {e}"))?;
    if !output.status.success() || !output.stderr.is_empty() {
        let said = String::from_utf8_lossy(&output.stderr)
            .replace(&archive.copy.display().to_string(), &installed);
        return Err(format!(
            "reading {read} of {installed}: {}: {}",
            output.status,
            said.trim(),
        ));
    }
    String::from_utf8(output.stdout).map_err(|e| format!("reading {read} of {installed}: {e}"))
}

/// The size of the exported `rte_pci_bus` object, which the registry
/// query's view of the PCI bus must match.
fn pci_bus_size(archive: &Archive) -> Result<String, String> {
    let installed = archive.installed.display();
    let listing = listing("nm", "symbols", archive, &["-S", "--defined-only"])?;
    let size = listing
        .lines()
        .find_map(|line| {
            let mut parts = line.split_whitespace();
            let (_, size, kind, name) =
                (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
            (kind == "D" && name == "rte_pci_bus").then_some(size)
        })
        .ok_or_else(|| format!("{installed} defines no rte_pci_bus object"))?;
    match u64::from_str_radix(size, 16) {
        Ok(_) => Ok(format!("0x{size}")),
        Err(_) => Err(format!(
            "{installed} gives rte_pci_bus the size `{size}`, which is no hexadecimal number"
        )),
    }
}

/// The `--target` option naming the target's object format for `ar`, `nm`
/// and `objdump`; the build fails for an architecture other than `aarch64` and
/// `x86_64`. With the format named, binutils reads each input as that format
/// directly and skips the installed linker plugins, of which the LLVM plugin
/// loads all of LLVM.
fn bfd_target() -> &'static str {
    let target = env::var("TARGET").unwrap_or_default();
    match target.split('-').next() {
        Some("aarch64") => "--target=elf64-littleaarch64",
        Some("x86_64") => "--target=elf64-x86-64",
        _ => fail(&format!("no binutils object format for {target}")),
    }
}

fn fail(reason: &str) -> ! {
    eprintln!("error: {PREREQUISITE}: {reason}");
    std::process::exit(1);
}
