//! The library that ships loads from a C program and holds the native layer.
//!
//! The cases take the library from [`shipped::library`], the release build
//! of this crate alone, and read it where that build left it, under the
//! lock of the build's directory, which the process holds until it ends.
//! The load case compiles `load/probe.c` twice with the
//! host's `cc`, as C11 with warnings as errors and a run path to the
//! library's directory: once linked against the library, which the loader
//! then maps at program start, and once with no library named, which loads
//! it through `dlopen`. It then reads the library's dynamic section through
//! `readelf -d`, its soname among the entries, and its symbol table through
//! `nm`. The place's case plants a library that loads in its build's
//! directory alone and reads it as the helper hands it out, through the
//! load case's own probes. The lock's cases hold the build's lock
//! exclusive through a build and shared until its holder ends, and a build
//! that another run replaced to a further round. The name's case and the
//! directory's case hold what the helper takes from a build's messages.
//! The control case plants a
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

/// The library that the helper takes from a build into `target` whose
/// message names `file`, a path that JSON writes as it stands.
fn taken(file: &Path, target: &Path) -> Result<PathBuf, String> {
    let message = message(&format!("\"{}\"", file.display()));
    shipped::taken(message.as_bytes(), Path::new(MANIFEST), target)
}

/// Links `text`, a C source, as a shared object at `object`, whose
/// directory it makes, with `words` behind the common ones.
fn planted(object: &Path, text: &str, words: &[&str]) {
    let directory = object.parent().expect("the object has a directory");
    std::fs::create_dir_all(directory).expect("the planted object's directory");
    let source = object.with_extension("c");
    std::fs::write(&source, text).expect("the planted object's source");
    let mut link = Command::new("cc");
    link.args([
        "-std=c11", "-Wall", "-Wextra", "-Werror", "-shared", "-fPIC",
    ]);
    output(link.arg(&source).arg("-o").arg(object).args(words));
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
    use std::cell::Cell;
    use std::fs::{self, File, TryLockError};
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::sync::mpsc;
    use std::time::Duration;

    use super::{
        ENA_CONSTRUCTOR, LOADED, MANIFEST, SHARED_NATIVE, constructors, foreign_entries, listing,
        message, named, planted, probe, shipped, soname, taken,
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
    /// name, also beside a run path that holds the tag's word, which is no
    /// second soname; a line of the tag with no name in brackets counts as
    /// an entry. A probe whose own file
    /// name opens with either library prefix finds that name in its map and
    /// prints a count other than 0 behind the version call's answer. The
    /// helper's reading of Cargo's artifact messages fails, with the
    /// message, on one that names no file of the library's suffix, on one
    /// whose list of files is empty, on one
    /// that names two, with a space between them or with none, on one whose
    /// list of files does not close, and on a file's name that holds a `\u`
    /// of a surrogate half alone, an escape JSON does not define or a
    /// tabulator as itself; it fails on a line that is no JSON, as a bare
    /// word that is no truth value, `null` or number; and it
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
        let path = " 0x000000000000001d (RUNPATH)            Library runpath: [/a (SONAME) /b]";
        let listed = format!("{dynamic}\n{planted}\n{path}");
        assert_eq!(shipped::entries(&listed, "(SONAME)"), ["libplanted.so"]);
        assert_eq!(soname(&listed), Some("libplanted.so"));
        let bare = " 0x000000000000000e (SONAME)             libplanted.so";
        assert_eq!(shipped::entries(bare, "(SONAME)"), [bare]);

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
            ("an empty list of files", ""),
            ("two files of the suffix", two.as_str()),
            ("two files with a space between them", spaced.as_str()),
            ("a surrogate half", r#""/t/\ud83d/libkestrike_c.so""#),
            ("an escape outside JSON's", r#""/t/\x/libkestrike_c.so""#),
            ("a tabulator as itself", "\"/t/a\tb/libkestrike_c.so\""),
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
            stated.replace("\"fresh\":false", "\"fresh\":truX"),
            stated.replace("\"fresh\":false", "\"fresh\":01"),
            format!("{stated}\nbuilt"),
        ] {
            assert!(named(&other).is_err(), "{other}");
        }
        let numbered = stated.replace("\"fresh\":false", "\"fresh\":-1.5e+3");
        assert!(named(&numbered).is_ok(), "{numbered}");
    }

    /// The library's own name is held ahead of any copy, where the helper
    /// takes the library from a build's messages: a message that names the
    /// file under another name is refused, and so is an object in its
    /// build's directory that records another name than its file's, or
    /// none, with what it records. One that records that name is taken,
    /// also where its run path holds the word of the name's tag.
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
        let target = own.join("target");
        let library = target.join("release").join(shipped::LIBRARY);
        let recorded = |words: &[&str]| {
            planted(&library, "int planted;\n", words);
            taken(&library, &target)
        };
        let right = "-Wl,-soname,libkestrike_c.so";
        assert_eq!(recorded(&[right]), Ok(library.clone()));
        let tagged = [right, "-Wl,-rpath,/a (SONAME) [b]"];
        assert_eq!(recorded(&tagged), Ok(library.clone()), "a run path");
        for (soname, records) in [
            (
                &["-Wl,-soname,libolder.so"][..],
                "records [\"libolder.so\"] as its own name",
            ),
            (&[], "records [] as its own name"),
        ] {
            let refused = recorded(soname).expect_err(records);
            assert!(refused.contains(records), "{refused}");
        }
        fs::remove_dir_all(&own).expect("the case's directory is removed");
    }

    /// The file a build names lies inside that build's own directory, or
    /// the helper turns it away. An object of the library's name and
    /// recorded name is taken in `release` below the build's directory and
    /// below one directory of it, a target triple's. It is turned away in
    /// another directory's `release`, as another checkout's build leaves
    /// it; two directories down; behind a `..`; under a path that is not
    /// absolute; and where the build's own name is a link to it. A message
    /// of no file beside an earlier build's library names none, and
    /// messages that are no UTF-8 are not read.
    #[test]
    fn a_library_outside_the_build_s_own_directory_is_turned_away() {
        let own = shipped::own_dir("load");
        let (target, other) = (own.join("target"), own.join("other"));
        let named = ["-Wl,-soname,libkestrike_c.so"];
        let placed = |directory: &Path| {
            let library = directory.join("release").join(shipped::LIBRARY);
            planted(&library, "int planted;\n", &named);
            library
        };
        let flat = placed(&target);
        assert_eq!(taken(&flat, &target), Ok(flat.clone()));
        let triple = placed(&target.join("aarch64-unknown-linux-gnu"));
        assert_eq!(taken(&triple, &target), Ok(triple.clone()));
        let outside = placed(&other);
        let led = target.join("../other/release").join(shipped::LIBRARY);
        let relative = Path::new("release").join(shipped::LIBRARY);
        for (defect, file) in [
            ("another directory's release", &outside),
            ("two directories down", &placed(&target.join("a/b"))),
            ("a path that leads out", &led),
            ("a path that is not absolute", &relative),
        ] {
            let refused = taken(file, &target).expect_err(defect);
            let refusal = "which is no `release/` file of its own directory";
            assert!(refused.contains(refusal), "{defect}: {refused}");
        }
        let empty = shipped::taken(message("").as_bytes(), Path::new(MANIFEST), &target);
        let refused = empty.expect_err("a message of no file beside an earlier build's library");
        assert!(refused.contains("0 files"), "{refused}");
        fs::remove_file(&flat).expect("the library is taken away");
        std::os::unix::fs::symlink(&outside, &flat).expect("a link in the library's place");
        let refused = taken(&flat, &target).expect_err("a link to a library outside");
        assert!(refused.starts_with("the build left no file "), "{refused}");
        let refused = shipped::taken(b"\xff", Path::new(MANIFEST), &target);
        let refused = refused.expect_err("messages that are no UTF-8");
        assert!(
            refused.starts_with("the build printed no UTF-8"),
            "{refused}"
        );
        fs::remove_dir_all(&own).expect("the case's directory is removed");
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

    /// The library is read where its build left it. A planted build
    /// leaves, in its own `release`, a library that finds a second object
    /// by its own directory, so it loads there and nowhere else. The
    /// helper takes it as it takes the shipped library, by the build's
    /// message and under the build's lock; both probes of the load case
    /// load it at the path returned, which is the named one, and the same
    /// file in another directory does not load. A helper that hands out a
    /// copy gives the probes a library that loads nowhere.
    #[test]
    fn a_library_that_loads_in_its_build_s_place_alone_is_read_there() {
        let own = shipped::own_dir("load");
        let (shared, moved) = (own.join("shared"), own.join("moved"));
        let release = shared.join("release");
        let build = || {
            let text = "int beside(void)\n{\n\treturn 6;\n}\n";
            planted(&release.join("libbeside.so"), text, &[]);
            let text = "#include <stdint.h>\n\nint beside(void);\n\nuint32_t kestrike_version(void)\n{\n\treturn (uint32_t)beside();\n}\n";
            let (named, beside) = ("-Wl,-soname,libkestrike_c.so", "-Wl,-rpath,$ORIGIN");
            let directory = release.to_str().expect("the directory's path is text");
            let words = [named, beside, "-L", directory, "-lbeside"];
            planted(&release.join(shipped::LIBRARY), text, &words);
            taken(&release.join(shipped::LIBRARY), &shared)
        };
        let held = shipped::held(&shared, build, File::lock_shared);
        let (library, _lock) = held.expect("the planted build's library");
        let modes = [
            ("probe-linked", &["-lkestrike_c"][..]),
            ("probe-dlopen", &["-DPROBE_DLOPEN", "-ldl"]),
        ];
        for (name, mode) in modes {
            assert_eq!(probe(&library, name, mode), LOADED, "{name} in place");
        }
        assert_eq!(library, release.join(shipped::LIBRARY), "the named path");
        fs::create_dir(&moved).expect("another directory");
        let copy = moved.join(shipped::LIBRARY);
        fs::copy(&library, &copy).expect("the library is copied");
        let (name, mode) = modes[1];
        let mut compile = Command::new("cc");
        compile.args(["-std=c11", "-Wall", "-Wextra", "-Werror"]);
        compile.arg(shipped::crate_dir().join("tests/load/probe.c"));
        let (_, binary) = shipped::compiled(&copy, "load", name, &mut compile, mode);
        let refused = shipped::read(Command::new(&binary).env_clear());
        let refused = refused.expect_err("the moved library loads");
        assert!(refused.contains("libbeside.so"), "{refused}");
        let built = binary.parent().expect("the probe's directory");
        fs::remove_dir_all(built).expect("the probe's directory is removed");
        fs::remove_dir_all(&own).expect("the case's directory is removed");
    }

    /// Whether the lock of `shared` is held against a second handle that
    /// asks for it, exclusive or shared, by the one refusal that says so.
    fn barred(shared: &Path, exclusive: bool) -> bool {
        let second = File::open(shared.join(shipped::LOCK)).expect("the lock's file");
        let asked = match exclusive {
            true => second.try_lock(),
            false => second.try_lock_shared(),
        };
        matches!(asked, Err(TryLockError::WouldBlock))
    }

    /// The build's lock is exclusive through the build and shared from
    /// there until its holder ends. A second handle is refused the shared
    /// lock from inside a build; behind the call it gets that one and is
    /// refused the exclusive one, and the path returned is the one the
    /// build named. A second builder says that it reached the lock and
    /// found it held, ahead of its wait; its build does not begin while
    /// the first holder reads its own bytes, and it ends with its own once
    /// that holder is dropped. A build that fails is the call's error.
    #[test]
    fn the_build_s_lock_is_exclusive_through_the_build_and_shared_until_its_holder_ends() {
        let own = shipped::own_dir("load");
        let (shared, built) = (&own.join("shared"), &own.join("built"));
        let build = |bytes: &str| {
            let exclusive = barred(shared, false);
            fs::write(built, bytes).expect("the build's file is written");
            let built = exclusive.then(|| built.clone());
            built.ok_or("a second handle shares the lock inside the build".to_owned())
        };
        let failed = shipped::held(shared, || Err("no build".to_owned()), File::lock_shared);
        assert_eq!(failed.err().as_deref(), Some("no build"));
        let first = shipped::held(shared, || build("the first build"), File::lock_shared);
        let (library, holder) = first.expect("the first builder's library");
        assert_eq!(&library, built, "the path the build named");
        assert_eq!(
            (barred(shared, false), barred(shared, true)),
            (false, true),
            "behind the build, the lock against a shared handle and against an exclusive one"
        );
        let (reached, reaches) = mpsc::channel();
        let (began, begins) = mpsc::channel();
        let (first, second) = std::thread::scope(|builders| {
            let second = builders.spawn(move || {
                let contended = barred(shared, true);
                reached.send(contended).expect("the first builder listens");
                let building = || {
                    began.send(()).expect("the first builder listens");
                    build("the second build")
                };
                let (library, _holder) = shipped::held(shared, building, File::lock_shared)?;
                fs::read_to_string(library).map_err(|error| error.to_string())
            });
            let contended = reaches.recv_timeout(Duration::from_secs(10));
            let begun = begins.recv_timeout(Duration::from_millis(200));
            let read = fs::read_to_string(built).ok();
            drop(holder);
            let first = (contended, begun.is_ok(), read);
            (first, second.join().expect("the second builder"))
        });
        assert_eq!(
            first,
            (Ok(true), false, Some("the first build".to_owned())),
            "whether the second builder found the lock held, whether its build began under the first holder, and what that holder read"
        );
        assert_eq!(second.as_deref(), Ok("the second build"));
        fs::remove_dir_all(&own).expect("the case's directory is removed");
    }

    /// The change from the exclusive lock to the shared one is not one
    /// act. Where it lets the lock go and another run's build replaces the
    /// file ahead of the shared lock, the helper builds again and holds
    /// its second build's file; where that happens at each change, it
    /// builds the fixed number of times and fails with a sentence that
    /// says so. A helper that reads on reads the other run's file.
    #[test]
    fn a_build_that_another_run_replaces_ahead_of_the_shared_lock_is_built_again() {
        let own = shipped::own_dir("load");
        let (shared, built) = (&own.join("shared"), &own.join("built"));
        let (builds, others) = (&Cell::new(0), &Cell::new(0));
        let build = || {
            builds.set(builds.get() + 1);
            let bytes = format!("build {}", builds.get());
            fs::write(built, bytes).expect("the build's file is written");
            Ok(built.clone())
        };
        let between = |times: usize| {
            move |lock: &File| {
                lock.unlock()?;
                if others.get() < times {
                    others.set(others.get() + 1);
                    fs::write(built, format!("another run's build {}", others.get()))?;
                }
                lock.lock_shared()
            }
        };
        let held = shipped::held(shared, build, between(1));
        let (library, holder) = held.expect("the second round's library");
        let read = fs::read_to_string(&library).ok();
        assert_eq!((builds.get(), read.as_deref()), (2, Some("build 2")));
        drop(holder);
        let (built_once, came_once) = (builds.replace(0), others.replace(0));
        assert_eq!((built_once, came_once), (2, 1));
        let refused = shipped::held(shared, build, between(usize::MAX));
        let refused = refused.expect_err("a build replaced at each change");
        let sentence =
            "another run's build replaced the library between this run's build and its shared lock";
        assert!(refused.contains(sentence), "{refused}");
        assert_eq!(
            (builds.get(), others.get()),
            (shipped::ROUNDS, shipped::ROUNDS)
        );
        fs::remove_dir_all(&own).expect("the case's directory is removed");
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
