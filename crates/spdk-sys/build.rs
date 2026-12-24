//! Links the pinned SPDK install and its bundled DPDK statically and compiles
//! the C shims, the registry tests' probe program and the ENA probe tests'
//! program against the same headers and flags.
//!
//! Discovery reads only the install's static pkg-config metadata, from
//! `SPDK_PKG_CONFIG_PATH` (default `/usr/local/lib/pkgconfig`). Every SPDK and
//! DPDK archive links with a scoped `+whole-archive` modifier, in the order the
//! metadata reports, because the NVMe PCIe transport, the PCI bus, the ENA PMD
//! and the ring mempool handlers register from constructors that a plain
//! static link drops without a link error. The build fails, naming the
//! prerequisite, when the metadata, an archive, the pinned version or the
//! headers the checked-in bindings were generated from are absent or differ,
//! and reruns when the metadata, a linked archive or an installed header
//! changes.
//!
//! The build checks the installed NVMe and environment archives for
//! patch-specific symbols.
//!
//! The build reads the symbols of the ENA driver's archive for the two marks
//! that patches of `native/patches` define: one beside the driver's two reads
//! of extended statistics, one beside the reset of its failed probe. It hands
//! the crate each mark's name and whether the linked archive defines it, which
//! the library holds as `ENA_STATISTICS_MARK` and `ENA_STATISTICS_MARKED`, and
//! as `ENA_PROBE_MARK` and `ENA_PROBE_MARKED`, and the crate compiles with
//! `cfg(spdk_sys_ena_probe_marked)` where the archive defines the probe's
//! mark, under which its case on the driver's failed probe is compiled. An
//! archive without a mark, as an install of an earlier patch set
//! holds it, fails no build: over a driver without the statistics mark the
//! port of the main crate reads no allowance counter, and a start of the main
//! crate that attaches a port over a driver without either mark says so in
//! one line. A
//! listing that `nm` cannot give fails the build, as the listings of the two
//! archives above do, and a link plan that names no ENA driver archive hands
//! each mark on as absent.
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
//! that holds no `share` either names no such input. The build hands the
//! digest on only where the record describes the linked archives: where the
//! lane that starts it states their measure in `SPDK_SYS_ARCHIVES`, the
//! SHA-256 of the record's `Archive: ` lines is that value, and with the
//! variable unset, or set to a value that is no UTF-8, which Cargo keys as
//! unset, the record is bound to the archives by its place under the
//! prefix alone. Under either, the digest is handed on only where the
//! library directory resolves, through links, to the `lib` of the resolved
//! prefix and each linked archive to a file under it, as does each archive
//! in that directory of a library the link takes by a bare name. The link
//! searches that directory at every link, and the script reads it at its
//! run alone: ahead of that read the build names each such archive that
//! stands as a rerun input and keeps, for each that does not, a link to its
//! place in a directory of its own that it names, so an archive that
//! appears there behind that look reruns the script at the next build,
//! which holds it to the prefix's `lib` as the others. The prefix
//! is resolved once, ahead of the record's read: the record's file is
//! resolved under it, with each link followed, and read only where the
//! resolved file stands under the resolved prefix, the archives are staged
//! from the files that check resolved, and the digest is handed on behind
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
//! this check, and one whose headers differ in a byte outside the quoted
//! lead of such a path fails the build. A path that a header holds as a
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
//! mark as absent and a library that does not exist.

use std::env;
use std::fmt::Write as _;
use std::fs;
use std::io::{self, Read as _};
use std::iter;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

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
/// The compiler reads the selected output from `OUT_DIR/generated`, the copy [`captured`] takes.
const CAPTURED: &str = "generated";
const CAPTURING: &str = "generated.staged";
const OUTPUT_FILES: [&str; 3] = ["bindings.rs", "layout.inc", "layout_table.rs"];
/// The directory under `OUT_DIR` that holds, for each library the link takes by a bare name whose
/// archive does not stand in the library directory, a link to that archive's place: [`watch`].
const CANDIDATES: &str = "candidates";
/// The longest [`watch`] waits, in seconds, for the clock that stamps the output directory to pass
/// the time of its directory's making.
const TICK_SECONDS: u64 = 5;

struct Archive {
    copy: PathBuf,
    installed: PathBuf,
}

fn main() {
    println!("cargo::rerun-if-env-changed=SPDK_PKG_CONFIG_PATH");
    println!("cargo::rerun-if-env-changed=SPDK_SYS_BINDINGS_ONLY");
    println!("cargo::rerun-if-env-changed=SPDK_SYS_ARCHIVES");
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
    let pc_path =
        env::var("SPDK_PKG_CONFIG_PATH").unwrap_or_else(|_| DEFAULT_PKG_CONFIG_PATH.into());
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
    let pc = PkgConfig { path: pc_path };

    // `metadata::answers` holds which bytes of each answer the build keeps
    // and which failure it reports; this function starts the processes.
    let metadata::Answers {
        libdir,
        includedir,
        prefix,
        cflags,
        spdk_libs,
        dpdk_libs,
        module_dirs,
    } = metadata::answers(pc.answers(metadata::QUERIES)).unwrap_or_else(|reason| fail(&reason));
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
    // directory, with all it holds, at each build. The script names no directory above `share`: the
    // prefix holds the archives' directory, and a change of that directory would rerun the checks of
    // a warm build for an archive replaced by an older file. A record that keeps an older time is
    // read at the script's next rerun: one written in place and set back to its old time, and one
    // made unreadable. One exchanged by a rename moves its directory's time and reruns the script.
    // The record is read in the one arm that names it as
    // a rerun input and nowhere else, behind the one check of its directory, so no digest comes from
    // a place Cargo was not told of.
    //
    // The install is resolved once, ahead of the record's read: its prefix, which stands two levels
    // above the record's directory, with each link followed. The record's file is resolved once
    // under that place, each link at `share`, at the record's directory and at `build.txt` followed,
    // and the resolved file is the one read, only where it stands under the resolved prefix: a record
    // that a link leads to outside the prefix gives no digest and fails no build. The library
    // directory and each archive are held to the prefix below, and the archives are staged from the
    // resolved paths that check read. A prefix or an archive that is a link, turned to another
    // install between two reads of one run, then gives no digest of the one for archives of the
    // other.
    let directory = record.as_deref().filter(|held| Path::new(held).is_dir());
    let root = directory.and_then(|directory| {
        let prefix = Path::new(directory).ancestors().nth(2)?;
        let below = Path::new(directory).strip_prefix(prefix).ok()?;
        let root = fs::canonicalize(prefix).ok()?;
        let record = root.join(below);
        Some((root, record))
    });
    let recorded = match directory {
        Some(directory) => {
            println!("cargo::rerun-if-changed={directory}");
            let file = select::record_file(directory);
            if fs::metadata(&file).is_ok_and(|entry| entry.is_file()) {
                println!("cargo::rerun-if-changed={file}");
                let held = root.as_ref().and_then(|(root, record)| {
                    let file = fs::canonicalize(select::record_file(record.to_str()?)).ok()?;
                    file.starts_with(root).then_some(file)
                });
                held.as_deref().and_then(select::install_patches)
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
    // The watch for the archives of bare names is armed ahead of the check that reads them below: an
    // archive that stands at the watch's look is read by the check, and one that appears behind the
    // look, ahead of the check's read or behind it, reruns the script at the next build.
    watch(&libdir, &plan.system, &out)
        .unwrap_or_else(|e| fail(&format!("watching {} for archives: {e}", libdir.display())));
    // The record under the prefix describes the linked archives only where they are the prefix's
    // own: the library directory resolves, through links, to the `lib` of the resolved prefix, and
    // each archive of the link plan to a file under it. A library the plan names bare is left to the
    // linker where the library directory, which is a search path of the link, holds no archive of its
    // name; an entry of that name there, a link that leads nowhere among them, is held as a planned
    // archive is. Each planned archive is resolved once here, and the staging copies from the paths
    // this check read.
    let named = |name: &String| libdir.join(format!("lib{name}.a"));
    let planned = plan.archives.iter().chain(&plan.bundled);
    let sources: Vec<Option<PathBuf>> = planned
        .map(|name| fs::canonicalize(named(name)).ok())
        .collect();
    let own = root.as_ref().is_some_and(|(root, _)| {
        let lib = root.join("lib");
        let inside = |file: &Option<PathBuf>| {
            let file = file.as_ref();
            file.is_some_and(|file| file.starts_with(&lib))
        };
        let searched = |name: &&String| fs::symlink_metadata(named(name)).is_ok();
        let mut bare = plan.system.iter().filter(searched);
        fs::canonicalize(&libdir).is_ok_and(|resolved| resolved == lib)
            && sources.iter().all(inside)
            && bare.all(|name| inside(&fs::canonicalize(named(name)).ok()))
    });
    // The lane's measure of the linked archives, where the lane states one, is held to the record's
    // own `Archive: ` lines. The variable is handed on as the environment holds it and read as Cargo
    // keys the rerun on it.
    let measured = env::var_os("SPDK_SYS_ARCHIVES");
    let installed = recorded.filter(|_| own).and_then(|recorded| {
        let archives = recorded.archives.as_bytes();
        let archives = (!archives.is_empty()).then(|| sha256::hex(archives));
        select::agreed(recorded.patches, archives.as_deref(), measured.as_deref())
    });
    let staged = staged_archives(&libdir, &plan, &sources, &out);
    // The digest is handed on behind the staging: a run that fails at a step ahead hands on none.
    println!(
        "cargo::rustc-env=SPDK_SYS_INSTALL_PATCHES={}",
        installed.unwrap_or_default()
    );
    let archive = |name: &str| Archive {
        copy: staged.join(copy_file(name)),
        installed: libdir.join(format!("lib{name}.a")),
    };
    check_nvme_listener(&archive("spdk_nvme")).unwrap_or_else(|reason| fail(&reason));
    let env_archive = archive("spdk_env_dpdk");
    archive_symbols(&env_archive)
        .and_then(|symbols| metadata::check_env_init_log(&env_archive.installed, &symbols))
        .unwrap_or_else(|reason| fail(&reason));
    // The marks are read in the copy of the driver's archive that the link takes. An archive that
    // lacks one is an older install's and fails nothing here.
    let listing = plan
        .archives
        .iter()
        .any(|name| name == metadata::ENA_ARCHIVE)
        .then(|| {
            archive_symbols(&archive(metadata::ENA_ARCHIVE)).unwrap_or_else(|reason| fail(&reason))
        });
    let marked = |mark: &str| {
        let listing = listing.as_deref();
        listing.is_some_and(|symbols| metadata::ena_marked(symbols, mark))
    };
    emit_ena_marks(
        marked(metadata::ENA_STATISTICS_MARK),
        marked(metadata::ENA_PROBE_MARK),
    );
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
    for archive in &plan.archives {
        let name = metadata::checked_name(archive);
        println!("cargo::rustc-link-lib=static:+whole-archive,-bundle={name}");
        let _ = writeln!(recorded, "archive {}", tracked(archive).display());
    }
    for archive in &plan.bundled {
        let name = metadata::checked_name(archive);
        println!("cargo::rustc-link-lib=static:-bundle={name}");
        let _ = writeln!(recorded, "static {}", tracked(archive).display());
    }
    for lib in &plan.system {
        println!("cargo::rustc-link-lib=dylib={lib}");
        let _ = writeln!(recorded, "system {lib}");
    }
    if install.lineage.is_none() {
        println!(
            "cargo::warning={} records no lineage from a controlled native build",
            install.record.display()
        );
    }

    let compiled = compile_shim(
        &out,
        &generated,
        &cflags,
        &archive("rte_bus_pci"),
        sanitizer,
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
    println!("cargo::rustc-link-search=native={}", libdir.display());
    // The registry tests and the ENA probe tests link their programs with
    // the rustc that builds this crate.
    let rustc = env::var("RUSTC").unwrap_or_else(|_| fail("RUSTC is unset"));
    println!("cargo::rustc-env=SPDK_SYS_RUSTC={rustc}");
}

fn copy_file(archive: &str) -> String {
    format!("lib{}.a", metadata::checked_name(archive))
}

/// Names to Cargo what reruns the script for an archive in `libdir` of a library of `system`, which
/// the link takes by a bare name: the library directory is a search path of the link, which finds
/// such an archive there ahead of the system's directories at every link, and the check of the
/// prefix's own archives reads it at the script's run alone. An archive that resolves to a file is
/// named itself. For one that does not, a link to its place stands in [`CANDIDATES`], a directory
/// of the script's own, which is named in its place: Cargo reruns the script at every build for a
/// named path that is missing, and in a named directory it passes over a link while that leads
/// nowhere and takes the link's own time once it leads to a file. That time is later than the
/// directory's making in this run, by the clock that stamps the output directory, which is no
/// earlier than the script's start as Cargo holds it there; the directory's own time, which the
/// making of its links moved, is set to the epoch's start. So a warm build reruns no script while
/// no such archive appears, and one that appears behind this look reruns it at the next build,
/// whatever its own time, where the check reads it. One that stands and is exchanged for a file of
/// an older time reruns no script.
///
/// # Errors
///
/// The system's error for the directory or a link that is not made, and a sentence of its own
/// where a link's time has not passed the directory's making within [`TICK_SECONDS`].
fn watch(libdir: &Path, system: &[String], out: &Path) -> io::Result<()> {
    let watched = out.join(CANDIDATES);
    match fs::remove_dir_all(&watched) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    fs::create_dir(&watched)?;
    let made = fs::metadata(&watched)?.modified()?;
    let limit = Instant::now() + Duration::from_secs(TICK_SECONDS);
    for name in system {
        let file = format!("lib{name}.a");
        let candidate = libdir.join(&file);
        if fs::metadata(&candidate).is_ok() {
            println!("cargo::rerun-if-changed={}", candidate.display());
            continue;
        }
        let link = watched.join(&file);
        std::os::unix::fs::symlink(&candidate, &link)?;
        // The file system stamps a link with the time of its last clock tick: a link made within
        // the tick of the directory's making is made again behind it.
        while fs::symlink_metadata(&link)?.modified()? <= made {
            if Instant::now() > limit {
                return Err(io::Error::other(format!(
                    "a link made in {} still bears the time of that directory's making after \
                     {TICK_SECONDS} seconds: the clock that stamps the output directory does not \
                     advance, so Cargo would rerun no build for an archive that appears",
                    watched.display()
                )));
            }
            thread::sleep(Duration::from_millis(1));
            fs::remove_file(&link)?;
            std::os::unix::fs::symlink(&candidate, &link)?;
        }
    }
    fs::File::open(&watched)?.set_modified(SystemTime::UNIX_EPOCH)?;
    println!("cargo::rerun-if-changed={}", watched.display());
    Ok(())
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

/// Copies each planned archive into a new staging directory under `out`. `sources` holds, in the
/// plan's order, the file each archive's name resolved to at the build's one check of it, and the
/// copy is taken from that file: an archive's link turned elsewhere behind the check stages the
/// checked file. An archive that resolved to no file is copied by its name, which fails as before.
fn staged_archives(
    libdir: &Path,
    plan: &metadata::LinkPlan,
    sources: &[Option<PathBuf>],
    out: &Path,
) -> PathBuf {
    let staged = out.join(STAGED);
    match fs::remove_dir_all(&staged) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            fail(&format!("emptying {}: {e}", staged.display()))
        }
        _ => {}
    }
    fs::create_dir(&staged).unwrap_or_else(|e| fail(&format!("making {}: {e}", staged.display())));
    let planned = plan.archives.iter().chain(&plan.bundled);
    for (archive, source) in planned.zip(sources) {
        let installed = libdir.join(format!("lib{archive}.a"));
        let source = source.as_deref().unwrap_or(&installed);
        let copy = staged.join(copy_file(archive));
        let copied = fs::metadata(source)
            .and_then(|entry| entry.modified())
            .and_then(|modified| fs::copy(source, &copy).map(|_| modified))
            .and_then(|modified| {
                let mut opening = [0; 8];
                let mut file = fs::File::open(&copy)?;
                file.read_exact(&mut opening)?;
                // Cargo reruns the build script when a path listed by `rerun-if-changed` has a
                // modification time later than the script's last start.
                file.set_modified(modified).map(|()| opening)
            });
        let opening =
            copied.unwrap_or_else(|e| fail(&format!("copying {}: {e}", installed.display())));
        metadata::check_archive_members(&installed, &opening)
            .unwrap_or_else(|reason| fail(&reason));
    }
    staged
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
    emit_ena_marks(false, false);
    println!("cargo::rustc-env=SPDK_SYS_PINS=bindings of {name}, no install read.");
    println!("cargo::rustc-env=SPDK_SYS_RUSTC={rustc}");
    println!("cargo::rustc-link-lib=static=spdk_sys_bindings_only");
}

/// Hands the crate the name of each of the ENA driver's two marks and whether the linked driver's
/// archive defines it: the name once more for an archive that does, and no bytes for one that
/// does not. Where the archive defines the probe's mark the crate compiles with
/// `cfg(spdk_sys_ena_probe_marked)`, under which its case on the driver's failed probe stands.
fn emit_ena_marks(statistics: bool, probe: bool) {
    for (name, mark, marked) in [
        ("STATISTICS", metadata::ENA_STATISTICS_MARK, statistics),
        ("PROBE", metadata::ENA_PROBE_MARK, probe),
    ] {
        println!("cargo::rustc-env=SPDK_SYS_ENA_{name}_MARK={mark}");
        println!(
            "cargo::rustc-env=SPDK_SYS_ENA_{name}_MARKED={}",
            if marked { mark } else { "" }
        );
    }
    println!("cargo::rustc-check-cfg=cfg(spdk_sys_ena_probe_marked)");
    if probe {
        println!("cargo::rustc-cfg=spdk_sys_ena_probe_marked");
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
const SHIM_SOURCES: [&str; 4] = ["shim.c", "log.c", "mbuf.c", "mbuf_free.c"];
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

/// Starts every source that reads no size of the PCI bus object, reads that
/// size while they compile, then starts [`REGISTRY_SOURCE`] and
/// [`ENA_PROBE_SOURCE`] with it and archives every object but the two test
/// programs'. Per-function and per-object sections let
/// the final link drop unused shims, and `-pipe` overlaps each source's
/// assembly with its compilation. Compiler stderr becomes cargo warnings
/// only when every source compiles.
fn compile_shim(
    out: &Path,
    generated: &Path,
    cflags: &[String],
    bus: &Archive,
    sanitizer: Option<&str>,
) -> Result<(), String> {
    let debug = env::var("DEBUG").as_deref() == Ok("true");
    let compile = |source: &'static str, define: Option<String>| {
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
            .args(define)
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
        if source != PROBE_SOURCE && source != ENA_PROBE_SOURCE {
            objects.push(object);
        }
    }
    if let Some(failure) = failure {
        return Err(failure);
    }
    for line in warnings.lines() {
        println!("cargo::warning={line}");
    }
    let archive = out.join("libspdk_sys_shim.a");
    let _ = fs::remove_file(&archive);
    let archived = Command::new("ar")
        .arg(bfd_target())
        .arg("crsD")
        .arg(&archive)
        .args(&objects)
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

fn check_nvme_listener(archive: &Archive) -> Result<(), String> {
    let symbols = archive_symbols(archive)?;
    let installed = archive.installed.display();
    let mut driver = false;
    for record in symbols.lines() {
        let mut fields = record.split_whitespace();
        match (fields.next(), fields.next()) {
            (Some("nvme_driver_init"), Some("T")) => driver = true,
            (Some("spdk_pci_event_listen"), Some(_)) => {
                return Err(format!(
                    "{installed} holds the PCI uevent listener symbol; rebuild with crates/spdk-sys/native/install.sh",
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
    nm_listing(archive, &["--format=posix"])
}

fn nm_listing(archive: &Archive, options: &[&str]) -> Result<String, String> {
    let installed = archive.installed.display().to_string();
    let output = Command::new("nm")
        .arg(bfd_target())
        .args(options)
        .arg(&archive.copy)
        .output()
        .map_err(|e| format!("running nm on {installed}: {e}"))?;
    if !output.status.success() || !output.stderr.is_empty() {
        let said = String::from_utf8_lossy(&output.stderr)
            .replace(&archive.copy.display().to_string(), &installed);
        return Err(format!(
            "reading symbols of {installed}: {}: {}",
            output.status,
            said.trim(),
        ));
    }
    String::from_utf8(output.stdout).map_err(|e| format!("reading symbols of {installed}: {e}"))
}

/// The size of the exported `rte_pci_bus` object, which the registry
/// query's view of the PCI bus must match.
fn pci_bus_size(archive: &Archive) -> Result<String, String> {
    let installed = archive.installed.display();
    let listing = nm_listing(archive, &["-S", "--defined-only"])?;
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

/// The `--target` option naming the target's object format for `ar` and
/// `nm`; the build fails for an architecture other than `aarch64` and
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

/// pkg-config restricted to the install's metadata directory.
struct PkgConfig {
    path: String,
}

impl PkgConfig {
    /// Starts the queries side by side and returns what each gave, in query
    /// order: the bytes it printed, or its failure.
    fn answers<const N: usize>(&self, queries: [&[&str]; N]) -> [Result<Vec<u8>, String>; N] {
        queries
            .map(|args| (args, self.spawn(args)))
            .map(|(args, child)| self.answer(args, child))
    }

    fn spawn(&self, args: &[&str]) -> io::Result<Child> {
        Command::new("pkg-config")
            .args(args)
            .env("PKG_CONFIG_PATH", &self.path)
            .env("PKG_CONFIG_LIBDIR", &self.path)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
    }

    fn answer(&self, args: &[&str], child: io::Result<Child>) -> Result<Vec<u8>, String> {
        let out = child
            .and_then(Child::wait_with_output)
            .map_err(|e| format!("running pkg-config: {e}"))?;
        if !out.status.success() {
            return Err(format!(
                "no usable pkg-config metadata in {} (pkg-config {}: {})",
                self.path,
                args.join(" "),
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        Ok(out.stdout)
    }
}

fn fail(reason: &str) -> ! {
    eprintln!("error: {PREREQUISITE}: {reason}");
    std::process::exit(1);
}
