//! Tests of the link plan and the release check over written metadata and
//! fixture libdirs of empty archive files, and of what the build keeps of
//! the words the reader of `pkg-config`'s answers gives it.
//!
//! A plan test gives [`link_plan`] the words of the static link metadata and
//! a libdir it made, and a release test gives [`check_spdk_version`] a header
//! as text; each compares the plan or the refusal. Two tests check the
//! fixture itself: how it names a new libdir and what it refuses to write
//! into. The case of the answers gives [`answers`] the words of each query,
//! or its refusal, and compares what the build keeps; the cases of
//! `answer_tests` hold the reader's own table. The native
//! link itself runs in the crate's build, from the same module.

use std::fs;
use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::string::{String, ToString};
use std::sync::atomic::{AtomicU32, Ordering};
use std::vec::Vec;

use crate::metadata::{
    Answers, ENA_PROBE_MARK, ENA_START_MARK, ENA_STATISTICS_MARK, LinkPlan, SPDK_VERSION,
    absent_patches, answers, check_archive_members, check_doorbell_request,
    check_ena_metrics_result, check_ena_queue_release, check_env_init_log, check_kept_controllers,
    check_reap_completions, check_sigbus_chain, check_spdk_version, ena_marked, lacking, link_plan,
    modules_link_from,
};

/// libdpdk's static libs in the installed shape: the whole-archive scope,
/// then the same libraries offered dynamically and the system libraries.
const DPDK: &str = "-Wl,--whole-archive -L/opt/spdk/lib -l:librte_bus_pci.a \
     -l:librte_net_ena.a -l:librte_mempool_ring.a -l:librte_ethdev.a -l:librte_eal.a \
     -Wl,--no-whole-archive -Wl,--export-dynamic -Wl,--as-needed -lrte_ethdev -lrte_eal \
     -pthread -lm -ldl -lnuma";

/// SPDK's static libs for its NVMe, DPDK environment and system modules. It
/// names its build tree as search paths, its own and DPDK's libraries by
/// `-l`, and ISA-L's archive by its absolute build-tree path.
const SPDK: &str = "-L/opt/spdk/lib -L/tmp/build/spdk/dpdk/build/lib -lspdk_nvme \
     -lspdk_env_dpdk -lspdk_util -lspdk_log -lrte_eal -lrte_bus_pci -lrte_mempool_ring \
     /tmp/build/spdk/isa-l/.libs/libisal.a -pthread -lrt -luuid -lm -lnuma -lasan";

/// Every archive [`SPDK`] and [`DPDK`] name.
const ARCHIVES: [&str; 10] = [
    "spdk_nvme",
    "spdk_env_dpdk",
    "spdk_util",
    "spdk_log",
    "rte_bus_pci",
    "rte_net_ena",
    "rte_mempool_ring",
    "rte_ethdev",
    "rte_eal",
    "isal",
];

/// Puts an empty `lib<name>.a` in `dir` for each of `archives`.
///
/// # Errors
///
/// `AlreadyExists` when anything is at an archive's path, a link included,
/// so the fixture writes through no path it did not make.
fn populate_libdir(dir: &Path, archives: &[&str]) -> io::Result<()> {
    for archive in archives {
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(dir.join(std::format!("lib{archive}.a")))?;
    }
    Ok(())
}

/// Makes `dir` as a new directory without group or other access, holding an
/// empty `lib<name>.a` for each of `archives`.
///
/// # Errors
///
/// `AlreadyExists` when anything is at `dir` or at an archive's path, so the
/// fixture writes only into a directory it made and through no link.
fn make_libdir(dir: &Path, archives: &[&str]) -> io::Result<()> {
    fs::DirBuilder::new().mode(0o700).create(dir)?;
    populate_libdir(dir, archives)
}

/// Makes a new directory under `root`, without group or other access, named
/// for `case`, this process and the first count from `count` on whose name
/// is free. A name that is taken, such as one a run that ended early left
/// behind, is passed over and left as it is.
///
/// # Errors
///
/// The error of the directory's creation, other than `AlreadyExists`.
fn fresh_dir(root: &Path, case: &str, count: u32) -> io::Result<PathBuf> {
    for count in count.. {
        let dir = root.join(std::format!(
            "spdk-sys-metadata-{case}-{}-{count}",
            std::process::id()
        ));
        match fs::DirBuilder::new().mode(0o700).create(&dir) {
            Ok(()) => return Ok(dir),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

/// A new libdir holding an empty `lib<name>.a` for each of `archives`, under
/// the crate's build output directory, which Cargo keeps inside the user's
/// target directory. The case, the process and a count name it, so tests
/// that run together and runs that overlap each make their own.
fn libdir(case: &str, archives: &[&str]) -> PathBuf {
    static MADE: AtomicU32 = AtomicU32::new(0);
    let dir = fresh_dir(
        Path::new(env!("OUT_DIR")),
        case,
        MADE.fetch_add(1, Ordering::Relaxed),
    )
    .unwrap();
    populate_libdir(&dir, archives).unwrap();
    dir
}

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(ToString::to_string).collect()
}

/// The words of `text`, written with single spaces between them, as the reader gives an answer's.
fn words(text: &str) -> Vec<String> {
    let parted = text.split(' ').filter(|word| !word.is_empty());
    parted.map(ToString::to_string).collect()
}

/// The plan of the libraries `spdk` and `dpdk`, each written as one text of words.
fn planned(
    spdk: &str,
    dpdk: &str,
    libdir: &Path,
    sanitizer: Option<&str>,
) -> Result<LinkPlan, String> {
    link_plan(&words(spdk), &words(dpdk), libdir, sanitizer)
}

fn refusal(spdk: &str, dpdk: &str, libdir: &Path) -> String {
    planned(spdk, dpdk, libdir, None).expect_err("the link plan accepted the metadata")
}

/// SPDK's archives keep SPDK's order and precede libdpdk's scope in its
/// order; each DPDK library SPDK or libdpdk offers dynamically links once,
/// as the scope's archive; the only dynamic libraries are system libraries,
/// each once.
#[test]
fn the_installed_metadata_links_every_spdk_and_dpdk_archive_whole_in_reported_order() {
    let dir = libdir("ordered", &ARCHIVES);
    let plan = planned(SPDK, DPDK, &dir, None).unwrap();
    assert_eq!(
        plan,
        LinkPlan {
            archives: names(&ARCHIVES[..9]),
            bundled: names(&["isal"]),
            system: names(&["rt", "uuid", "m", "numa", "asan", "dl"]),
        }
    );
    let _ = fs::remove_dir_all(&dir);
}

/// The Rust sanitizer runtime supplies `asan`, so a sanitized plan drops it,
/// and it drops nothing else, whether SPDK's metadata names the library or
/// libdpdk's trailing libraries do. A plan with no sanitizer keeps the
/// library: the build forms such a plan only where libdpdk's words, which
/// select the sanitizer, hold no `-lasan`.
#[test]
fn only_a_sanitized_plan_drops_the_installs_asan_library() {
    let dir = libdir("sanitized", &ARCHIVES);
    let spdk_without = SPDK.replace(" -lasan", "");
    let dpdk_with = std::format!("{DPDK} -lasan");
    assert!(!spdk_without.contains("asan"));
    let ordinary = planned(SPDK, DPDK, &dir, None).unwrap();
    assert_eq!(
        ordinary.system,
        names(&["rt", "uuid", "m", "numa", "asan", "dl"])
    );
    for (spdk, dpdk) in [(SPDK, DPDK), (spdk_without.as_str(), dpdk_with.as_str())] {
        let sanitized = planned(spdk, dpdk, &dir, Some("address")).unwrap();
        assert_eq!(sanitized.system, names(&["rt", "uuid", "m", "numa", "dl"]));
        assert_eq!(sanitized.archives, ordinary.archives);
        assert_eq!(sanitized.bundled, ordinary.bundled);
    }
    let _ = fs::remove_dir_all(&dir);
}

/// A DPDK library outside libdpdk's whole-archive scope would link a second,
/// partial DPDK copy, whether SPDK or libdpdk's own trailing libraries name
/// it.
#[test]
fn a_dpdk_library_outside_the_whole_archive_scope_is_refused() {
    let dir = libdir("outside", &ARCHIVES);
    let from_spdk = std::format!("{SPDK} -lrte_net_ixgbe");
    let from_dpdk = std::format!("{DPDK} -lrte_vhost");
    for (spdk, dpdk, library) in [
        (from_spdk.as_str(), DPDK, "rte_net_ixgbe"),
        (SPDK, from_dpdk.as_str(), "rte_vhost"),
    ] {
        assert_eq!(
            refusal(spdk, dpdk, &dir),
            std::format!("{library} is outside libdpdk's static whole-archive scope")
        );
    }
    let _ = fs::remove_dir_all(&dir);
}

/// A link token the plan cannot place is refused by name rather than passed
/// to the linker or dropped. A library name holds ASCII letters, digits and
/// underscores alone, in either spelling and for every family, whether or
/// not the libdir holds a file of the refused name.
#[test]
fn an_unrecognized_metadata_token_is_refused_by_name() {
    let plain = libdir("token", &ARCHIVES);
    let named = libdir(
        "token-files",
        &[
            &ARCHIVES[..],
            &[
                "spdk_a-b",
                "rte_a-b",
                "a-b",
                "spdk_a:b",
                "spdk_a\u{e9}b",
                "a:b",
            ],
        ]
        .concat(),
    );
    // `-lspdk_a/b` would name this file.
    fs::create_dir(named.join("libspdk_a")).unwrap();
    fs::write(named.join("libspdk_a/b.a"), "").unwrap();
    for token in [
        "-Wl,-rpath,/opt/spdk/lib",
        "-l:libspdk_nvme.a",
        "-lfoo.so",
        "-l",
        "/opt/spdk/lib/libisal.so",
        "/opt/spdk/lib/lib.a",
        "-framework",
        "-Wl,--whole-archive",
        "-lspdk_a-b",
        "-lrte_a-b",
        "-lrte_eal.so",
        "/opt/spdk/lib/libspdk_a-b.a",
        "/opt/spdk/lib/librte_a-b.a",
        "/opt/spdk/lib/liba-b.a",
        "-la:b",
        "-lspdk_a:b",
        "-lspdk_a/b",
        "-lspdk_a\u{e9}b",
        "/opt/spdk/lib/libspdk_a:b.a",
        "/opt/spdk/lib/libspdk_a\u{e9}b.a",
        "/opt/spdk/lib/liba:b.a",
    ] {
        let spdk = std::format!("{SPDK} {token}");
        for dir in [&plain, &named] {
            assert_eq!(
                refusal(&spdk, DPDK, dir),
                std::format!("unrecognized pkg-config link token {token}")
            );
        }
    }
    let _ = fs::remove_dir_all(&plain);
    let _ = fs::remove_dir_all(&named);
}

/// libdpdk's whole-archive scope holds only search paths and archives
/// spelled `-l:lib<name>.a` with a library name, so a library named by `-l`,
/// a shared object, an archive named by path and an archive whose name holds
/// another character are each refused by token. A metadata with no archive
/// in a scope links no DPDK at all.
#[test]
fn a_whole_archive_scope_other_than_static_archives_or_none_is_refused() {
    let dir = libdir("scope", &[&ARCHIVES[..], &["rte_a-b", "rte_a:b"]].concat());
    // `-l:libsub/rte_x.a` would name this file.
    fs::create_dir(dir.join("libsub")).unwrap();
    fs::write(dir.join("libsub/rte_x.a"), "").unwrap();
    for entry in [
        "-lrte_eal",
        "-l:librte_eal.so",
        "/opt/spdk/lib/librte_eal.a",
        "-l:lib.a",
        "-l:librte_a-b.a",
        "-l:librte_eal.a:x.a",
        "-l:librte_a:b.a",
        "-l:libsub/rte_x.a",
    ] {
        // The scope keeps `rte_eal`, so only the entry itself can refuse.
        let dpdk = DPDK.replace("-l:librte_eal.a", &std::format!("-l:librte_eal.a {entry}"));
        assert_eq!(
            refusal(SPDK, &dpdk, &dir),
            std::format!(
                "libdpdk's whole-archive scope holds {entry}, not a search path or a -l:lib<name>.a archive whose name holds ASCII letters, digits and underscores alone"
            )
        );
    }
    for dpdk in [
        "-lrte_eal -lm",
        "-Wl,--whole-archive -L/opt/spdk/lib -Wl,--no-whole-archive -lm",
    ] {
        assert_eq!(
            refusal("-lspdk_nvme", dpdk, &dir),
            "libdpdk's static metadata holds no archive in a whole-archive scope"
        );
    }
    let _ = fs::remove_dir_all(&dir);
}

/// Each archive the plan links, SPDK, DPDK or bundled, must be a file in
/// libdpdk's libdir.
#[test]
fn a_missing_static_archive_is_refused_by_path() {
    for missing in ["spdk_util", "rte_net_ena", "isal"] {
        let present: Vec<&str> = ARCHIVES.into_iter().filter(|a| *a != missing).collect();
        let dir = libdir(missing, &present);
        assert_eq!(
            refusal(SPDK, DPDK, &dir),
            std::format!(
                "missing static archive {}",
                dir.join(std::format!("lib{missing}.a")).display()
            )
        );
        let _ = fs::remove_dir_all(&dir);
    }
}

/// The pinned release's header passes; any other major, minor or patch
/// field, or a header missing one, is refused naming the header.
#[test]
fn an_spdk_release_other_than_the_pinned_one_is_refused() {
    let header = Path::new("/opt/spdk/include/spdk/version.h");
    let declare = |[major, minor, patch]: [&str; 3]| {
        std::format!(
            "#ifndef SPDK_VERSION_H\n#define SPDK_VERSION_H\n\
             #define SPDK_VERSION_MAJOR\t{major}\n#define SPDK_VERSION_MINOR\t{minor}\n\
             #define SPDK_VERSION_PATCH\t{patch}\n#define SPDK_VERSION_SUFFIX\t\"\"\n\
             #define SPDK_VERSION_NUM(major, minor, patch) \\\n"
        )
    };
    let refused = |found: [&str; 3]| {
        Err(std::format!(
            "{} declares SPDK {found:?}, expected {SPDK_VERSION:?}",
            header.display()
        ))
    };
    assert_eq!(check_spdk_version(header, &declare(SPDK_VERSION)), Ok(()));
    for other in [
        ["24", "5", "1"],
        ["25", "1", "0"],
        ["25", "5", "0"],
        ["25", "05", "1"],
    ] {
        assert_eq!(check_spdk_version(header, &declare(other)), refused(other));
    }
    let unpatched = declare(SPDK_VERSION).replace("#define SPDK_VERSION_PATCH\t1\n", "");
    assert!(!unpatched.contains("SPDK_VERSION_PATCH"));
    assert_eq!(
        check_spdk_version(header, &unpatched),
        refused(["25", "5", ""])
    );
    // A longer identifier that begins with a field's name is another macro.
    for (exact, longer, found) in [
        (
            "#define SPDK_VERSION_MAJOR\t25\n",
            "#define SPDK_VERSION_MAJOR25\n",
            ["", "5", "1"],
        ),
        (
            "#define SPDK_VERSION_MINOR\t5\n",
            "#define SPDK_VERSION_MINOR5\n",
            ["25", "", "1"],
        ),
        (
            "#define SPDK_VERSION_PATCH\t1\n",
            "#define SPDK_VERSION_PATCH1\n",
            ["25", "5", ""],
        ),
    ] {
        let pinned = declare(SPDK_VERSION);
        assert!(pinned.contains(exact));
        assert_eq!(
            check_spdk_version(header, &pinned.replace(exact, longer)),
            refused(found)
        );
    }
    // The exact definition decides, wherever a longer identifier stands.
    for (longer, other) in [
        ("#define SPDK_VERSION_MAJOR25\n", ["24", "5", "1"]),
        ("#define SPDK_VERSION_MINOR5\n", ["25", "4", "1"]),
        ("#define SPDK_VERSION_PATCH1\n", ["25", "5", "0"]),
    ] {
        let text = std::format!("{longer}{}", declare(other));
        assert_eq!(check_spdk_version(header, &text), refused(other));
    }
    let strings = std::format!(
        "#define SPDK_VERSION_MAJOR_STRING \"25\"\n#define SPDK_VERSION_PATCH_LEVEL 9\n{}",
        declare(SPDK_VERSION)
    );
    assert_eq!(check_spdk_version(header, &strings), Ok(()));
    let spaced = declare(SPDK_VERSION).replace('\t', "  ");
    assert_eq!(check_spdk_version(header, &spaced), Ok(()));
}

/// A scope archive whose name reaches a file outside the libdir is refused
/// by token: the name is a path here, with the directory it steps through
/// and the file it reaches both present, so only the name rule refuses it.
#[test]
fn a_scope_archive_name_that_leaves_the_libdir_is_refused() {
    let root = libdir("traversal", &[]);
    let dir = root.join("install");
    make_libdir(&dir, &ARCHIVES).unwrap();
    fs::create_dir(dir.join("lib")).unwrap();
    fs::write(root.join("outside.a"), "").unwrap();
    let entry = "-l:lib/../../outside.a";
    assert!(dir.join("lib/../../outside.a").is_file());
    let dpdk = DPDK.replace("-l:librte_eal.a", &std::format!("-l:librte_eal.a {entry}"));
    assert_eq!(
        refusal(SPDK, &dpdk, &dir),
        std::format!(
            "libdpdk's whole-archive scope holds {entry}, not a search path or a -l:lib<name>.a archive whose name holds ASCII letters, digits and underscores alone"
        )
    );
    let _ = fs::remove_dir_all(&root);
}

/// A library name may hold digits and uppercase letters, in every spelling:
/// a system library, SPDK archives named by `-l` and by path, and a scope
/// archive.
#[test]
fn a_library_name_with_digits_and_uppercase_letters_plans_in_every_spelling() {
    let dir = libdir(
        "names",
        &[&ARCHIVES[..], &["spdk_Nvme2", "spdk_Sock3", "rte_Net4"]].concat(),
    );
    let spdk = std::format!("{SPDK} -lspdk_Nvme2 /opt/spdk/lib/libspdk_Sock3.a -lfuse3 -lZ9");
    let dpdk = DPDK.replace("-l:librte_eal.a", "-l:librte_eal.a -l:librte_Net4.a");
    let plan = planned(&spdk, &dpdk, &dir, None).unwrap();
    let mut archives = names(&ARCHIVES[..4]);
    archives.extend(names(&["spdk_Nvme2", "spdk_Sock3"]));
    archives.extend(names(&ARCHIVES[4..9]));
    archives.push("rte_Net4".to_string());
    assert_eq!(plan.archives, archives);
    assert_eq!(plan.bundled, names(&["isal"]));
    assert_eq!(
        plan.system,
        names(&["rt", "uuid", "m", "numa", "asan", "fuse3", "Z9", "dl"])
    );
    let _ = fs::remove_dir_all(&dir);
}

/// The fixture makes its directory and each archive file itself. A path
/// that already exists is refused before any write and is left as it was:
/// an empty directory, a directory holding a link at an archive's path, a
/// link at the directory's path, and an archive named twice.
#[test]
fn a_fixture_directory_that_already_exists_is_refused_unwritten() {
    use std::os::unix::fs::PermissionsExt;
    let root = libdir("occupied", &[]);
    let sentinel = root.join("sentinel");
    fs::write(&sentinel, "kept").unwrap();
    let refused = |dir: &Path, archives: &[&str]| make_libdir(dir, archives).unwrap_err().kind();

    // An existing empty directory: only the directory's exclusive creation refuses it.
    let empty = root.join("empty");
    fs::create_dir(&empty).unwrap();
    assert_eq!(refused(&empty, &["isal"]), io::ErrorKind::AlreadyExists);
    assert_eq!(fs::read_dir(&empty).unwrap().count(), 0);

    // An existing directory holding a link at an archive's path.
    let install = root.join("install");
    fs::create_dir(&install).unwrap();
    std::os::unix::fs::symlink(&sentinel, install.join("libisal.a")).unwrap();
    assert_eq!(
        populate_libdir(&install, &["isal"]).map_err(|error| error.kind()),
        Err(io::ErrorKind::AlreadyExists)
    );
    assert_eq!(fs::read_link(install.join("libisal.a")).unwrap(), sentinel);

    // A link at the directory's path.
    let linked = root.join("linked");
    std::os::unix::fs::symlink(&empty, &linked).unwrap();
    assert_eq!(refused(&linked, &["isal"]), io::ErrorKind::AlreadyExists);
    assert_eq!(fs::read_link(&linked).unwrap(), empty);
    assert_eq!(fs::read_dir(&empty).unwrap().count(), 0);

    // A new directory and an archive named twice: the second creation of the file refuses.
    let twice = root.join("twice");
    assert_eq!(
        refused(&twice, &["isal", "isal"]),
        io::ErrorKind::AlreadyExists
    );
    let made = fs::metadata(&twice).unwrap();
    assert!(made.is_dir());
    assert_eq!(made.permissions().mode() & 0o077, 0);
    assert_eq!(fs::metadata(twice.join("libisal.a")).unwrap().len(), 0);

    assert_eq!(fs::read_to_string(&sentinel).unwrap(), "kept");
    let _ = fs::remove_dir_all(&root);
}

/// A libdir name that is taken is passed over: the fixture makes the next
/// free name and leaves the taken one, and what it holds, as they were.
#[test]
fn a_taken_fixture_name_is_passed_over_and_left_as_it_was() {
    let root = libdir("allocation", &[]);
    let name = |count: u32| {
        root.join(std::format!(
            "spdk-sys-metadata-case-{}-{count}",
            std::process::id()
        ))
    };
    fs::create_dir(name(7)).unwrap();
    let sentinel = name(7).join("sentinel");
    fs::write(&sentinel, "kept").unwrap();
    std::os::unix::fs::symlink(&sentinel, name(8)).unwrap();
    let made = fresh_dir(&root, "case", 7).unwrap();
    assert_eq!(made, name(9));
    assert_eq!(fs::read_dir(&made).unwrap().count(), 0);
    assert_eq!(fs::read_dir(name(7)).unwrap().count(), 1);
    assert_eq!(fs::read_to_string(&sentinel).unwrap(), "kept");
    assert_eq!(fs::read_link(name(8)).unwrap(), sentinel);
    // A root that cannot hold a directory is an error, not another try.
    let missing = fresh_dir(&root.join("absent"), "case", 0).unwrap_err();
    assert_eq!(missing.kind(), io::ErrorKind::NotFound);
    let _ = fs::remove_dir_all(&root);
}

/// An SPDK or DPDK archive SPDK's metadata names by path is the library of
/// its file name: a DPDK library outside libdpdk's scope meets the
/// second-copy refusal, one inside it links once as the scope's archive, and
/// an SPDK archive links whole. Only other archives, such as ISA-L's, link
/// plainly.
#[test]
fn an_spdk_or_dpdk_archive_named_by_path_links_whole_or_is_refused() {
    let dir = libdir(
        "by-path",
        &[&ARCHIVES[..], &["rte_net_ixgbe", "spdk_sock"]].concat(),
    );
    assert_eq!(
        refusal(
            &std::format!("{SPDK} /tmp/build/spdk/dpdk/build/lib/librte_net_ixgbe.a"),
            DPDK,
            &dir
        ),
        "rte_net_ixgbe is outside libdpdk's static whole-archive scope"
    );
    let spdk = std::format!(
        "{SPDK} /tmp/build/spdk/dpdk/build/lib/librte_eal.a /tmp/build/spdk/build/lib/libspdk_sock.a"
    );
    let plan = planned(&spdk, DPDK, &dir, None).unwrap();
    let mut archives = names(&ARCHIVES[..4]);
    archives.push("spdk_sock".to_string());
    archives.extend(names(&ARCHIVES[4..9]));
    assert_eq!(plan.archives, archives);
    assert_eq!(plan.bundled, names(&["isal"]));
    let _ = fs::remove_dir_all(&dir);
}

/// The fixtures use `nm --format=posix` output for `libspdk_env_dpdk.a`.
#[test]
fn an_environment_archive_that_names_err_print_errors_fp_is_refused() {
    let archive = Path::new("/opt/spdk/lib/libspdk_env_dpdk.a");
    let member =
        |name: &str, records: &str| std::format!("{}[{name}]:\n{records}", archive.display());
    let env = member("env.o", "spdk_malloc T 0 4c\nrte_malloc U         \n");
    let patched = member(
        "init.o",
        "ERR_print_errors_cb U         \nopenssl_error_logged t 1210 68\nspdk_env_init T 1278 540\n",
    );
    let unpatched = member(
        "init.o",
        "ERR_print_errors_fp U         \nspdk_env_init T 1210 540\n",
    );
    let other = member("other.o", "ERR_print_errors_fp U         \n");
    for admitted in [
        std::format!("{env}{patched}"),
        std::format!("{patched}{env}"),
        std::format!("{other}{patched}"),
        std::format!("{patched}{other}"),
    ] {
        assert_eq!(check_env_init_log(archive, &admitted), Ok(()), "{admitted}");
    }
    let named = "/opt/spdk/lib/libspdk_env_dpdk.a's member init.o defines spdk_env_init and names \
                 ERR_print_errors_fp, so the init writes OpenSSL's errors past SPDK's log; \
                 build the install again from this checkout with crates/spdk-sys/native/install.sh \
                 build PREFIX, where PREFIX is another absolute path than the prefix of the \
                 refused install, absent or an empty directory, since the script overwrites no \
                 prefix that is not empty, and set SPDK_PKG_CONFIG_PATH to PREFIX/lib/pkgconfig; \
                 repeat each option of the refused install's own build that names no destination, \
                 --enable-asan and --target-arch where it took them, since a build without them \
                 gives an install of another kind; the destination goes as the positional PREFIX \
                 alone";
    for refused in [
        std::format!("{env}{unpatched}"),
        std::format!("{unpatched}{env}"),
    ] {
        assert_eq!(
            check_env_init_log(archive, &refused),
            Err(named.to_string()),
            "{refused}"
        );
    }
    let late = member(
        "late.o",
        "ERR_print_errors_fp U         \nspdk_env_init T 0 10\n",
    );
    let named = "/opt/spdk/lib/libspdk_env_dpdk.a's member late.o defines spdk_env_init and names \
                 ERR_print_errors_fp";
    for refused in [
        std::format!("{patched}{late}"),
        std::format!("{late}{patched}"),
    ] {
        let reason = check_env_init_log(archive, &refused).unwrap_err();
        assert!(reason.starts_with(named), "{refused}: {reason}");
    }
    let undefined = member(
        "init.o",
        "ERR_print_errors_cb U         \nspdk_env_init U         \n",
    );
    assert_eq!(
        check_env_init_log(archive, &std::format!("{env}{undefined}")),
        Err("/opt/spdk/lib/libspdk_env_dpdk.a defines no spdk_env_init".to_string())
    );
}

/// The listing of the ENA driver's archive is read as marked only where a record defines the
/// mark asked for, for each of the patch set's two marks. The fixtures are lines of
/// `nm --format=posix` over `librte_net_ena.a`: the three records of an install of an earlier
/// patch set, whose reads are local symbols under the names the patched reads keep, and the
/// record of the mark as an install built from this tree's patches lists it. A listing with the
/// earlier records alone is unmarked, and so is one in which a member only refers to the mark,
/// by a plain reference or by a weak one, as `nm` lists each for an object that names the symbol
/// and defines none, one that defines a longer name that opens with the mark's, and one that
/// defines the other mark alone. The fixtures spell each mark's name out, so a constant of
/// another name reads its own fixture as unmarked. A reading that took any mention of the name,
/// a weak reference among them, every archive, or either mark for the other, as marked fails
/// here.
#[test]
fn an_ena_archive_is_marked_only_where_a_record_defines_the_mark_asked_for() {
    const STATISTICS: &str = "ena_xstats_return_failed_command";
    const PROBE: &str = "ena_probe_reset_before_free";
    const START: &str = "ena_start_and_stop_keep_held_queues";
    let member = |name: &str, records: &str| {
        std::format!("/opt/spdk/lib/librte_net_ena.a[{name}]:\n{records}")
    };
    let reads = "ena_copy_customer_metrics t 4510 4d8\nena_xstats_get t 4be8 2e4\n\
                 ena_xstats_get_by_id t 49e8 200\n";
    let earlier = member("net_ena_ena_ethdev.c.o", reads);
    for (mark, name, other) in [
        (ENA_STATISTICS_MARK, STATISTICS, PROBE),
        (ENA_PROBE_MARK, PROBE, STATISTICS),
        (ENA_START_MARK, START, PROBE),
    ] {
        let defining = |name: &str| {
            member(
                "net_ena_ena_ethdev.c.o",
                &std::format!("{reads}{name} R 8e8 2\n"),
            )
        };
        let marked = defining(name);
        let referring = |kind: &str| {
            member(
                "net_ena_ena_rss.c.o",
                &std::format!("{name} {kind}         \n"),
            )
        };
        assert!(ena_marked(&marked, mark), "{marked}");
        assert!(
            ena_marked(&std::format!("{}{marked}", referring("U")), mark),
            "a definition of {name} behind a reference"
        );
        for unmarked in [
            String::new(),
            earlier.clone(),
            std::format!("{earlier}{}", referring("U")),
            std::format!("{earlier}{}", referring("w")),
            std::format!("{earlier}{}", referring("v")),
            defining(&std::format!("{name}_of_old")),
            defining(other),
        ] {
            assert!(!ena_marked(&unmarked, mark), "{name}: {unmarked}");
        }
    }
}

/// `lacking` returns `Ok(None)` under every profile when the driver listing defines the three
/// marks and the EAL listing defines the setter and the mark of the lookups' patch, regardless
/// of extra symbols. With one of the
/// five symbols undefined, `lacking` names that patch file alone: in `Ok(Some(line))` under
/// `debug` and in `Err(line)` under every other profile value.
#[test]
fn an_install_without_a_marked_patch_stops_every_profile_but_debug_by_the_patch_s_file() {
    const PREFIX: &str = "/opt/kestrike/spdk";
    const ROWS: [(&str, &str, &str); 5] = [
        (
            "0008-ena-return-failed-statistics-command.patch",
            "rte_net_ena",
            "ena_xstats_return_failed_command",
        ),
        (
            "0009-ena-reset-before-freeing-admin-queues.patch",
            "rte_net_ena",
            "ena_probe_reset_before_free",
        ),
        (
            "0010-ena-keep-queues-of-a-failed-start.patch",
            "rte_net_ena",
            "ena_start_and_stop_keep_held_queues",
        ),
        (
            "0011-eal-hold-each-page-ahead-of-its-frame-read.patch",
            "rte_eal",
            "eal_memalloc_set_page_hold",
        ),
        (
            "0013-config-find-no-optional-library-of-the-build-host.patch",
            "rte_eal",
            "eal_config_finds_no_optional_library",
        ),
    ];
    // The remedy `rebuilt`. A remedy that names the bare build alone sends the builder of a
    // sanitized or a portable install to a build of another kind.
    const ACT: &str = "; build the install again from this checkout with \
                       crates/spdk-sys/native/install.sh build PREFIX, where PREFIX is another \
                       absolute path than /opt/kestrike/spdk, absent or an empty directory, since \
                       the script overwrites no prefix that is not empty, and set \
                       SPDK_PKG_CONFIG_PATH to PREFIX/lib/pkgconfig; repeat each option of the \
                       refused install's own build that names no destination, --enable-asan and \
                       --target-arch where it took them, since a build without them gives an \
                       install of another kind; the destination goes as the positional PREFIX \
                       alone";
    let listing = |archive: &str, without: &str, more: &str| {
        let mut records = std::format!("/opt/kestrike/spdk/lib/lib{archive}.a[member.o]:\n");
        for (_, of, symbol) in ROWS {
            if of == archive && symbol != without {
                records.push_str(&std::format!("{symbol} R 8e8 2\n"));
            }
        }
        records.push_str(more);
        records
    };
    let absent = |without: &str, more: &str| {
        let (ena, eal) = (
            listing("rte_net_ena", without, more),
            listing("rte_eal", without, more),
        );
        absent_patches(&[("rte_net_ena", &ena), ("rte_eal", &eal)])
    };
    let later = "ena_mark_of_a_later_patch R 900 2\neal_setter_of_a_later_patch T 0 14\n";
    for (more, install) in [("", "every patch"), (later, "one patch more")] {
        for profile in ["release", "debug", ""] {
            let judged = lacking(&absent("", more), profile, PREFIX);
            assert_eq!(judged, Ok(None), "{install} under {profile:?}");
        }
    }
    for (patch, _, symbol) in ROWS {
        let lacked = absent(symbol, later);
        assert_eq!(lacked, [patch], "without {symbol}");
        let Err(line) = lacking(&lacked, "release", PREFIX) else {
            std::panic!("a release build passes without {patch}")
        };
        assert_eq!(
            lacking(&lacked, "debug", PREFIX),
            Ok(Some(line.clone())),
            "the release decision taken under debug stops without {patch}"
        );
        for profile in ["", "Debug", "debug ", "bench"] {
            assert_eq!(
                lacking(&lacked, profile, PREFIX),
                Err(line.clone()),
                "the debug decision taken under {profile:?} passes without {patch}"
            );
        }
        let named = std::format!("the install under {PREFIX} lacks {patch} of ");
        assert!(line.starts_with(&named), "{line}");
        assert!(line.ends_with(ACT) && !line.contains('\n'), "{line}");
        assert_eq!(line.matches(".patch").count(), 1, "{line}");
    }
    let referring = "eal_memalloc_set_page_hold w         \n";
    assert_eq!(
        absent("eal_memalloc_set_page_hold", referring),
        [ROWS[3].0],
        "a weak reference read as a definition"
    );
    let (driver, eal) = (listing("rte_net_ena", "", ""), listing("rte_eal", "", ""));
    let crossed = absent_patches(&[("rte_net_ena", &eal), ("rte_eal", &driver)]);
    let every = ROWS.map(|(patch, _, _)| patch);
    assert_eq!(crossed, every, "a symbol read in another archive's listing");
    assert_eq!(
        absent_patches(&[("rte_net_ena", &driver)]),
        [ROWS[3].0, ROWS[4].0],
        "an archive with no listing read as whole"
    );
    assert_eq!(absent_patches(&[]), every, "no listing");
    let Err(line) = lacking(&every, "release", PREFIX) else {
        std::panic!("a release build passes without the five")
    };
    let named = std::format!(" lacks {} of ", every.join(", "));
    assert!(line.contains(&named), "{line}");
}

/// The fixtures use `nm --format=posix` output for `libspdk_env_dpdk.a`.
#[test]
fn an_environment_archive_that_defines_no_sigbus_range_add_is_refused_by_its_patch_and_prefix() {
    let archive = Path::new("/opt/spdk/lib/libspdk_env_dpdk.a");
    let member =
        |name: &str, records: &str| std::format!("{}[{name}]:\n{records}", archive.display());
    let handler = |records: &str| member("sigbus_handler.o", records);
    let pci = member(
        "pci.o",
        "sigbus_range_add U         \nspdk_pci_device_map_bar T 0 1c0\n",
    );
    let patched = handler(
        "sigbus_fault_sighandler t 0 204\nsigbus_range_add T 204 c4\nsigbus_range_remove T 2c8 74\n",
    );
    for admitted in [
        std::format!("{pci}{patched}"),
        std::format!("{patched}{pci}"),
        patched.clone(),
    ] {
        assert_eq!(
            check_sigbus_chain(archive, b"/opt/spdk\n", &admitted),
            Ok(()),
            "{admitted}"
        );
    }
    let named = "/opt/spdk/lib/libspdk_env_dpdk.a defines no sigbus_range_add, so the install \
                 under /opt/spdk lacks \
                 crates/spdk-sys/native/patches/0005-env-dpdk-chain-sigbus-outside-mapped-bars.patch \
                 and its SIGBUS handler returns to a fault outside every mapped BAR; \
                 build the install again from this checkout with crates/spdk-sys/native/install.sh \
                 build PREFIX, where PREFIX is another absolute path than /opt/spdk, absent or an \
                 empty directory, since the script overwrites no prefix that is not empty, and set \
                 SPDK_PKG_CONFIG_PATH to PREFIX/lib/pkgconfig; repeat each option of the refused \
                 install's own build that names no destination, --enable-asan and --target-arch \
                 where it took them, since a build without them gives an install of another kind; \
                 the destination goes as the positional PREFIX alone";
    let unpatched = handler("g_sigbus_handler d 0 10\nsigbus_fault_sighandler t 0 54\n");
    for refused in [
        String::new(),
        unpatched.clone(),
        std::format!("{pci}{unpatched}"),
        handler("sigbus_range_add t 204 c4\n"),
        handler("sigbus_range_add D 204 c4\n"),
        handler("sigbus_range_add U         \n"),
        handler("sigbus_range_add_all T 204 c4\n"),
        handler("a_sigbus_range_add T 204 c4\n"),
        handler("sigbus_range_remove T 2c8 74\n"),
        handler("T sigbus_range_add 204 c4\n"),
    ] {
        assert_eq!(
            check_sigbus_chain(archive, b"/opt/spdk\n", &refused),
            Err(named.to_string()),
            "{refused}"
        );
    }
    let reason = |prefix: &[u8]| check_sigbus_chain(archive, prefix, &unpatched).unwrap_err();
    assert_eq!(reason(b"/opt/spdk"), named);
    assert_eq!(reason(b"/opt/spdk\n\n"), named);
    let lossy = reason(b"/opt/sp\xffdk\n");
    assert!(
        lossy.contains("the install under /opt/sp\u{fffd}dk lacks ")
            && lossy.contains("another absolute path than /opt/sp\u{fffd}dk, absent"),
        "{lossy}"
    );
}

/// The fixtures use `nm --format=posix` output for `libspdk_nvme.a`.
#[test]
fn an_nvme_archive_that_calls_the_doorbell_buffer_config_sender_is_refused_by_its_patch_and_prefix()
{
    let archive = Path::new("/opt/spdk/lib/libspdk_nvme.a");
    let member =
        |name: &str, records: &str| std::format!("{}[{name}]:\n{records}", archive.display());
    let sender = member(
        "nvme_ctrlr_cmd.o",
        "nvme_ctrlr_cmd_doorbell_buffer_config T 10c0 134\nnvme_allocate_request_null U         \n",
    );
    let caller = |records: &str| member("nvme_ctrlr.o", records);
    let patched = caller("nvme_ctrlr_process_init T 5a10 9f4\nspdk_zmalloc U         \n");
    for admitted in [
        std::format!("{patched}{sender}"),
        std::format!("{sender}{patched}"),
        sender.clone(),
        std::format!(
            "{sender}{}",
            caller("nvme_ctrlr_cmd_doorbell_buffer_config t 0 134\n")
        ),
        std::format!(
            "{sender}{}",
            caller("nvme_ctrlr_cmd_doorbell_buffer_config_done U \n")
        ),
        std::format!(
            "{sender}{}",
            caller("a_nvme_ctrlr_cmd_doorbell_buffer_config U \n")
        ),
        std::format!(
            "{sender}{}",
            caller("U nvme_ctrlr_cmd_doorbell_buffer_config\n")
        ),
    ] {
        assert_eq!(
            check_doorbell_request(archive, b"/opt/spdk\n", &admitted),
            Ok(()),
            "{admitted}"
        );
    }
    let named = "/opt/spdk/lib/libspdk_nvme.a calls nvme_ctrlr_cmd_doorbell_buffer_config, so the \
                 install under /opt/spdk lacks \
                 crates/spdk-sys/native/patches/0006-nvme-ask-for-no-doorbell-buffers.patch and \
                 its attach gives a controller that offers Doorbell Buffer Config two pages that a \
                 disconnect or a detach frees while the controller is enabled; \
                 build the install again from this checkout with crates/spdk-sys/native/install.sh \
                 build PREFIX, where PREFIX is another absolute path than /opt/spdk, absent or an \
                 empty directory, since the script overwrites no prefix that is not empty, and set \
                 SPDK_PKG_CONFIG_PATH to PREFIX/lib/pkgconfig; repeat each option of the refused \
                 install's own build that names no destination, --enable-asan and --target-arch \
                 where it took them, since a build without them gives an install of another kind; \
                 the destination goes as the positional PREFIX alone";
    let unpatched = caller(
        "nvme_ctrlr_cmd_doorbell_buffer_config U         \n\
         nvme_ctrlr_set_doorbell_buffer_config_done t 1300 c0\n",
    );
    for refused in [
        std::format!("{sender}{unpatched}"),
        std::format!("{unpatched}{sender}"),
        std::format!("{patched}{sender}{unpatched}"),
        unpatched.clone(),
    ] {
        assert_eq!(
            check_doorbell_request(archive, b"/opt/spdk\n", &refused),
            Err(named.to_string()),
            "{refused}"
        );
    }
    let merged = member(
        "nvme.o",
        "nvme_ctrlr_cmd_doorbell_buffer_config T 10c0 134\n\
         nvme_ctrlr_set_doorbell_buffer_config_done t 1300 c0\n",
    );
    let callback = named.replacen(
        "calls nvme_ctrlr_cmd_doorbell_buffer_config",
        "defines nvme_ctrlr_set_doorbell_buffer_config_done",
        1,
    );
    assert_eq!(
        check_doorbell_request(archive, b"/opt/spdk\n", &merged),
        Err(callback),
        "{merged}"
    );
    let undefined = "/opt/spdk/lib/libspdk_nvme.a defines no nvme_ctrlr_cmd_doorbell_buffer_config";
    for refused in [
        String::new(),
        patched.clone(),
        caller("nvme_ctrlr_cmd_doorbell_buffer_config t 10c0 134\n"),
        caller("nvme_ctrlr_cmd_doorbell_buffer_config_all T 10c0 134\n"),
        caller("T nvme_ctrlr_cmd_doorbell_buffer_config 10c0 134\n"),
    ] {
        assert_eq!(
            check_doorbell_request(archive, b"/opt/spdk\n", &refused),
            Err(undefined.to_string()),
            "{refused}"
        );
    }
    let listing = std::format!("{sender}{unpatched}");
    let reason = |prefix: &[u8]| check_doorbell_request(archive, prefix, &listing).unwrap_err();
    assert_eq!(reason(b"/opt/spdk"), named);
    assert_eq!(reason(b"/opt/spdk\n\n"), named);
    let lossy = reason(b"/opt/sp\xffdk\n");
    assert!(
        lossy.contains("the install under /opt/sp\u{fffd}dk lacks ")
            && lossy.contains("another absolute path than /opt/sp\u{fffd}dk, absent"),
        "{lossy}"
    );
}

#[test]
fn an_nvme_archive_that_defines_no_kept_controller_count_is_refused_by_its_patch_and_prefix() {
    let archive = Path::new("/opt/spdk/lib/libspdk_nvme.a");
    let member =
        |name: &str, records: &str| std::format!("{}[{name}]:\n{records}", archive.display());
    let controller = |records: &str| member("nvme_ctrlr.o", records);
    let patched = controller(
        "g_nvme_kept_ctrlrs b 0 8\nspdk_nvme_kept_ctrlr_count T 3aa8 10\n\
         nvme_ctrlr_destruct_poll_async T 3b00 1a4\n",
    );
    let other = member("nvme.o", "spdk_nvme_connect T 1f00 14c\n");
    for admitted in [
        std::format!("{other}{patched}"),
        std::format!("{patched}{other}"),
        patched.clone(),
    ] {
        assert_eq!(
            check_kept_controllers(archive, b"/opt/spdk\n", &admitted),
            Ok(()),
            "{admitted}"
        );
    }
    let named = "/opt/spdk/lib/libspdk_nvme.a defines no spdk_nvme_kept_ctrlr_count, so the install \
                 under /opt/spdk lacks \
                 crates/spdk-sys/native/patches/0007-nvme-keep-what-a-controller-holds.patch and a \
                 connect that fails frees its admin queue rings while the controller is enabled; \
                 build the install again from this checkout with crates/spdk-sys/native/install.sh \
                 build PREFIX, where PREFIX is another absolute path than /opt/spdk, absent or an \
                 empty directory, since the script overwrites no prefix that is not empty, and set \
                 SPDK_PKG_CONFIG_PATH to PREFIX/lib/pkgconfig; repeat each option of the refused \
                 install's own build that names no destination, --enable-asan and --target-arch \
                 where it took them, since a build without them gives an install of another kind; \
                 the destination goes as the positional PREFIX alone";
    let unpatched = controller("nvme_ctrlr_destruct_poll_async T 3a40 138\n");
    for refused in [
        String::new(),
        unpatched.clone(),
        std::format!("{other}{unpatched}"),
        controller("spdk_nvme_kept_ctrlr_count t 3aa8 10\n"),
        controller("spdk_nvme_kept_ctrlr_count D 3aa8 10\n"),
        controller("spdk_nvme_kept_ctrlr_count U         \n"),
        controller("spdk_nvme_kept_ctrlr_count_all T 3aa8 10\n"),
        controller("a_spdk_nvme_kept_ctrlr_count T 3aa8 10\n"),
        controller("g_nvme_kept_ctrlrs b 0 8\n"),
        controller("T spdk_nvme_kept_ctrlr_count 3aa8 10\n"),
    ] {
        assert_eq!(
            check_kept_controllers(archive, b"/opt/spdk\n", &refused),
            Err(named.to_string()),
            "{refused}"
        );
    }
    let reason = |prefix: &[u8]| check_kept_controllers(archive, prefix, &unpatched).unwrap_err();
    assert_eq!(reason(b"/opt/spdk"), named);
    assert_eq!(reason(b"/opt/spdk\n\n"), named);
    let lossy = reason(b"/opt/sp\xffdk\n");
    assert!(
        lossy.contains("the install under /opt/sp\u{fffd}dk lacks ")
            && lossy.contains("another absolute path than /opt/sp\u{fffd}dk, absent"),
        "{lossy}"
    );
}

/// The reaping poll's check reads the symbol the twelfth patch defines, names that patch and says what an install
/// without it lacks. The listings are written by hand in the `nm --format=posix` form.
#[test]
fn an_nvme_archive_that_defines_no_reaping_poll_is_refused_by_its_patch_and_prefix() {
    let archive = Path::new("/opt/spdk/lib/libspdk_nvme.a");
    let member =
        |name: &str, records: &str| std::format!("{}[{name}]:\n{records}", archive.display());
    let qpair = |records: &str| member("nvme_qpair.o", records);
    let patched = qpair(
        "spdk_nvme_qpair_process_completions T 1ae0 1b8\n\
         spdk_nvme_qpair_reap_completions T 2000 44\n",
    );
    let other = member("nvme.o", "spdk_nvme_connect T 1f00 14c\n");
    for admitted in [
        std::format!("{other}{patched}"),
        std::format!("{patched}{other}"),
        patched.clone(),
    ] {
        assert_eq!(
            check_reap_completions(archive, b"/opt/spdk\n", &admitted),
            Ok(()),
            "{admitted}"
        );
    }
    let named = "/opt/spdk/lib/libspdk_nvme.a defines no spdk_nvme_qpair_reap_completions, so the \
                 install under /opt/spdk lacks \
                 crates/spdk-sys/native/patches/0012-nvme-reap-completions-with-no-submission-doorbell.patch \
                 and the completion poll that leaves delayed submissions unrung; \
                 build the install again from this checkout with crates/spdk-sys/native/install.sh \
                 build PREFIX, where PREFIX is another absolute path than /opt/spdk, absent or an \
                 empty directory, since the script overwrites no prefix that is not empty, and set \
                 SPDK_PKG_CONFIG_PATH to PREFIX/lib/pkgconfig; repeat each option of the refused \
                 install's own build that names no destination, --enable-asan and --target-arch \
                 where it took them, since a build without them gives an install of another kind; \
                 the destination goes as the positional PREFIX alone";
    let unpatched = qpair("spdk_nvme_qpair_process_completions T 1ae0 1b8\n");
    for refused in [
        String::new(),
        unpatched.clone(),
        std::format!("{other}{unpatched}"),
        qpair("spdk_nvme_qpair_reap_completions t 2000 44\n"),
        qpair("spdk_nvme_qpair_reap_completions U         \n"),
        qpair("spdk_nvme_qpair_reap_completions_all T 2000 44\n"),
        qpair("a_spdk_nvme_qpair_reap_completions T 2000 44\n"),
    ] {
        assert_eq!(
            check_reap_completions(archive, b"/opt/spdk\n", &refused),
            Err(named.to_string()),
            "{refused}"
        );
    }
}

fn disassembled(function: &str, test: &[&str]) -> String {
    let mut body =
        std::format!("0000000000000000 <{function}>:\n   0:\tldr\tx19, [x0, x1, lsl #3]\n");
    for (at, instruction) in test.iter().enumerate() {
        body.push_str(&std::format!("{:4x}:\t{instruction}\n", 4 + 4 * at));
    }
    body.push_str("  40:\tret\n\n");
    body
}

/// The fixtures use `objdump --disassemble --no-show-raw-insn` instruction lines for AArch64
/// and, in AT&T syntax, for x86-64.
#[test]
fn an_ena_archive_whose_queue_release_holds_no_branch_on_a_64_bit_zero_test_is_refused() {
    let archive = Path::new("/opt/spdk/lib/librte_net_ena.a");
    let (rx, tx) = ("ena_rx_queue_release", "ena_tx_queue_release");
    let header = "\nena_ethdev.c.o:     file format elf64-littleaarch64\n\n\n\
                  Disassembly of section .text:\n\n";
    let guards: [&[&str]; 7] = [
        &["cbz\tx19, 74 <ena_tx_queue_release+0x74>"],
        &["cbnz\tx0, 20 <ena_rx_queue_release+0x20>"],
        &[
            "cmp\tx0, #0x0",
            "b.ne\t40 <ena_rx_queue_release+0x40>  // b.any",
        ],
        &[
            "cmp\tx0, #0x0",
            "b.eq\t40 <ena_rx_queue_release+0x40>  // b.none",
        ],
        &["test   %rbx,%rbx", "je     7e <ena_rx_queue_release+0x7e>"],
        &["cmp    $0x0,%rax", "jne    37 <ena_rx_queue_release+0x37>"],
        &[
            "cmpq   $0x0,-0x18(%rbp)",
            "jne    37 <ena_rx_queue_release+0x37>",
        ],
    ];
    let unguarded: [&[&str]; 13] = [
        &["ldr\tx0, [x19, #216]", "bl\t0 <rte_free>"],
        &["cbz\tw19, 74 <ena_tx_queue_release+0x74>"],
        &["cbnz\tw0, 20 <ena_rx_queue_release+0x20>"],
        &[
            "cmp\tw0, #0x0",
            "b.ne\t40 <ena_rx_queue_release+0x40>  // b.any",
        ],
        &[
            "cmp\tx0, #0x1",
            "b.ne\t40 <ena_rx_queue_release+0x40>  // b.any",
        ],
        &["cmp\tx0, #0x0", "cset\tw0, eq  // eq = none"],
        &["test   %ebx,%ebx", "je     7e <ena_rx_queue_release+0x7e>"],
        &["test   %rbx,%rax", "je     7e <ena_rx_queue_release+0x7e>"],
        &["test   %rbx,%rbx", "mov    0x28(%rbx),%rdi"],
        &["cmp    $0x1,%rax", "jne    37 <ena_rx_queue_release+0x37>"],
        &["cmp    $0x0,%eax", "jne    37 <ena_rx_queue_release+0x37>"],
        &[
            "cmpq   $0x1,-0x18(%rbp)",
            "jne    37 <ena_rx_queue_release+0x37>",
        ],
        &["cmpq   $0x0,-0x18(%rbp)", "mov    0x28(%rbx),%rdi"],
    ];
    let both = |first: (&str, &[&str]), second: (&str, &[&str])| {
        std::format!(
            "{header}{}{}",
            disassembled(first.0, first.1),
            disassembled(second.0, second.1)
        )
    };
    for guard in guards {
        let listing = both((tx, guard), (rx, guard));
        assert_eq!(
            check_ena_queue_release(archive, &listing),
            Ok(()),
            "{listing}"
        );
    }
    let refusal = |function: &str| {
        std::format!(
            "/opt/spdk/lib/librte_net_ena.a's {function} holds no branch on a 64-bit zero test, \
             the null test of a queue slot that 0002-ena-skip-null-queue-release.patch adds, so \
             the close of a port that holds a null slot reads through a null pointer; \
             build the install again from this checkout with crates/spdk-sys/native/install.sh \
             build PREFIX, where PREFIX is another absolute path than the prefix of the refused \
             install, absent or an empty directory, since the script overwrites no prefix that is \
             not empty, and set SPDK_PKG_CONFIG_PATH to PREFIX/lib/pkgconfig; repeat each option \
             of the refused install's own build that names no destination, --enable-asan and \
             --target-arch where it took them, since a build without them gives an install of \
             another kind; the destination goes as the positional PREFIX alone"
        )
    };
    for plain in unguarded {
        for (function, listing) in [
            (rx, both((tx, guards[0]), (rx, plain))),
            (tx, both((tx, plain), (rx, guards[0]))),
            (rx, both((rx, plain), (tx, plain))),
        ] {
            assert_eq!(
                check_ena_queue_release(archive, &listing),
                Err(refusal(function)),
                "{listing}"
            );
        }
    }
    // `check_ena_queue_release` requires each matching function body to contain its own guard,
    // even when the listing repeats the function or `ena_queue_start` contains a guard.
    let other = disassembled("ena_queue_start", guards[0]);
    let split = std::format!(
        "{other}{}{}",
        both((rx, guards[0]), (tx, guards[0])),
        disassembled(tx, unguarded[0])
    );
    assert_eq!(check_ena_queue_release(archive, &split), Err(refusal(tx)));
    for (function, defined) in [(rx, tx), (tx, rx)] {
        let listing = std::format!("{header}{other}{}", disassembled(defined, guards[0]));
        assert_eq!(
            check_ena_queue_release(archive, &listing),
            Err(std::format!(
                "/opt/spdk/lib/librte_net_ena.a defines no {function}"
            ))
        );
    }
    let suffixed = both(("eth_ena_rx_queue_release", guards[0]), (tx, guards[0]));
    assert_eq!(
        check_ena_queue_release(archive, &suffixed),
        Err(std::format!(
            "/opt/spdk/lib/librte_net_ena.a defines no {rx}"
        ))
    );
}

/// The fixtures model AArch64 disassembly and AT&T x86-64 disassembly. A body of
/// `ena_copy_customer_metrics`, or of a dot-suffixed part of it, that moves -22 as a 32-bit
/// immediate passes the check.
#[test]
fn an_ena_archive_whose_metrics_copy_returns_no_einval_is_refused_by_its_patch_and_prefix() {
    let archive = Path::new("/opt/spdk/lib/librte_net_ena.a");
    let copy = "ena_copy_customer_metrics";
    let failed_command = "mov\tw20, #0xfffffffb            \t// #-5";
    let moves = [
        "mov\tw20, #0xffffffea            \t// #-22",
        "mov\tw0, #0xffffffea",
        "mov    $0xffffffea,%eax",
        "mov    $0xffffffea,%r12d",
        "movl   $0xffffffea,-0x4(%rbp)",
    ];
    let by_id = disassembled(
        "ena_xstats_get_by_id",
        &["bl\t4510 <ena_copy_customer_metrics>"],
    );
    for held in moves {
        for label in [
            copy,
            "ena_copy_customer_metrics.cold",
            "ena_copy_customer_metrics.part.0",
        ] {
            let listing = std::format!("{by_id}{}", disassembled(label, &[failed_command, held]));
            assert_eq!(
                check_ena_metrics_result(archive, b"/opt/spdk\n", &listing),
                Ok(()),
                "{listing}"
            );
        }
        let split = std::format!(
            "{}{}",
            disassembled(copy, &["cmp\tx2, #0x6"]),
            disassembled("ena_copy_customer_metrics.cold", &[held])
        );
        assert_eq!(
            check_ena_metrics_result(archive, b"/opt/spdk\n", &split),
            Ok(()),
            "{split}"
        );
    }
    let named = "/opt/spdk/lib/librte_net_ena.a's ena_copy_customer_metrics moves no -22 into a \
                 32-bit register, the -EINVAL that 0004-ena-report-failed-metrics-copy.patch \
                 returns for a count of metrics that is not the capability's, so the install \
                 under /opt/spdk lacks \
                 crates/spdk-sys/native/patches/0004-ena-report-failed-metrics-copy.patch and a \
                 read of a metric by its ID behind a failed copy counts bytes of the stack as the \
                 metric; \
                 build the install again from this checkout with crates/spdk-sys/native/install.sh \
                 build PREFIX, where PREFIX is another absolute path than /opt/spdk, absent or an \
                 empty directory, since the script overwrites no prefix that is not empty, and set \
                 SPDK_PKG_CONFIG_PATH to PREFIX/lib/pkgconfig; repeat each option of the refused \
                 install's own build that names no destination, --enable-asan and --target-arch \
                 where it took them, since a build without them gives an install of another kind; \
                 the destination goes as the positional PREFIX alone";
    let unpatched = disassembled(copy, &[failed_command]);
    let elsewhere = |function: &str| disassembled(function, &[moves[0]]);
    for refused in [
        unpatched.clone(),
        std::format!(
            "{}{unpatched}{}",
            elsewhere("ena_com_get_customer_metrics"),
            elsewhere("ena_xstats_get_by_id")
        ),
        std::format!(
            "{unpatched}{}",
            elsewhere("ena_copy_customer_metrics_legacy")
        ),
        disassembled(copy, &["mov\tw20, #0xffffffeb            \t// #-21"]),
        disassembled(copy, &["mov\tw20, #0x16"]),
        disassembled(copy, &["mov\tx20, #0xffffffffffffffea    \t// #-22"]),
        disassembled(copy, &["cmn\tw0, #0x16"]),
        disassembled(copy, &["mov\tw20, w0"]),
        disassembled(copy, &["mov    $0xffffffeb,%eax"]),
        disassembled(copy, &["mov    $0x16,%eax"]),
        disassembled(copy, &["cmp    $0xffffffea,%eax"]),
        disassembled(copy, &["mov    %eax,%ebx"]),
    ] {
        assert_eq!(
            check_ena_metrics_result(archive, b"/opt/spdk\n", &refused),
            Err(named.to_string()),
            "{refused}"
        );
    }
    for absent in [
        String::new(),
        by_id.clone(),
        elsewhere("ena_copy_customer_metrics_legacy"),
        elsewhere("eth_ena_copy_customer_metrics"),
    ] {
        assert_eq!(
            check_ena_metrics_result(archive, b"/opt/spdk\n", &absent),
            Err(std::format!(
                "/opt/spdk/lib/librte_net_ena.a defines no {copy}"
            )),
            "{absent}"
        );
    }
    let reason = |prefix: &[u8]| check_ena_metrics_result(archive, prefix, &unpatched).unwrap_err();
    assert_eq!(reason(b"/opt/spdk"), named);
    assert_eq!(reason(b"/opt/spdk\n\n"), named);
    let lossy = reason(b"/opt/sp\xffdk\n");
    assert!(
        lossy.contains("the install under /opt/sp\u{fffd}dk lacks ")
            && lossy.contains("another absolute path than /opt/sp\u{fffd}dk, absent"),
        "{lossy}"
    );
}

#[test]
fn an_archive_that_opens_with_another_magic_than_ar_s_is_refused_by_its_path() {
    let archive = Path::new("/opt/spdk/lib/librte_eal.a");
    assert_eq!(check_archive_members(archive, b"!<arch>\n"), Ok(()));
    for opening in [
        b"!<thin>\n".as_slice(),
        b"\x7fELF\x02\x01\x01\0",
        b"!<arch>",
    ] {
        let refused = check_archive_members(archive, opening).unwrap_err();
        let named = std::format!(
            "/opt/spdk/lib/librte_eal.a opens with {:?}, not the `!<arch>` magic",
            String::from_utf8_lossy(opening)
        );
        assert!(refused.starts_with(&named), "{refused}");
    }
}

/// The words of the eight queries for an install under `/opt/spdk`, in the order of
/// `answer::BUILD`, as the reader gives them. The last answer names a second search path, which
/// the one ahead of it does not.
fn asked() -> [Result<Vec<String>, String>; 8] {
    [
        "/opt/spdk/lib",
        "/opt/spdk/include",
        "/opt/spdk",
        "-I/opt/spdk/include -include rte_config.h -mcpu=neoverse-v2",
        "-L/opt/spdk/lib -lspdk_nvme",
        "-L/opt/spdk/lib -l:librte_eal.a",
        "-L/opt/spdk/lib",
        "-L/opt/spdk/lib -L/opt/spdk/lib64",
    ]
    .map(|answer| Ok(words(answer)))
}

/// The build keeps the one word of the library directory, of the include root and of the prefix,
/// and the words of the flags, of both libraries and of each module's search paths in that
/// module's place. Where the reader refused one query the build reports that refusal, and where
/// it refused two, for each pair, the refusal of the earlier in the order. The module link check
/// takes the plain answers, and refuses by the second module a pair of search paths of which the
/// second names another directory alone.
#[test]
fn the_build_keeps_the_words_of_each_answer_and_reports_the_first_query_that_was_refused() {
    let plain = answers(asked()).unwrap();
    let kept = Answers {
        libdir: "/opt/spdk/lib".to_string(),
        includedir: "/opt/spdk/include".to_string(),
        prefix: "/opt/spdk".to_string(),
        cflags: words("-I/opt/spdk/include -include rte_config.h -mcpu=neoverse-v2"),
        spdk_libs: words("-L/opt/spdk/lib -lspdk_nvme"),
        dpdk_libs: words("-L/opt/spdk/lib -l:librte_eal.a"),
        module_dirs: [
            words("-L/opt/spdk/lib"),
            words("-L/opt/spdk/lib -L/opt/spdk/lib64"),
        ],
    };
    assert_eq!(plain, kept);
    assert_eq!(
        modules_link_from(Path::new(&plain.libdir), &plain.module_dirs),
        Ok(())
    );
    let elsewhere = [
        words("-L/opt/spdk/lib"),
        words("-L/opt/spdk/lib64 -lspdk_env_dpdk"),
    ];
    assert_eq!(
        modules_link_from(Path::new(&plain.libdir), &elsewhere),
        Err("spdk_env_dpdk does not link from libdpdk's libdir /opt/spdk/lib".to_string())
    );
    for first in 0..8 {
        for second in first..8 {
            let mut given = asked();
            given[first] = Err(std::format!("query {first} refused"));
            given[second] = Err(std::format!("query {second} refused"));
            assert_eq!(answers(given), Err(std::format!("query {first} refused")));
        }
    }
}
