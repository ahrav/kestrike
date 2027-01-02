//! Proves the static link plan retains every constructor-registered
//! component: after environment initialization with no devices, the live
//! registries hold the NVMe PCIe transport, the PCI bus, the ENA PMD and the
//! ring mempool handlers. A negative control links the ENA archive without
//! `+whole-archive` and shows the same query then misses the PMD. Both links
//! succeed and the query's answers distinguish them, so the query carries the
//! evidence. The PCI bus is the exception: the query itself reads the bus
//! object, whose archive member also holds the bus constructor, so every
//! binary that links the query retains the bus.

use std::env;
use std::format;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::string::String;
use std::sync::{Barrier, OnceLock};
use std::thread;
use std::vec::Vec;

use crate::{
    RTE_MAX_LCORE, rte_thread_register, rte_thread_unregister, spdk_env_init, spdk_env_opts,
    spdk_env_opts_init, spdk_sys_registry, spdk_sys_registry_query, spdk_sys_rte_lcore_id,
    spdk_sys_rte_library_matches_headers,
};

/// Initializes the environment once for this test process: one core, no
/// hugepages, no PCI devices and no shared-memory identity.
fn environment() {
    static INIT: OnceLock<i32> = OnceLock::new();
    let rc = *INIT.get_or_init(|| {
        let mut opts = spdk_env_opts {
            opts_size: size_of::<spdk_env_opts>(),
            ..Default::default()
        };
        // SAFETY: `opts` is a valid, sized options structure, and the name is a static C string.
        unsafe {
            spdk_env_opts_init(&mut opts);
            opts.name = c"spdk-sys-test".as_ptr();
            opts.no_pci = true;
            opts.no_huge = true;
            opts.mem_size = 64;
            opts.shm_id = -1;
            spdk_env_init(&opts)
        }
    });
    assert_eq!(rc, 0, "environment initialization failed");
}

fn query() -> spdk_sys_registry {
    let mut found = spdk_sys_registry::default();
    // SAFETY: the query only reads the initialized registries and writes `found`.
    unsafe { spdk_sys_registry_query(&mut found) };
    found
}

#[test]
fn every_retained_component_is_registered_after_environment_init() {
    environment();
    let found = query();
    assert!(
        found.nvme_pcie_transport,
        "NVMe PCIe transport missing: {found:?}"
    );
    assert!(found.pci_bus, "PCI bus missing: {found:?}");
    assert!(found.ena_pmd, "ENA PMD missing: {found:?}");
    assert!(
        found.ring_mempool,
        "ring mempool handlers missing: {found:?}"
    );
}

#[test]
fn the_linked_dpdk_reports_the_version_its_headers_declare() {
    // SAFETY: the comparison reads static version strings only.
    assert!(unsafe { spdk_sys_rte_library_matches_headers() });
}

fn registered(both: &Barrier) -> (u32, i32, u32, u32) {
    // SAFETY: the test uses one EAL process and keeps the environment initialized throughout both threads'
    // lifetimes.
    unsafe {
        let ahead = spdk_sys_rte_lcore_id();
        let answer = rte_thread_register();
        let held = spdk_sys_rte_lcore_id();
        both.wait();
        rte_thread_unregister();
        (ahead, answer, held, spdk_sys_rte_lcore_id())
    }
}

/// Before registration and after unregistration, a test worker's lcore ID is `LCORE_ID_ANY` (`u32::MAX`).
#[test]
fn two_threads_that_register_hold_an_lcore_each_until_they_unregister() {
    environment();
    let both = Barrier::new(2);
    let read = thread::scope(|scope| {
        let threads = [(); 2].map(|()| scope.spawn(|| registered(&both)));
        threads.map(|thread| thread.join().unwrap())
    });
    for (ahead, answer, held, behind) in read {
        assert_eq!(
            ahead,
            u32::MAX,
            "a thread the EAL did not start holds no lcore"
        );
        assert_eq!(answer, 0);
        assert!(held < RTE_MAX_LCORE, "{held}");
        assert_eq!(behind, u32::MAX, "the unregistration returns the lcore");
    }
    assert_ne!(read[0].2, read[1].2, "each thread holds its own lcore");
}

#[test]
fn no_shared_spdk_or_dpdk_library_is_mapped() {
    let maps = fs::read_to_string("/proc/self/maps").unwrap();
    let shared: Vec<&str> = maps
        .lines()
        .filter(|line| line.contains("librte_") || line.contains("libspdk_"))
        .collect();
    assert!(
        shared.is_empty(),
        "a second, shared native copy is mapped: {shared:?}"
    );
}

/// glibc's tunable that backs malloc arenas with transparent huge pages.
const HUGE_PAGE_MALLOC: &str = "glibc.malloc.hugetlb=1";

/// Links the probe program with this crate's link plan, linking `plain`
/// (when given) without `+whole-archive`, runs it and returns its registry
/// digits. The probe, `native/probe.c`, initializes the environment as
/// [`environment`] does and prints the registry query's four answers as
/// `0`/`1` digits.
///
/// The rustc that builds this crate links the probe from a `#![no_main]`
/// stub, with the build's target and sanitizer flags, and gives each SPDK
/// and DPDK archive the `+whole-archive` modifier the build script emits, so
/// the probe goes through rustc's native-library handling and default
/// linker. The probe object is the first library, so a
/// linker that resolves archives in command-line order, such as GNU ld, sees
/// its references before the shim archive. The probe links the standard
/// library dynamically, which `-Crpath` lets it find at run time, strips debug
/// information, and runs the linker with huge-page malloc arenas; each of the
/// three shortens a GNU ld link.
fn probe(plain: Option<&str>) -> String {
    let out = Path::new(env!("OUT_DIR"));
    let dir = crate::generators_tests::scratch("probe");
    let binary = dir.join("probe");
    link(out, "probe.o", &binary, plain, &[]);
    let run = Command::new(&binary).output().unwrap();
    assert!(
        run.status.success(),
        "the probe failed: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    fs::remove_dir_all(&dir).unwrap();
    String::from_utf8(run.stdout).unwrap().trim().into()
}

pub(crate) fn link(
    objects: &Path,
    object: &str,
    binary: &Path,
    plain: Option<&str>,
    wrapped: &[&str],
) {
    let out = Path::new(env!("OUT_DIR"));
    let stub = binary.with_file_name("stub.rs");
    fs::write(&stub, "#![no_main]\n").unwrap();
    // The linker inherits the tunable through rustc's environment.
    let tunables = env::var("GLIBC_TUNABLES").map_or_else(
        |_| HUGE_PAGE_MALLOC.into(),
        |t| format!("{t}:{HUGE_PAGE_MALLOC}"),
    );
    let mut rustc = Command::new(env!("SPDK_SYS_RUSTC"));
    // The build script's target and sanitizer flags, so the probe links the
    // configuration the archives were built for.
    rustc.args(env!("SPDK_SYS_PROBE_FLAGS").split('\x1f'));
    rustc
        .env("GLIBC_TUNABLES", tunables)
        .arg(&stub)
        .arg("-o")
        .arg(binary)
        .arg("-Cstrip=debuginfo")
        .args(["-Cprefer-dynamic", "-Crpath"])
        .arg(format!("-Lnative={}", objects.display()))
        .arg(format!("-Lnative={}", out.display()))
        .arg(format!("-Lnative={}", out.join("archives").display()))
        .arg(format!("-lstatic:+verbatim={object}"))
        .args(
            wrapped
                .iter()
                .map(|symbol| format!("-Clink-arg=-Wl,--wrap={symbol}")),
        );
    let plan = fs::read_to_string(out.join("link-plan.txt")).unwrap();
    let searched = env!("SPDK_SYS_INSTALL_PATCHES").is_empty();
    let (words, plain_archives) = planned(&plan, plain, searched);
    rustc.args(words);
    assert_eq!(
        plain_archives,
        usize::from(plain.is_some()),
        "the plain archive is not in the plan"
    );
    let linked = rustc.arg("-lstatic=spdk_sys_shim").status().unwrap();
    assert!(linked.success(), "linking {object} failed");
}

/// The link words that the probe takes from `plan`, the text of `link-plan.txt`, in the plan's
/// order, and how many of the plan's whole archives link without `+whole-archive` because their
/// installed file name is `plain`. `searched` is set where the build handed on no digest of the
/// install: the probe then names each archive's own directory, as the build names it.
fn planned(plan: &str, plain: Option<&str>, searched: bool) -> (Vec<String>, usize) {
    let mut words = Vec::new();
    let mut plain_archives = 0;
    for line in plan.lines() {
        let (kind, value) = line.split_once(' ').unwrap();
        if kind == "system" {
            words.push(format!("-ldylib={value}"));
            continue;
        }
        // A system library's copy links by the link name that the plan holds for it.
        if kind == "copy" {
            words.push(format!("-lstatic={value}"));
            continue;
        }
        // An archive of the plan links by the link name that its line holds ahead of the
        // archive's installed path, and the probe makes no name from the path.
        let (name, path) = value.split_once(' ').unwrap();
        let path = Path::new(path);
        let file = path.file_name().unwrap().to_str().unwrap();
        let modifier = match kind {
            "archive" if plain == Some(file) => {
                plain_archives += 1;
                "static"
            }
            "archive" => "static:+whole-archive",
            "static" => "static",
            _ => panic!("unknown link-plan line {line}"),
        };
        // The probe names the directories that the build names: an archive's own directory only
        // where the build handed on no digest of the install. Their order is the probe's own.
        if searched {
            words.push(format!("-Lnative={}", path.parent().unwrap().display()));
        }
        words.push(format!("-l{modifier}={name}"));
    }
    (words, plain_archives)
}

/// The probe compiler inherits only `PATH`, `HOME`, and `TMPDIR` when set, isolating header
/// lookup from the caller's `CPATH`.
pub(crate) fn compiled_probe(
    dir: &Path,
    stem: &str,
    source: &str,
    flags: &[String],
    wrapped: &[&str],
) -> PathBuf {
    let file = |extension: &str| dir.join(stem).with_extension(extension);
    fs::write(file("c"), source).unwrap();
    let kept = ["PATH", "HOME", "TMPDIR"]
        .into_iter()
        .filter_map(|name| env::var_os(name).map(|value| (name, value)));
    let compiled = Command::new("cc")
        .env_clear()
        .envs(kept)
        .args(["-c", "-fPIC"])
        .args(flags)
        .arg("-o")
        .args([file("o"), file("c")])
        .output()
        .unwrap();
    assert!(
        compiled.status.success(),
        "compiling {stem}.c: {}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let binary = dir.join(stem);
    link(dir, &format!("{stem}.o"), &binary, None, wrapped);
    binary
}

#[test]
fn an_ena_archive_linked_without_whole_archive_fails_the_registry_query() {
    let (whole, plain) = std::thread::scope(|scope| {
        let plain = scope.spawn(|| probe(Some("librte_net_ena.a")));
        (probe(None), plain.join().unwrap())
    });
    assert_eq!(
        whole, "1111",
        "the whole-archive probe must find every component"
    );
    assert_eq!(plain, "1101", "a plain ENA archive must drop the PMD");
}

/// The probe links each copy by the link name that the plan holds, and makes no name from a path.
/// Over a plan of one whole archive, one plain archive, one system library's copy and one system
/// library, whose two archive lines hold link names that their installed paths do not spell: the
/// probe's link words name each archive by its line's name, in the plan's order. With the whole
/// archive's file named as the plain one and no digest handed on, that archive links without
/// `+whole-archive`, still by its line's name, and each archive's own directory is searched. A
/// probe that made an archive's link name from its installed file name names a library that the
/// plan does not hold.
#[test]
fn the_probe_links_each_copy_by_the_name_that_the_plan_holds() {
    let plan = "archive whole_name /install/lib/librte_first.a\n\
        static plain_name /install/lib/libsecond.a\ncopy copied_name\nsystem uuid\n";
    let (words, plain) = planned(plan, None, false);
    assert_eq!(
        words,
        [
            "-lstatic:+whole-archive=whole_name",
            "-lstatic=plain_name",
            "-lstatic=copied_name",
            "-ldylib=uuid"
        ]
    );
    assert_eq!(plain, 0);
    let (words, plain) = planned(plan, Some("librte_first.a"), true);
    assert_eq!(
        words,
        [
            "-Lnative=/install/lib",
            "-lstatic=whole_name",
            "-Lnative=/install/lib",
            "-lstatic=plain_name",
            "-lstatic=copied_name",
            "-ldylib=uuid"
        ]
    );
    assert_eq!(plain, 1);
}
