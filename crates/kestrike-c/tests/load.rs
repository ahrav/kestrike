//! The library that ships loads from a C program and holds the native layer.
//!
//! The cases take the library from [`shipped::library`], the release build
//! of this crate alone. The load case compiles `load/probe.c` twice with the
//! host's `cc`, as C11 with warnings as errors and a run path to the
//! library's directory: once linked against the library, which the loader
//! then maps at program start, and once with no library named, which loads
//! it through `dlopen`. It then reads the library's dynamic section through
//! `readelf -d`, its soname among the entries, and its symbol table through
//! `nm`. The name's case holds the library's own name ahead of any copy:
//! a build's message that names its file otherwise, and an object that
//! records another name or none, are refused. The control case plants a
//! defect for the constructors' check, for the dynamic section's check, for
//! the soname's reading, for
//! the probe's count of its map and for the helper's reading of Cargo's
//! artifact messages, and shows that each then fails.
//!
//! The cases run where the cache crate links the native layer, on 64-bit
//! Linux, and need the native install, `cc`, `readelf` and `nm`. They have no
//! skip: a host without one of these fails them.
#![cfg(all(target_os = "linux", target_pointer_width = "64"))]

mod shipped;

use std::path::{Path, PathBuf};
use std::process::Command;

use shipped::output;

/// What a probe prints where it loaded the library, read the interface's
/// generation from the version call and found no shared SPDK or DPDK library
/// in its map.
const LOADED: &str = "version 6\nmapped 0\n";

/// The opening of a shared SPDK or DPDK library's file name.
const SHARED_NATIVE: [&str; 2] = ["librte_", "libspdk_"];

/// The manifest of the crate in the messages of [`message`].
const MANIFEST: &str = "/t/crates/kestrike-c/Cargo.toml";

/// The line Cargo prints as JSON for the crate's shared library, with
/// `files` as the elements of its list of files, each as JSON writes it.
fn message(files: &str) -> String {
    format!(
        "{{\"reason\":\"compiler-artifact\",\"package_id\":\"path+file:///t/crates/kestrike-c#0.1.0\",\
         \"manifest_path\":\"{MANIFEST}\",\
         \"target\":{{\"kind\":[\"cdylib\"],\"crate_types\":[\"cdylib\"],\"name\":\"kestrike_c\",\
         \"src_path\":\"/t/crates/kestrike-c/src/lib.rs\",\"test\":false}},\"features\":[],\
         \"filenames\":[{files}],\"executable\":null,\"fresh\":false}}"
    )
}

/// The library's path as the helper reads it from `messages`, for the
/// crate at [`MANIFEST`].
fn named(messages: &str) -> Result<PathBuf, String> {
    shipped::named(messages, Path::new(MANIFEST))
}

/// The constructor that registers the ENA PMD.
const ENA_CONSTRUCTOR: &str = "pciinitfn_net_ena";

/// The constructors behind the four answers of the native layer's registry
/// query: they register the NVMe PCIe transport, the PCI bus, the ENA PMD
/// and the two ring mempool handlers. A link that drops one still succeeds,
/// and the component is then absent at run time.
const CONSTRUCTORS: [&str; 5] = [
    "_spdk_nvme_transport_register_pcie",
    "businitfn_pci",
    ENA_CONSTRUCTOR,
    "mp_hdlr_init_ops_sp_sc",
    "mp_hdlr_init_ops_mp_mc",
];

const CPU_ENTRY: &[&str] = if cfg!(target_arch = "aarch64") {
    &["spdk_sys_cpu_entry"]
} else {
    &[]
};

/// What `tool` prints for `library` under `flags`, in the C locale, whose
/// words the checks of a listing read.
fn listing(tool: &str, flags: &[&str], library: &Path) -> String {
    output(
        Command::new(tool)
            .args(flags)
            .arg(library)
            .env("LC_ALL", "C"),
    )
}

/// Compiles the probe as `name` with `mode`'s words behind the common ones
/// and returns what its run prints, as [`shipped::program`] runs it.
fn probe(library: &Path, name: &str, mode: &[&str]) -> String {
    let mut compile = Command::new("cc");
    compile.args(["-std=c11", "-Wall", "-Wextra", "-Werror"]);
    compile.arg(shipped::crate_dir().join("tests/load/probe.c"));
    shipped::program(library, "load", name, &mut compile, mode)
}

/// The preloaded `getauxval` clears `HWCAP_ATOMICS` from `AT_HWCAP`, so the probe's process reads
/// a capability mask that reports FEAT_LSE as absent.
#[cfg(target_arch = "aarch64")]
fn probe_without_atomics(
    library: &Path,
    name: &str,
    mode: &[&str],
) -> (Option<i32>, String, String) {
    let mut compile = Command::new("cc");
    compile.args(["-std=c11", "-Wall", "-Wextra", "-Werror"]);
    compile.arg(shipped::crate_dir().join("tests/load/probe.c"));
    let (own, binary) = shipped::compiled(library, "load", name, &mut compile, mode);
    let preload = own.join("hwcap.so");
    let hwcap = shipped::crate_dir().join("../spdk-sys/src/cpu_tests/hwcap.c");
    output(
        Command::new("cc")
            .args(["-std=c11", "-Wall", "-Wextra", "-Werror", "-shared"])
            .args(["-fPIC", "-DHIDDEN=HWCAP_ATOMICS"])
            .arg(hwcap)
            .arg("-o")
            .args([preload.as_os_str(), "-ldl".as_ref()]),
    );
    let run = Command::new(&binary)
        .env_clear()
        .env("LD_PRELOAD", &preload)
        .output()
        .expect("the probe starts");
    std::fs::remove_dir_all(&own).expect("the program's directory is removed");
    let [stdout, stderr] =
        [run.stdout, run.stderr].map(|stream| String::from_utf8_lossy(&stream).into_owned());
    (run.status.code(), stdout, stderr)
}

/// The lines of `dynamic`, `readelf -d`'s listing of a shared object, that
/// no library with the native layer inside holds: a text relocation, as an
/// entry or as a flag, and a needed library that is a shared SPDK or DPDK
/// library.
fn foreign_entries(dynamic: &str) -> Vec<&str> {
    let shared = |line: &str| SHARED_NATIVE.iter().any(|name| line.contains(name));
    dynamic
        .lines()
        .filter(|line| line.contains("TEXTREL") || (line.contains("(NEEDED)") && shared(line)))
        .collect()
}

/// The soname that `dynamic`, `readelf -d`'s listing of a shared object,
/// states: the name between the brackets of its `(SONAME)` line, and none
/// where the listing holds no such line. A linker that is given the
/// object's file records this name as the library a program needs, and the
/// file's own path where the object states none.
fn soname(dynamic: &str) -> Option<&str> {
    shipped::entries(dynamic, "(SONAME)").first().copied()
}

/// `constructors` skips the first field of each `nm` line and requires exactly
/// two remaining fields: `t` or `T`, followed by the exact symbol name. It
/// returns `Ok` when `symbols` defines each of [`CONSTRUCTORS`] and
/// [`CPU_ENTRY`] that way, and names the first missing one otherwise.
fn constructors(symbols: &str) -> Result<(), String> {
    let defined = |name: &str| {
        symbols.lines().any(|line| {
            let mut fields = line.split_whitespace().skip(1);
            matches!(fields.next(), Some("t" | "T"))
                && fields.next() == Some(name)
                && fields.next().is_none()
        })
    };
    match CONSTRUCTORS
        .iter()
        .chain(CPU_ENTRY)
        .find(|name| !defined(name))
    {
        None => Ok(()),
        Some(name) => Err(format!("the listing holds no constructor {name}")),
    }
}

/// The cases stand in a module of their own, so the test inventory names
/// them as cases the target must hold.
mod library {
    use std::path::PathBuf;
    use std::process::Command;

    use super::{
        ENA_CONSTRUCTOR, LOADED, MANIFEST, SHARED_NATIVE, constructors, foreign_entries, listing,
        message, named, output, probe, shipped, soname,
    };

    /// The shipped library loads at program start and through `dlopen`,
    /// answers the version call with 6 both times while the process maps no
    /// shared SPDK or DPDK library, holds no text relocation, needs no shared
    /// SPDK or DPDK library, states its own file name as its soname and
    /// defines the five constructors. The check of
    /// a probe's output is one comparison with the closed form, ahead of any
    /// other reading of it.
    #[test]
    fn the_shipped_library_loads_both_ways_answers_its_version_and_holds_every_constructor() {
        let library = shipped::library();
        let linked = probe(library, "probe-linked", &["-lkestrike_c"]);
        assert_eq!(linked, LOADED, "the probe linked against the library");
        let opened = probe(library, "probe-dlopen", &["-DPROBE_DLOPEN", "-ldl"]);
        assert_eq!(opened, LOADED, "the probe that loads through dlopen");
        let dynamic = listing("readelf", &["-d"], library);
        assert!(
            dynamic.contains("(NEEDED)"),
            "readelf listed no needed library, so no dynamic section: {dynamic}"
        );
        assert_eq!(foreign_entries(&dynamic), Vec::<&str>::new());
        let file = library.file_name().and_then(|name| name.to_str());
        assert_eq!(soname(&dynamic), file, "the soname in: {dynamic}");
        assert_eq!(constructors(&listing("nm", &[], library)), Ok(()));
    }

    /// Five checks fail on their planted defects. The symbol listing of the
    /// shipped library passes the constructors' check, and the same listing
    /// with the ENA constructor's line taken out fails it by that name, also
    /// where a line holds the name with a word behind it. A dynamic section
    /// with a text relocation, as an entry and as a flag, and a needed
    /// shared library of each kind, DPDK and SPDK, gives those four lines as
    /// foreign and leaves out its needed C library. A dynamic section with no
    /// soname gives none, and one whose soname is another name gives that
    /// name. A probe whose own file
    /// name opens with either library prefix finds that name in its map and
    /// prints a count other than 0 behind the version call's answer. The
    /// helper's reading of Cargo's artifact messages fails, with the
    /// message, on one that names no file of the library's suffix, on one
    /// that names two, with a space between them or with none, on one whose
    /// list of files does not close, and on a file's name that holds a `\u`
    /// of a surrogate half alone or an escape JSON does not define; and it
    /// takes no file from a message of another reason, of another target or
    /// of another crate's manifest.
    #[test]
    fn control_each_check_fails_on_its_planted_defect() {
        let library = shipped::library();
        let symbols = listing("nm", &[], library);
        assert_eq!(constructors(&symbols), Ok(()));
        let without: String = symbols
            .lines()
            .filter(|line| line.split_whitespace().last() != Some(ENA_CONSTRUCTOR))
            .flat_map(|line| [line, "\n"])
            .collect();
        let refused = Err("the listing holds no constructor pciinitfn_net_ena".to_owned());
        assert_eq!(constructors(&without), refused);
        let trailed = format!("{without}0000000000000000 t {ENA_CONSTRUCTOR} helper\n");
        assert_eq!(constructors(&trailed), refused);

        let foreign = [
            " 0x0000000000000016 (TEXTREL)            0x0",
            " 0x000000000000001e (FLAGS)              TEXTREL BIND_NOW",
            " 0x0000000000000001 (NEEDED)             Shared library: [librte_eal.so.25]",
            " 0x0000000000000001 (NEEDED)             Shared library: [libspdk_nvme.so.15]",
        ];
        let needed = " 0x0000000000000001 (NEEDED)             Shared library: [libc.so.6]";
        let dynamic = [&foreign[..], &[needed]].concat().join("\n");
        assert_eq!(foreign_entries(&dynamic), foreign);
        assert_eq!(soname(&dynamic), None);
        let planted = " 0x000000000000000e (SONAME)             Library soname: [libplanted.so]";
        assert_eq!(
            soname(&format!("{dynamic}\n{planted}")),
            Some("libplanted.so")
        );

        for opening in SHARED_NATIVE {
            let named = probe(library, &format!("{opening}probe"), &["-lkestrike_c"]);
            let mapped = named
                .strip_prefix("version 6\nmapped ")
                .and_then(|count| count.trim_end().parse::<u32>().ok());
            assert!(
                mapped.is_some_and(|count| count > 0),
                "a probe whose file name opens with `{opening}` printed {named:?}"
            );
        }

        let library = "\"/t/release/libkestrike_c.so\"";
        let stated = message(library);
        assert_eq!(
            named(&stated),
            Ok(PathBuf::from("/t/release/libkestrike_c.so"))
        );
        let two = format!("{library},{library}");
        let spaced = format!("{library}, {library}");
        for (defect, files) in [
            ("no file of the suffix", "\"/t/release/libkestrike_c.d\""),
            ("two files of the suffix", two.as_str()),
            ("two files with a space between them", spaced.as_str()),
            ("a surrogate half", r#""/t/\ud83d/libkestrike_c.so""#),
            ("an escape outside JSON's", r#""/t/\x/libkestrike_c.so""#),
        ] {
            let refused = named(&message(files)).expect_err(defect);
            assert!(refused.ends_with(&message(files)), "{defect}: {refused}");
        }
        let open = stated.rsplit_once("],").map_or("", |(open, _)| open);
        let refused = named(open).expect_err("a list of files that does not close");
        assert!(refused.ends_with(library), "{refused}");
        for other in [
            stated.replace("compiler-artifact", "build-finished"),
            stated.replace("\"name\":\"kestrike_c\"", "\"name\":\"kestrike\""),
            stated.replace(MANIFEST, "/t/crates/other/Cargo.toml"),
            format!("{stated}\n{stated}"),
        ] {
            assert!(named(&other).is_err(), "{other}");
        }
    }

    /// A build under a named target triple writes the library below a
    /// directory of the triple's name, and its message names the file
    /// there: the helper takes that path. A helper that composes
    /// `release/libkestrike_c.so` below the build's directory reports such
    /// a build as one that left no library.
    #[test]
    fn a_library_below_a_target_triple_s_directory_is_found_by_the_build_s_message() {
        let file = "/t/aarch64-unknown-linux-gnu/release/libkestrike_c.so";
        let found = named(&message(&format!("\"{file}\"")));
        assert_eq!(found, Ok(PathBuf::from(file)));
    }

    /// The library's own name is held ahead of any copy. A build's message
    /// that names the library's file under another name is refused, and so
    /// is a shared object that records another name than the library's
    /// file name, or none, with what it records; one that records that name
    /// passes. A helper that copies such a file under the library's name
    /// repairs the name a caller was promised, and leaves each program
    /// linked against the copy needing whatever the file records.
    #[test]
    fn a_library_under_another_name_or_recorded_name_is_refused_ahead_of_any_copy() {
        let renamed = message("\"/t/release/librenamed.so\"");
        let refused = named(&renamed).expect_err("a library under another file name");
        let other = "/t/release/librenamed.so, a file of another name than `libkestrike_c.so`,";
        assert!(
            refused.contains(other) && refused.ends_with(&renamed),
            "{refused}"
        );
        let own = shipped::own_dir("load");
        let source = own.join("planted.c");
        std::fs::write(&source, "int planted;\n").expect("the planted object's source");
        let object = |soname: Option<&str>| {
            let object = own.join("planted.so");
            let mut link = Command::new("cc");
            link.args(["-std=c11", "-Wall", "-Wextra", "-Werror"]);
            link.args(["-shared", "-fPIC"]);
            link.args(soname.map(|soname| format!("-Wl,-soname,{soname}")));
            output(link.arg(&source).arg("-o").arg(&object));
            object
        };
        let recorded = |soname| shipped::recorded(&object(soname));
        assert_eq!(recorded(Some(shipped::LIBRARY)), Ok(()));
        for (soname, records) in [
            (
                Some("libolder.so"),
                "records [\"libolder.so\"] as its own name",
            ),
            (None, "records [] as its own name"),
        ] {
            let refused = recorded(soname).expect_err(records);
            assert!(refused.contains(records), "{refused}");
        }
        std::fs::remove_dir_all(&own).expect("the case's directory is removed");
    }

    /// A path that JSON escapes is read as the path it is: a quote, a
    /// backslash, a solidus and a tabulator under their short escapes, a
    /// letter under its `\u` of four digits, and a character outside the
    /// basic plane under the two `\u` of its surrogate pair. A helper that
    /// compares the path with the message as text finds no such library.
    #[test]
    fn a_library_s_path_is_decoded_as_json_writes_it() {
        let written = r#""/t/a \"b\" \\ \/ \t \u00e9 \ud83d\ude00/release/libkestrike_c.so""#;
        let found = named(&message(written));
        let file = "/t/a \"b\" \\ / \t \u{e9} \u{1f600}/release/libkestrike_c.so";
        assert_eq!(found, Ok(PathBuf::from(file)));
    }

    /// The loader runs the library's CPU check when it maps the library, at program start for
    /// the linked probe and inside `dlopen` for the other.
    #[cfg(target_arch = "aarch64")]
    #[test]
    fn a_load_on_a_cpu_without_atomics_ends_the_probe_at_126_with_the_cpu_check_s_line() {
        let library = shipped::library();
        for (name, mode) in [
            ("probe-linked", &["-lkestrike_c"][..]),
            ("probe-dlopen", &["-DPROBE_DLOPEN", "-ldl"]),
        ] {
            let (code, stdout, stderr) = super::probe_without_atomics(library, name, mode);
            let opening = format!(
                "{name}: refused: this host's CPU lacks atomics, which the native install in \
                 this process is compiled for ("
            );
            let core = stderr.strip_prefix(&opening).and_then(|rest| {
                rest.strip_suffix(
                    "); start it on a host whose CPU has them, or start a build made for this \
                     host's CPU\n",
                )
            });
            assert!(
                core.is_some_and(|core| !core.is_empty() && !core.contains([')', '\n'])),
                "{name} printed {stderr:?}"
            );
            assert_eq!((code, stdout.as_str()), (Some(126), ""), "{name}");
        }
    }
}
