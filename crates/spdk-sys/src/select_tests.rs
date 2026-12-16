use std::path::{Path, PathBuf};
use std::process::Command;
use std::string::{String, ToString};
use std::vec::Vec;

use crate::select::{
    INCLUDE_ROOT, Install, bindings_only, digest_words, flags_line, include_root, matching,
    normalized, prefixes, recorded, recorded_sanitizer, sanitizer,
};

const X86: &str = "x86_64-unknown-linux-gnu";
const NATIVE: &str = "x86_64-unknown-linux-gnu-native";
const NATIVE_ASAN: &str = "x86_64-unknown-linux-gnu-native-asan";
const PORTABLE: &str = "x86_64-unknown-linux-gnu-x86-64-v2";
const PORTABLE_ASAN: &str = "x86_64-unknown-linux-gnu-x86-64-v2-asan";
const ARM: &str = "aarch64-unknown-linux-gnu";
const GRAVITON3: &str = "aarch64-unknown-linux-gnu-neoverse-v1";

/// Texts that join `-lasan` to another word, or to an end of the text, by a white space other
/// than a space. [`sanitizer`] finds no such word in them, and the link plan, which splits
/// libdpdk's libraries at every white space, finds it: a case of `metadata_tests` gives the same
/// texts to both.
pub(crate) const JOINED: [&str; 6] = [
    "-lm\t-lasan",
    "-lasan\t-lm",
    "-lm\n-lasan",
    "-lm\u{a0}-lasan -lc",
    "-lasan\r",
    "\t-lasan",
];

fn flags(include: &str, march: &str) -> Vec<String> {
    [include, "-include", "rte_config.h", march, "-mrtm"]
        .iter()
        .map(ToString::to_string)
        .collect()
}

fn installs() -> Vec<Install> {
    recorded(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src/generated")).unwrap()
}

fn name(install: &Install) -> String {
    install
        .record
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned()
}

fn selected(target: &str, sanitizer: Option<&str>, cflags: &[String]) -> Vec<String> {
    matching(&flags_line(target, sanitizer, cflags), &installs())
        .into_iter()
        .map(name)
        .collect()
}

/// The include root stands for the install's prefix alone, so the same
/// install at another prefix selects the record of its headers, in either
/// configuration.
#[test]
fn a_relocated_install_selects_the_record_of_its_flags_and_sanitizer() {
    for prefix in ["/opt/spdk-asan", "/home/builder/spdk/install", "/usr/local"] {
        let native = flags(&std::format!("-I{prefix}/include"), "-march=native");
        assert_eq!(selected(X86, None, &native), [NATIVE], "{prefix}");
        assert_eq!(
            selected(X86, Some("address"), &native),
            [NATIVE_ASAN],
            "{prefix}"
        );
        let portable = flags(&std::format!("-I{prefix}/include"), "-march=x86-64-v2");
        assert_eq!(selected(X86, None, &portable), [PORTABLE], "{prefix}");
        assert_eq!(
            selected(X86, Some("address"), &portable),
            [PORTABLE_ASAN],
            "{prefix}"
        );
    }
}

/// Selection takes the whole target line: another core, another target, an
/// extra flag or a sanitizer the record does not state selects nothing. The
/// Graviton3 flags select their record without a sanitizer and none with one.
#[test]
fn another_core_target_or_sanitizer_selects_no_record() {
    let mut extra = flags("-I/usr/local/include", "-march=native");
    extra.push("-DNDEBUG".to_string());
    let graviton3: Vec<String> = [
        "-I/usr/local/include",
        "-include",
        "rte_config.h",
        "-mcpu=neoverse-v1",
    ]
    .map(String::from)
    .to_vec();
    assert_eq!(selected(ARM, None, &graviton3), [GRAVITON3]);
    for (target, sanitizer, cflags) in [
        (X86, None, flags("-I/usr/local/include", "-march=x86-64-v3")),
        (ARM, Some("address"), graviton3),
        (
            X86,
            Some("thread"),
            flags("-I/usr/local/include", "-march=native"),
        ),
        (
            X86,
            Some("thread"),
            flags("-I/usr/local/include", "-march=x86-64-v2"),
        ),
        (X86, None, extra),
        (
            ARM,
            None,
            flags("-I/opt/spdk-v25.05.1-x86-64-v2/include", "-march=x86-64-v2"),
        ),
    ] {
        assert_eq!(
            selected(target, sanitizer, &cflags),
            Vec::<String>::new(),
            "{target} {sanitizer:?} {cflags:?}"
        );
    }
}

/// A bindings-only build reads the one record its name and target select,
/// and only for a target other than the build host: the host's build
/// checks and links its own install, and a record of another target or
/// under another name holds other bindings.
#[test]
fn a_bindings_only_build_reads_the_named_record_of_a_foreign_target_alone() {
    const GRAVITON4: &str = "aarch64-unknown-linux-gnu-neoverse-v2";
    let installs = installs();
    let read = |record: &str, target: &str, host: &str| -> Vec<String> {
        installs
            .iter()
            .filter(|install| bindings_only(install, record, target, host))
            .map(name)
            .collect()
    };
    for record in [NATIVE, NATIVE_ASAN, PORTABLE, PORTABLE_ASAN] {
        assert_eq!(read(record, X86, ARM), [record]);
        assert_eq!(read(record, X86, X86), [""; 0], "{record} on its host");
        assert_eq!(read(record, ARM, X86), [""; 0], "{record} for {ARM}");
    }
    assert_eq!(read(GRAVITON4, ARM, X86), [GRAVITON4]);
    assert_eq!(read(GRAVITON4, ARM, ARM), [""; 0], "on its host");
    assert_eq!(read(GRAVITON4, X86, ARM), [""; 0], "for {X86}");
    for unnamed in ["", X86, "installs", "x86_64-unknown-linux-gnu-native-"] {
        assert_eq!(read(unnamed, X86, ARM), [""; 0], "`{unnamed}`");
    }
}

/// A bindings-only build compiles what the named record's own build
/// compiles, so it takes the sanitizer from the record's target line: the
/// two ASan records alone state one, and the line reads back as it was formed.
#[test]
fn a_record_states_the_sanitizer_its_target_line_was_formed_with() {
    let installs = installs();
    let sanitized: Vec<(String, &str)> = installs
        .iter()
        .filter_map(|install| Some((name(install), recorded_sanitizer(install)?)))
        .collect();
    assert_eq!(
        sanitized,
        [
            (NATIVE_ASAN.to_string(), "address"),
            (PORTABLE_ASAN.to_string(), "address")
        ]
    );
    let cflags = flags("-I/usr/local/include", "-march=native");
    for sanitizer in [None, Some("address"), Some("thread")] {
        let formed = Install {
            target: flags_line(X86, sanitizer, &cflags),
            ..installs[0].clone()
        };
        assert_eq!(recorded_sanitizer(&formed), sanitizer, "{}", formed.target);
    }
}

/// The build script, compiled as cargo compiles it.
fn build_script() -> PathBuf {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let script = Path::new(env!("OUT_DIR")).join("bindings-only-build-script");
    let compiled = Command::new(env!("SPDK_SYS_RUSTC"))
        .args(["--edition", "2024", "--cap-lints", "allow", "-o"])
        .arg(&script)
        .arg(manifest.join("build.rs"))
        .env("CARGO_MANIFEST_DIR", manifest)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&compiled.stderr);
    assert!(compiled.status.success(), "build.rs compiles:\n{stderr}");
    script
}

/// The lines `script` hands cargo under a bindings-only build of `record`,
/// run as cargo runs it for an x86-64 target on an aarch64 host.
fn bindings_only_lines(script: &Path, record: &str) -> Vec<String> {
    let run = Command::new(script)
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .env("SPDK_SYS_BINDINGS_ONLY", record)
        .env("TARGET", X86)
        .env("HOST", "aarch64-unknown-linux-gnu")
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(run.status.success(), "{record} is read:\n{stderr}");
    let stdout = String::from_utf8(run.stdout).unwrap();
    stdout.lines().map(ToString::to_string).collect()
}

/// A bindings-only build of an ASan record hands cargo the sanitizer's cfg
/// and probe flag, as that record's own build does, and a build of a record
/// with no sanitizer hands it neither. Each links the one library that does
/// not exist and searches no install.
#[test]
fn a_bindings_only_build_emits_the_sanitizer_cfg_of_an_asan_record_alone() {
    const CFG: &str = "cargo::rustc-cfg=spdk_sys_asan";
    const PROBE: &str = "cargo::rustc-env=SPDK_SYS_PROBE_FLAGS=--target=x86_64-unknown-linux-gnu";
    const LIBRARY: &str = "cargo::rustc-link-lib=static=spdk_sys_bindings_only";
    let script = build_script();
    let holds = |lines: &[String], line: &str| lines.iter().any(|held| held == line);
    for (record, sanitizer) in [
        (NATIVE_ASAN, true),
        (PORTABLE_ASAN, true),
        (NATIVE, false),
        (PORTABLE, false),
    ] {
        let lines = bindings_only_lines(&script, record);
        let probe = match sanitizer {
            true => std::format!("{PROBE}\x1f-Zsanitizer=address"),
            false => PROBE.to_string(),
        };
        assert_eq!(holds(&lines, CFG), sanitizer, "{record}: {lines:?}");
        assert!(holds(&lines, &probe), "{record}: {lines:?}");
        let linked: Vec<&String> = lines
            .iter()
            .filter(|line| line.starts_with("cargo::rustc-link-"))
            .collect();
        assert_eq!(linked, [LIBRARY], "{record}");
    }
}

#[test]
fn no_two_records_name_one_install() {
    let installs = installs();
    assert_eq!(installs.len(), 6);
    for install in &installs {
        assert_eq!(
            matching(&install.target, &installs),
            [install],
            "{}",
            install.target
        );
        assert!(
            !install.target.contains(INCLUDE_ROOT),
            "{} records a real include root",
            install.target
        );
    }
    let asan: Vec<_> = installs
        .iter()
        .filter(|install| install.target.contains(" Sanitizer: address. "))
        .map(name)
        .collect();
    assert_eq!(asan, [NATIVE_ASAN, PORTABLE_ASAN]);
}

#[test]
fn the_install_s_flags_open_with_its_include_root_once() {
    let include = "/usr/local/include";
    assert_eq!(
        include_root(&flags("-I/usr/local/include", "-march=native"), include),
        Ok(())
    );
    let mut twice = flags("-I/usr/local/include", "-march=native");
    twice.push("-I/usr/local/include".to_string());
    let mut later = flags("-I/usr/local/include", "-march=native");
    later.insert(0, "-DX".to_string());
    for (cflags, expected) in [
        (
            flags("-I/opt/other/include", "-march=native"),
            "name its include root -I/usr/local/include 0 times",
        ),
        (twice, "2 times"),
        (later, "1 times, and the flags open with Some(\"-DX\")"),
        (Vec::new(), "open with None"),
    ] {
        let reason = include_root(&cflags, include).unwrap_err();
        assert!(reason.contains(expected), "{cflags:?}: {reason}");
    }
}

/// The build and `native/install.sh` read one normalized text from one target line: `normalized`
/// and `install.sh normalize` are given the same lines, and each gives the text written out here.
/// Both replace the line's first `-I` token other than `-Inative` by the stand-in for the include
/// root and keep every other token as written. A second include root behind the first stays, so
/// two lines that differ in it stay apart, an `-Inative` ahead of the include root is no include
/// root, and a line that names no include root stays whole. The script's `record` and the lane
/// compare target lines in this form, and the word `digest-prefixes` of the tool `native-install`
/// reads a record's include root for `record` by the same test of a word.
#[test]
fn the_build_and_the_install_script_normalize_one_target_line_alike() {
    let rows = [
        (
            "Target: x. Flags: -I/a/include -include rte_config.h -Inative",
            "Target: x. Flags: -I<includedir> -include rte_config.h -Inative",
        ),
        (
            "Target: x. Flags: -Inative -I/a/include -I/b/include",
            "Target: x. Flags: -Inative -I<includedir> -I/b/include",
        ),
        ("Target: x. Flags: -Inative", "Target: x. Flags: -Inative"),
    ];
    for (line, expected) in rows {
        assert_eq!(normalized(line), expected, "{line}");
    }
    let run = Command::new("bash")
        .arg(script())
        .arg("normalize")
        .args(rows.map(|(line, _)| line))
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(run.status.success(), "install.sh normalize: {stderr}");
    let printed = String::from_utf8(run.stdout).unwrap();
    assert!(printed.ends_with('\n'), "{printed:?}");
    let lines: Vec<&str> = printed.lines().collect();
    assert_eq!(lines, rows.map(|(_, expected)| expected));
}

/// The header digest is taken with the install's prefix replaced by the record's where each of
/// the two include roots is its prefix and `/include`, and of the raw bytes otherwise: an install
/// whose metadata names another directory than its include root's parent, that parent with a
/// slash behind it or none, and a record whose include root ends in another name, ends in a slash
/// or is absent, give no prefixes. The record's include root is its line's first `-I` token other
/// than `-Inative`, also where a later token ends in `/include` and the first does not. A prefix
/// is its include root without the final `/include` and nothing else: a record's root and an
/// install's that hold `/include` ahead of their last name give the whole path ahead of the last,
/// a record's root that holds `-I` inside a name keeps every byte behind the token's first two,
/// and an install at the root, whose prefix is empty and whose include root is `/include`, gives
/// that empty prefix and the words that name it. Each
/// checked-in record's include root gives the prefix it was taken at, so an install at that
/// prefix is digested with two equal prefixes. The words the build script hands the digest script
/// ahead of the install's flags open with `--prefixes`, the install's prefix and the record's, in
/// that order, ahead of the include root, and are the include root alone where the rule gives no
/// prefixes. They are formed from the text `pkg-config` printed for the prefix: its final line
/// feeds are no part of the prefix and every other byte is, so a prefix with a space, a tab or a
/// carriage return at either end, or with a line feed ahead of it, is another path than the
/// include root's parent, and text that
/// is no UTF-8 names no prefix, also where its lossy reading would equal the include root's
/// parent. The word `digest-prefixes` of the tool `native-install` holds the same rule for
/// `native/install.sh record`, on the bytes `record` hands it; the case below gives one table of
/// rows to both holders, and cases of the tools crate hold `record` itself over stand-in
/// installs: `rust_lane_native::an_include_root_that_gives_no_prefix_is_compared_by_its_raw_digest`,
/// a record's root and an install's prefix that give none, and
/// `rust_lane_native::a_record_line_of_several_include_roots_gives_its_first_to_record`. Text
/// that is no UTF-8 is held by this case alone.
#[test]
fn an_install_and_a_record_give_their_prefixes_from_include_roots_under_them() {
    let line = |root: &str| flags_line(ARM, None, &flags(root, "-mcpu=neoverse-v2"));
    let local = line("-I/usr/local/include");
    let install = "/opt/spdk/include";
    assert_eq!(
        prefixes("/opt/spdk", install, &local),
        Some(["/opt/spdk", "/usr/local"])
    );
    for printed in [&b"/opt/spdk"[..], b"/opt/spdk\n", b"/opt/spdk\n\n"] {
        assert_eq!(
            digest_words(printed, install, &local),
            ["--prefixes", "/opt/spdk", "/usr/local", install],
            "{printed:?}"
        );
    }
    for printed in [
        &b"/opt\n"[..],
        b"/opt/spdk \n",
        b" /opt/spdk\n",
        b"/opt/spdk\t\n",
        b"/opt/spdk\r\n",
        b"/opt/spdk\n ",
        b"\n/opt/spdk\n",
        b"/opt/sp\xffdk\n",
    ] {
        assert_eq!(
            digest_words(printed, install, &local),
            [install],
            "{printed:?}"
        );
    }
    let lossy = "/opt/sp\u{fffd}dk/include";
    assert_eq!(digest_words(b"/opt/sp\xffdk\n", lossy, &local), [lossy]);
    assert_eq!(
        prefixes("/usr/local", "/usr/local/include", &local),
        Some(["/usr/local", "/usr/local"])
    );
    let after = "Target: x. Flags: -Inative -I/a/include -I/b/include";
    assert_eq!(
        prefixes("/opt/spdk", install, after),
        Some(["/opt/spdk", "/a"])
    );
    let nested = line("-I/srv/include/spdk/include");
    assert_eq!(
        prefixes("/opt/spdk", install, &nested),
        Some(["/opt/spdk", "/srv/include/spdk"])
    );
    let dashed = line("-I/srv/dpdk-Inc/include");
    assert_eq!(
        prefixes("/opt/spdk", install, &dashed),
        Some(["/opt/spdk", "/srv/dpdk-Inc"])
    );
    assert_eq!(
        prefixes("/opt/include/spdk", "/opt/include/spdk/include", &local),
        Some(["/opt/include/spdk", "/usr/local"])
    );
    assert_eq!(prefixes("", "/include", &local), Some(["", "/usr/local"]));
    assert_eq!(
        digest_words(b"\n", "/include", &local),
        ["--prefixes", "", "/usr/local", "/include"]
    );
    for prefix in ["/opt", "/opt/spdk/", "/opt/spdk/include", ""] {
        assert_eq!(prefixes(prefix, install, &local), None, "{prefix:?}");
    }
    assert_eq!(prefixes("/opt/spdk", "/opt/spdk/include/", &local), None);
    for recorded in [
        line("-I/usr/local/headers"),
        line("-I/usr/local/xinclude"),
        line("-I/usr/local/include/"),
        "Target: x. Flags: -Inative".to_string(),
        "Target: x. Flags: -I/a/xinclude -I/b/include".to_string(),
    ] {
        assert_eq!(
            prefixes("/opt/spdk", install, &recorded),
            None,
            "{recorded}"
        );
    }
    let installs = installs();
    let taken: Vec<&str> = installs
        .iter()
        .map(|record| prefixes("/opt/spdk", install, &record.target).unwrap()[1])
        .collect();
    let (local, asan) = ("/usr/local", "/opt/spdk-v25.05.1-asan");
    let portable = "/opt/spdk-v25.05.1-x86-64-v2";
    assert_eq!(taken, [local, local, local, asan, portable, asan]);
}

/// What the word `digest-prefixes` of the tool `native-install` prints for an include root, a
/// prefix and a record's target line, started through the checkout's launcher as
/// `native/install.sh record` starts it.
fn answered(includedir: &str, prefix: &str, recorded: &str) -> String {
    let launcher = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/tool.sh");
    let output = Command::new("bash")
        .arg(launcher)
        .args([
            "native-install",
            "digest-prefixes",
            includedir,
            prefix,
            recorded,
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "native-install digest-prefixes {includedir:?} {prefix:?} {recorded:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// The prefix rule has two holders: [`prefixes`] for the build script, and the word
/// `digest-prefixes` of the tool `native-install` for `native/install.sh record`. Each row gives
/// one prefix, include root and target line to both, with the record's prefix the rule gives for
/// them or `None`: [`prefixes`] returns the install's prefix and that one, and the word prints
/// `record ` and that one, or `raw`. The rows that give a prefix: an install under another prefix
/// than the record's, one at the record's own, a record taken at the root, whose prefix is the
/// empty one, an install at the root, a line whose `-Inative` stands ahead of two include roots,
/// a record's root and an install's that hold `/include` ahead of their last name, a record's
/// root with `-I` inside a name, and one with a `*` in the place of a name. The rows that give
/// none: an install whose prefix is the directory above its include root's parent, that
/// directory and `/*`, a directory under the parent, the parent with a slash or a space behind
/// it or a space or a line feed ahead of it, the include root itself, or empty; an include root
/// that a slash ends; and a record whose root ends in another name, in another case of `include`
/// or in a slash, is absent, stands behind a first root that gives none, or has a tab and a
/// further word behind it, which both holders read as part of the root.
#[test]
fn the_build_and_the_tool_s_word_give_one_answer_for_each_row_of_the_prefix_rule() {
    let line = |root: &str| flags_line(ARM, None, &flags(root, "-mcpu=neoverse-v2"));
    let local = line("-I/usr/local/include");
    let install = "/opt/spdk/include";
    let rows: [(&str, &str, String, Option<&str>); 26] = [
        ("/opt/spdk", install, local.clone(), Some("/usr/local")),
        (
            "/usr/local",
            "/usr/local/include",
            local.clone(),
            Some("/usr/local"),
        ),
        ("/opt/spdk", install, line("-I/include"), Some("")),
        ("", "/include", local.clone(), Some("/usr/local")),
        (
            "/opt/spdk",
            install,
            "Target: x. Flags: -Inative -I/a/include -I/b/include".to_string(),
            Some("/a"),
        ),
        (
            "/opt/spdk",
            install,
            line("-I/srv/include/spdk/include"),
            Some("/srv/include/spdk"),
        ),
        (
            "/opt/include/spdk",
            "/opt/include/spdk/include",
            local.clone(),
            Some("/usr/local"),
        ),
        (
            "/opt/spdk",
            install,
            line("-I/srv/dpdk-Inc/include"),
            Some("/srv/dpdk-Inc"),
        ),
        (
            "/opt/spdk",
            install,
            line("-I/srv/*/include"),
            Some("/srv/*"),
        ),
        ("/opt", install, local.clone(), None),
        ("/opt/*", install, local.clone(), None),
        ("/opt/spdk/usr", install, local.clone(), None),
        ("\n/opt/spdk", install, local.clone(), None),
        ("/opt/spdk/", install, local.clone(), None),
        ("/opt/spdk ", install, local.clone(), None),
        (" /opt/spdk", install, local.clone(), None),
        ("/opt/spdk/include", install, local.clone(), None),
        ("", install, local.clone(), None),
        ("/opt/spdk", "/opt/spdk/include/", local.clone(), None),
        ("/opt/spdk", install, line("-I/usr/local/headers"), None),
        ("/opt/spdk", install, line("-I/usr/local/xinclude"), None),
        ("/opt/spdk", install, line("-I/usr/local/INCLUDE"), None),
        ("/opt/spdk", install, line("-I/usr/local/include/"), None),
        (
            "/opt/spdk",
            install,
            "Target: x. Flags: -Inative".to_string(),
            None,
        ),
        (
            "/opt/spdk",
            install,
            "Target: x. Flags: -I/a/xinclude -I/b/include".to_string(),
            None,
        ),
        (
            "/opt/spdk",
            install,
            "Target: x. Flags: -I/a/include\t-mrtm -Inative".to_string(),
            None,
        ),
    ];
    for (prefix, includedir, recorded, record) in rows {
        let row = std::format!("{prefix:?} {includedir:?} {recorded:?}");
        assert_eq!(
            prefixes(prefix, includedir, &recorded),
            record.map(|record| [prefix, record]),
            "{row}"
        );
        let printed = match record {
            Some(record) => std::format!("record {record}\n"),
            None => "raw\n".to_string(),
        };
        assert_eq!(answered(includedir, prefix, &recorded), printed, "{row}");
    }
}

/// An install's libdpdk links `-lasan` where that word stands between two spaces or at an end of
/// what `pkg-config` printed, as the pattern `*" -lasan "*` of `native/install.sh record` reads
/// the same text between two spaces: alone, at either end and behind two spaces it is read, and
/// behind or ahead of a tab, a line feed, a no-break space or a carriage return it is part of
/// another word, so the selection reads an ordinary install, as `record` does. The link plan
/// then refuses the install, which a case of `metadata_tests` holds over the same texts.
#[test]
fn an_asan_install_needs_rust_address_and_an_ordinary_install_takes_rust_only_sanitizers() {
    let asan_libs =
        "-L/opt/asan/lib -Wl,--whole-archive -l:librte_eal.a -Wl,--no-whole-archive -lasan -lm";
    let plain_libs =
        "-L/usr/local/lib -Wl,--whole-archive -l:librte_eal.a -Wl,--no-whole-archive -lm";
    let asan_rust = ["-Zsanitizer=address", "-Cforce-frame-pointers=yes"]
        .map(String::from)
        .to_vec();
    let plain_rust = ["-Copt-level=1"].map(String::from).to_vec();
    assert_eq!(sanitizer(asan_libs, &asan_rust), Ok(Some("address")));
    assert_eq!(sanitizer(plain_libs, &plain_rust), Ok(None));
    assert_eq!(sanitizer(plain_libs, &[]), Ok(None));
    let native_only = sanitizer(asan_libs, &plain_rust).unwrap_err();
    assert!(native_only.contains("links -lasan") && native_only.contains("no sanitizer"));
    assert_eq!(sanitizer(plain_libs, &asan_rust), Ok(None));
    let split = ["-Z", "sanitizer=address", "-C", "force-frame-pointers=yes"]
        .map(String::from)
        .to_vec();
    assert_eq!(sanitizer(asan_libs, &split), Ok(Some("address")));
    assert_eq!(sanitizer(plain_libs, &split), Ok(None));
    let thread = ["-Zsanitizer=thread".to_string()];
    assert_eq!(sanitizer(plain_libs, &thread), Ok(None));
    let thread = sanitizer(asan_libs, &thread).unwrap_err();
    assert!(thread.contains("[\"thread\"]"), "{thread}");
    let two = sanitizer(asan_libs, &["-Zsanitizer=address,leak".to_string()]).unwrap_err();
    assert!(two.contains("[\"address\", \"leak\"]"), "{two}");
    let twice = sanitizer(
        asan_libs,
        &["-Zsanitizer=address", "-Zsanitizer=address"].map(String::from),
    )
    .unwrap_err();
    assert!(twice.contains("[\"address\", \"address\"]"), "{twice}");
    for alone in ["-lasan", "-lasan -lm", "-lm -lasan", "-lm  -lasan "] {
        assert_eq!(
            sanitizer(alone, &asan_rust),
            Ok(Some("address")),
            "{alone:?}"
        );
    }
    for joined in JOINED {
        assert_eq!(sanitizer(joined, &plain_rust), Ok(None), "{joined:?}");
    }
}

/// The `sha256sum` digest of each file, by file name, as the build script takes it.
fn digests(files: &[std::path::PathBuf]) -> Vec<(String, String)> {
    crate::select::sha256sums(files).unwrap()
}

/// A record's lineage lines for `archives`, as the controlled native build writes them.
fn lineage_text(archives: &[(String, String)]) -> String {
    let mut text = std::format!(
        "Target: x. Flags: -Inative\nHeader digest: {}\nOutput: o\nSource: SPDK a DPDK b\nPatches: {}\n\
         Build inputs: {}\nCompilers: GCC: (GNU) 11.5.0\nConfigure: {}\n",
        "1".repeat(64),
        "2".repeat(64),
        "3".repeat(64),
        "4".repeat(64)
    );
    for (name, digest) in archives {
        text.push_str(&std::format!("Archive: {digest}  {name}\n"));
    }
    text
}

fn stand_in_install(root: &Path) -> Vec<PathBuf> {
    let (lib, include) = (root.join("lib"), root.join("include"));
    std::fs::create_dir_all(&lib).unwrap();
    std::fs::create_dir_all(include.join("spdk")).unwrap();
    std::fs::write(
        include.join("spdk/config.h"),
        "#define SPDK_CONFIG_ARCH native\n",
    )
    .unwrap();
    std::fs::write(
        include.join("rte_build_config.h"),
        "#define RTE_MACHINE native\n",
    )
    .unwrap();
    std::fs::write(root.join("x.c"), "int x;\n").unwrap();
    let run = |command: &mut Command| assert!(command.status().unwrap().success());
    run(Command::new("cc")
        .arg("-c")
        .arg(root.join("x.c"))
        .arg("-o")
        .arg(root.join("x.o")));
    ["libspdk_nvme.a", "librte_eal.a", "librte_bus_pci.a"]
        .iter()
        .map(|name| {
            let path = lib.join(name);
            run(Command::new("ar")
                .arg("rcs")
                .arg(&path)
                .arg(root.join("x.o")));
            path
        })
        .collect()
}

fn measured(root: &Path) -> std::process::Output {
    Command::new("bash")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("native/install.sh"))
        .arg("measure")
        .args([root.join("lib"), root.join("include"), root.to_path_buf()])
        .output()
        .unwrap()
}

/// In a temporary install, the lineage `native/install.sh measure` takes admits the archives it measured,
/// and one archive changed while the headers stay byte for byte the same is refused, naming that archive; so
/// is a linked archive the record does not list.
#[test]
fn a_changed_archive_under_unchanged_headers_fails_its_lineage() {
    let root = crate::generators_tests::scratch("install-lineage");
    let lib = root.join("lib");
    let archives = stand_in_install(&root);
    let header = root.join("include/spdk/version.h");
    std::fs::write(&header, "#define SPDK_VERSION_MAJOR 25\n").unwrap();
    let measured = measured(&root);
    assert!(
        measured.status.success(),
        "{}",
        std::string::String::from_utf8_lossy(&measured.stderr)
    );
    let record = std::format!(
        "Target: x. Flags: -Inative\nHeader digest: {}\nOutput: o\nSource: SPDK a DPDK b\n{}",
        "1".repeat(64),
        // The temporary install holds no build inputs; the controlled build's record names their digest.
        std::string::String::from_utf8(measured.stdout)
            .unwrap()
            .replace(
                "Build inputs: unrecorded",
                &std::format!("Build inputs: {}", "3".repeat(64))
            )
    );
    let lineage = crate::select::lineage(&record).unwrap().unwrap();
    assert_eq!(
        lineage.archives,
        digests(&archives).into_iter().collect(),
        "the writer's archive lines are the reader's digests"
    );
    let path = Path::new("installs/test");
    assert_eq!(
        crate::select::check_archives(path, &lineage, &digests(&archives)),
        Ok(())
    );
    let headers = std::fs::read(&header).unwrap();
    let mut tampered = std::fs::read(&archives[1]).unwrap();
    tampered.push(0);
    std::fs::write(&archives[1], tampered).unwrap();
    assert_eq!(
        std::fs::read(&header).unwrap(),
        headers,
        "the headers stay identical"
    );
    let refused = crate::select::check_archives(path, &lineage, &digests(&archives)).unwrap_err();
    assert!(
        refused.starts_with("the linked archive librte_eal.a has sha256"),
        "{refused}"
    );
    assert!(
        refused.contains("a changed archive needs a new controlled build record"),
        "{refused}"
    );
    let extra = lib.join("librte_net_ena.a");
    std::fs::write(&extra, "!<arch>\n").unwrap();
    let unlisted = crate::select::check_archives(path, &lineage, &digests(&[extra])).unwrap_err();
    assert_eq!(
        unlisted,
        "installs/test records no digest for the linked archive librte_net_ena.a"
    );
    std::fs::remove_dir_all(&root).unwrap();
}

/// A record without lineage lines parses with none; a partial or malformed lineage refuses the record.
#[test]
fn a_lineage_needs_every_line_once_and_a_digest_per_archive() {
    assert_eq!(
        crate::select::lineage("Target: x\nHeader digest: d\nOutput: o\n"),
        Ok(None)
    );
    let archive = [("librte_eal.a".to_string(), "a".repeat(64))];
    let whole = lineage_text(&archive);
    assert!(crate::select::lineage(&whole).unwrap().is_some());
    for (broken, reason) in [
        (
            whole.replace("Source: SPDK a DPDK b\n", ""),
            "`Source: ` 0 times",
        ),
        (whole.clone() + "Patches: x\n", "`Patches: ` 2 times"),
        (
            whole.replace(&"a".repeat(64), "short"),
            "names no sha256 and file",
        ),
        (
            whole.clone() + &std::format!("Archive: {}  librte_eal.a\n", "b".repeat(64)),
            "repeats an archive",
        ),
        (lineage_text(&[]), "records no `Archive: ` line"),
    ] {
        let refused = crate::select::lineage(&broken).unwrap_err();
        assert!(refused.contains(reason), "{reason}: {refused}");
    }
    assert!(
        crate::select::lineage(&whole.replace("Source: SPDK a DPDK b", "Source: "))
            .unwrap_err()
            .contains("`Source: ` is empty")
    );
    assert!(
        crate::select::lineage(&whole.replace(&"a".repeat(64), &"A".repeat(64)))
            .unwrap_err()
            .contains("names no sha256"),
        "sha256sum prints lowercase digests"
    );
    assert!(!installs().is_empty(), "every checked-in record parses");
}

fn executable(dir: &Path, name: &str, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join(name);
    std::fs::write(&path, std::format!("#!/usr/bin/env bash\n{body}")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn script() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("native/install.sh")
}

fn listed() -> String {
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../kestrike-tools/src/tools/native_install/prefix.rs");
    let text = std::fs::read_to_string(&source).unwrap();
    let (_, rest) = text.split_once("pub const LISTED: &str = \"").unwrap();
    rest.split_once('"').unwrap().0.to_string()
}

/// `Tree` attempts scratch-directory cleanup even when an assertion unwinds.
struct Tree(PathBuf);

impl Tree {
    fn new(case: &str) -> Self {
        Self(std::fs::canonicalize(crate::generators_tests::scratch(case)).unwrap())
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[track_caller]
fn unlisted(root: &Path, stderr: &str) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let listed = listed();
    assert!(listed.contains('/') && listed.len() > 60, "{listed}");
    if root
        .as_os_str()
        .as_bytes()
        .iter()
        .all(|byte| listed.as_bytes().contains(byte))
    {
        return false;
    }
    assert!(
        stderr.contains("native-install: ") && stderr.contains(" holds the byte `"),
        "the scratch root {} holds a byte outside the tool's list, so a build under it is \
         refused for that byte: {stderr}",
        root.display()
    );
    true
}

fn homes() -> [(&'static str, PathBuf); 2] {
    [("RUSTUP_HOME", ".rustup"), ("CARGO_HOME", ".cargo")].map(|(name, default)| {
        let value = std::env::var_os(name).filter(|value| !value.is_empty());
        let home = value.map(PathBuf::from).unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").expect("the test process has a HOME"))
                .join(default)
        });
        (name, std::env::current_dir().unwrap().join(home))
    })
}

/// `warmed` starts `native-install` once with the test process's `PATH` before a case runs with
/// `stub` first on `PATH`.
fn warmed() {
    static WARMED: std::sync::OnceLock<()> = std::sync::OnceLock::new();
    WARMED.get_or_init(|| {
        let launcher = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/tool.sh");
        let started = Command::new("bash")
            .arg(launcher)
            .args(["native-install", "arm-part", "/dev/null/midr_el1"])
            .output()
            .unwrap();
        assert!(
            started.status.success(),
            "`install.sh build` starts the tool native-install through scripts/tool.sh: {}",
            String::from_utf8_lossy(&started.stderr)
        );
    });
}

/// A caller-exported Bash function can shadow a same-named stub; Bash sources the caller's `BASH_ENV` file
/// before running the script.
/// A colon in `stub`'s path would split its `PATH` entry, so `bash` panics on one.
/// `bash` preserves the caller's toolchain paths when it sets `HOME` to the scratch directory.
fn bash(stub: &Path) -> Command {
    let inherited = std::env::var_os("PATH").unwrap();
    let path = std::env::join_paths(
        std::iter::once(stub.to_path_buf()).chain(std::env::split_paths(&inherited)),
    )
    .unwrap_or_else(|error| std::panic!("{} cannot stand in PATH: {error}", stub.display()));
    warmed();
    let scratch = stub.parent().unwrap();
    let mut bash = Command::new("bash");
    bash.env_clear()
        .env("PATH", path)
        .env("HOME", scratch)
        .env("TMPDIR", scratch)
        .env("LC_ALL", "C")
        .envs(homes());
    bash
}

#[test]
#[should_panic(expected = "/scratch:colon/stub cannot stand in PATH")]
fn a_stub_directory_whose_path_holds_a_colon_is_refused() {
    let _ = bash(Path::new("/scratch:colon/stub"));
}

fn pinned(name: &str) -> String {
    let text = std::fs::read_to_string(script()).unwrap();
    text.lines()
        .find_map(|line| {
            line.strip_prefix(name)
                .and_then(|rest| rest.strip_prefix('='))
        })
        .unwrap()
        .to_string()
}

/// `build_stubs` stubs the programs `native/install.sh build` invokes through its install step.
/// The `git` stub reports the script's pinned commits, so the build's commit check passes.
fn build_stubs(stub: &Path, configure: &str, make: &str) {
    let (spdk, dpdk) = (pinned("SPDK_COMMIT"), pinned("DPDK_COMMIT"));
    executable(
        stub,
        "git",
        &std::format!(
            "case \"$*\" in\n  clone*) touch \"$(dirname \"$0\")/cloned\"; mkdir -p \"${{@: -1}}\"; \
             cp \"$(dirname \"$0\")/configure\" \"${{@: -1}}/configure\" ;;\n  \
             *dpdk\\ rev-parse*) echo {dpdk} ;;\n  *rev-parse*) echo {spdk} ;;\nesac\n"
        ),
    );
    executable(stub, "configure", configure);
    executable(stub, "make", make);
    executable(stub, "nproc", "echo 1\n");
    executable(stub, "cc", "echo 'stub cc 1.0'\n");
}

/// `native/install.sh build` records the version of the compiler `CC` selects, the one SPDK's
/// `configure` hands to `detect_cc.sh`, in `build-inputs.txt`. The stubs stand in for `git`, `make`
/// and the compilers up to the install step; the build then stops at `measure`, which finds no
/// headers in the empty prefix, after the build inputs are on disk.
#[test]
fn the_build_records_the_version_of_the_compiler_cc_selects() {
    let tree = Tree::new("install-build-inputs");
    let root = &tree.0;
    let (stub, prefix) = (root.join("stub"), root.join("prefix"));
    std::fs::create_dir(&stub).unwrap();
    let script = script();
    build_stubs(&stub, "", "");
    executable(&stub, "stubclang", "echo 'stub clang 2.0'\n");
    let built = bash(&stub)
        .arg(&script)
        .arg("build")
        .arg(&prefix)
        .env("CC", "stubclang")
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&built.stderr);
    if unlisted(root, &stderr) {
        return;
    }
    let inputs = std::fs::read_to_string(prefix.join("share/spdk-sys/build-inputs.txt"))
        .unwrap_or_else(|error| std::panic!("{error}: {stderr}"));
    assert!(
        inputs.contains("\ncc stub clang 2.0\n"),
        "the compiler line names the compiler CC selects:\n{inputs}"
    );
    assert!(inputs.contains("\nenv CC=stubclang "), "{inputs}");
}

/// `documented_recipe` returns the expected configure options and `DPDKBUILD_FLAGS` and `DPDK_DRIVERS`
/// assignments.
fn documented_recipe() -> (Vec<String>, String, String) {
    let text =
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/lib.rs")).unwrap();
    let (_, rest) = text.split_once("//! ./configure ").unwrap();
    let (block, _) = rest.split_once("//! sudo make install").unwrap();
    let words: Vec<&str> = block
        .lines()
        .flat_map(|line| {
            line.trim_start_matches("//!")
                .trim_end_matches('\\')
                .split_whitespace()
        })
        .collect();
    let make = words.iter().position(|word| *word == "make").unwrap();
    let options: Vec<String> = words[..make]
        .iter()
        .filter(|word| **word != "--prefix=/usr/local")
        .map(|word| word.to_string())
        .collect();
    let flags = words[make + 1].to_string();
    let drivers = words[make + 2..].join(" ").replace('"', "");
    assert!(
        options.iter().all(|option| option.starts_with("--")),
        "{options:?}"
    );
    assert_eq!(flags, "DPDKBUILD_FLAGS=-Denable_driver_sdk=true");
    assert!(drivers.starts_with("DPDK_DRIVERS=bus "), "{drivers}");
    (options, flags, drivers)
}

const CONFIGURE_STUB: &str = "printf '%s\\n' \"$@\" > \"$STUB_WORDS/configure\"\n";
const MAKE_STUB: &str =
    "[ \"${1:-}\" = install ] || printf '%s\\n' \"$@\" > \"$STUB_WORDS/make\"\n";

fn read_if_present(path: &Path) -> Option<String> {
    match std::fs::read_to_string(path) {
        Ok(text) => Some(text),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => std::panic!("{}: {error}", path.display()),
    }
}

struct Built {
    success: bool,
    cloned: bool,
    configure: Option<Vec<String>>,
    make: Option<Vec<String>>,
    inputs: Option<String>,
    prefix: PathBuf,
    stderr: String,
}

/// The script reads `MIDR_EL1` from a fixed sysfs path, so `built` sources the script and rebinds
/// that variable before it calls `build`. `None` leaves the path naming no file, as on x86-64.
fn built(root: &Path, case: &str, midr: Option<&[u8]>) -> Built {
    let dir = root.join(case);
    std::fs::create_dir(&dir).unwrap();
    let prefix = dir.join("prefix");
    built_at(root, &dir, &prefix, midr)
}

fn built_at(root: &Path, dir: &Path, prefix: &Path, midr: Option<&[u8]>) -> Built {
    let stub = root.join("stub");
    let register = dir.join("midr_el1");
    if let Some(midr) = midr {
        std::fs::write(&register, midr).unwrap();
    }
    let cloned = stub.join("cloned");
    assert!(read_if_present(&cloned).is_none(), "an earlier case cloned");
    let output = bash(&stub)
        .args([
            "-c",
            r#"source "$0" normalize && MIDR_EL1=$1 && build "$2""#,
        ])
        .arg(script())
        .arg(&register)
        .arg(prefix)
        .env("STUB_WORDS", dir)
        .output()
        .unwrap();
    let words = |name: &str| {
        read_if_present(&dir.join(name))
            .map(|text| text.lines().map(ToString::to_string).collect::<Vec<_>>())
    };
    let built = Built {
        success: output.status.success(),
        cloned: read_if_present(&cloned).is_some(),
        configure: words("configure"),
        make: words("make"),
        inputs: read_if_present(&prefix.join("share/spdk-sys/build-inputs.txt")),
        prefix: prefix.to_path_buf(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    };
    if built.cloned {
        std::fs::remove_file(&cloned).unwrap();
    }
    built
}

/// `native/install.sh build` appends `-Dplatform=v2` to `DPDKBUILD_FLAGS` when the MIDR_EL1 file holds
/// implementer 0x41 and part 0xd84, at any variant and revision. Part `0xd4f`, part `0xd40`, part
/// `0xd85`, part `0xd84` from another implementer, and a host with a missing `MIDR_EL1` file each give
/// `configure` and `make` the pinned words, and `build-inputs.txt` records the words `make` received.
/// A malformed `MIDR_EL1` file stops the build before `git clone`.
#[test]
fn the_build_appends_dpdk_s_v2_platform_for_arm_part_0xd84_alone() {
    assert_eq!(
        pinned("DPDK_COMMIT"),
        "cf36799c473a686fa14fde9af97f917a2125d3d5",
        "NEOVERSE_V3_PLATFORM names a platform of config/arm/meson.build at this DPDK commit; read \
         that file at the new commit, then update the platform and this value"
    );
    let bound = Command::new("bash")
        .args(["-c", r#"source "$0" normalize && printf %s "$MIDR_EL1""#])
        .arg(script())
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&bound.stdout),
        "/sys/devices/system/cpu/cpu0/regs/identification/midr_el1"
    );
    let (options, flags, drivers) = documented_recipe();
    let tree = Tree::new("install-platform");
    let root = &tree.0;
    let stub = root.join("stub");
    std::fs::create_dir(&stub).unwrap();
    build_stubs(&stub, CONFIGURE_STUB, MAKE_STUB);
    let hosts: [(&str, Option<&[u8]>, bool); 7] = [
        ("neoverse-v3", Some(b"0x00000000410fd841\n"), true),
        ("neoverse-v3-r1p2", Some(b"0x00000000411fd842\n"), true),
        ("neoverse-v2", Some(b"0x00000000410fd4f1\n"), false),
        ("neoverse-v1", Some(b"0x00000000411fd401\n"), false),
        ("part-0xd85", Some(b"0x00000000410fd851\n"), false),
        ("implementer-0x48", Some(b"0x00000000480fd841\n"), false),
        ("no-register", None, false),
    ];
    for (case, midr, platform) in hosts {
        let built = built(root, case, midr);
        if unlisted(root, &built.stderr) {
            continue;
        }
        let flags = if platform {
            std::format!("{flags} -Dplatform=v2")
        } else {
            flags.clone()
        };
        let configure: Vec<String> = options
            .iter()
            .cloned()
            .chain([std::format!("--prefix={}", built.prefix.display())])
            .collect();
        assert_eq!(
            built.configure.as_ref(),
            Some(&configure),
            "{case}: {}",
            built.stderr
        );
        let make = ["-j1".to_string(), flags.clone(), drivers.clone()];
        assert_eq!(built.make.as_deref(), Some(&make[..]), "{case}");
        let mut inputs: String = configure
            .iter()
            .map(|option| std::format!("configure {option}\n"))
            .collect();
        inputs.push_str(&std::format!(
            "make {flags}\nmake {drivers}\ncc stub cc 1.0\nenv CC= CFLAGS= LDFLAGS=\n"
        ));
        assert_eq!(built.inputs.as_deref(), Some(inputs.as_str()), "{case}");
    }
    executable(&stub, "tr", "echo 0x00000000410fd841\n");
    let stood_in = built(root, "stand-in-tr", Some(b"0x00000000410fd4f1\n"));
    std::fs::remove_file(stub.join("tr")).unwrap();
    if !unlisted(root, &stood_in.stderr) {
        let make = ["-j1".to_string(), flags.clone(), drivers.clone()];
        assert_eq!(
            stood_in.make.as_deref(),
            Some(&make[..]),
            "a `tr` on PATH that prints part 0xd84 over a part 0xd4f register: {}",
            stood_in.stderr
        );
    }
    let dir = root.join("spelled");
    std::fs::create_dir(&dir).unwrap();
    let (spelled, resolved) = (dir.join("./prefix"), dir.join("prefix"));
    let renamed = built_at(root, &dir, &spelled, None);
    if !unlisted(root, &renamed.stderr) {
        let option = std::format!("--prefix={}", resolved.display());
        let configure = renamed.configure.unwrap_or_default();
        assert_eq!(configure.last(), Some(&option), "{}", renamed.stderr);
        let inputs = renamed.inputs.unwrap_or_default();
        let named = std::format!(
            "configure {option}\nmake {flags}\nmake {drivers}\ncc stub cc 1.0\nenv CC= CFLAGS= LDFLAGS=\n\
             prefix {} resolves to {}\n",
            spelled.display(),
            resolved.display()
        );
        assert!(inputs.ends_with(&named), "{inputs}");
    }
    let malformed: [(&str, &[u8]); 7] = [
        ("no-0x", b"410fd841\n"),
        ("empty", b""),
        ("two-lines", b"0x00000000410fd841\n0x00000000410fd841\n"),
        ("seventeen-digits", b"0x100000000410fd841\n"),
        ("a-second-word", b"0x00000000410fd841 x\n"),
        ("a-nul-byte", b"0x0000000041\x000fd841\n"),
        ("a-letter-outside-ascii", "0x41\u{e9}fd841\n".as_bytes()),
    ];
    for (case, midr) in malformed {
        let built = built(root, case, Some(midr));
        assert!(!built.success, "{case}: the build exited 0");
        if unlisted(root, &built.stderr) {
            continue;
        }
        assert!(
            built
                .stderr
                .contains("not `0x` followed by 1 to 16 hexadecimal digits"),
            "{case}: {}",
            built.stderr
        );
        assert!(!built.cloned, "{case}: the refused build cloned");
        assert_eq!(
            (built.configure, built.make, built.inputs),
            (None, None, None),
            "{case}"
        );
        assert!(
            !built.prefix.exists(),
            "{case}: the refused build made its prefix"
        );
    }
}

/// `native/install.sh measure` prints the SHA-256 of the build inputs that the build of part 0xd84
/// records. `measure` prints `stale` for each build-input variation listed below.
#[test]
fn measure_reads_the_build_inputs_of_a_part_0xd84_build_as_current() {
    let (options, flags, drivers) = documented_recipe();
    let tree = Tree::new("install-platform-inputs");
    let root = &tree.0;
    let stub = root.join("stub");
    std::fs::create_dir(&stub).unwrap();
    build_stubs(&stub, CONFIGURE_STUB, MAKE_STUB);
    let recorded = built(root, "neoverse-v3", Some(b"0x00000000410fd841\n"));
    if unlisted(root, &recorded.stderr) {
        return;
    }
    let recorded = recorded.inputs.unwrap();
    let platform = std::format!("make {flags} -Dplatform=v2\n");
    let driver_line = std::format!("make {drivers}\n");
    let option_line = std::format!("configure {}\n", options[0]);
    for line in [&platform, &driver_line, &option_line] {
        assert_eq!(recorded.matches(line.as_str()).count(), 1, "{recorded}");
    }
    let install = root.join("install");
    stand_in_install(&install);
    let inputs = install.join("share/spdk-sys/build-inputs.txt");
    std::fs::create_dir_all(inputs.parent().unwrap()).unwrap();
    let altered = |line: &str, by: &str| recorded.replace(line, by);
    for (name, text, stale) in [
        ("as the build recorded them", recorded.clone(), false),
        (
            "under the generic platform",
            altered(
                &platform,
                &std::format!("make {flags} -Dplatform=generic\n"),
            ),
            true,
        ),
        (
            "with an option behind the platform",
            altered(
                &platform,
                &std::format!("make {flags} -Dplatform=v2 -Dmax_lcores=4\n"),
            ),
            true,
        ),
        (
            "with a NUL byte behind the platform",
            altered(&platform, &std::format!("make {flags} -Dplatform=v2\0x\n")),
            true,
        ),
        (
            "with the platform alone",
            altered(&platform, "make DPDKBUILD_FLAGS=-Dplatform=v2\n"),
            true,
        ),
        ("without the driver line", altered(&driver_line, ""), true),
        (
            "with the platform on the driver line",
            altered(
                &driver_line,
                &std::format!("make {drivers} -Dplatform=v2\n"),
            ),
            true,
        ),
        (
            "with the platform on a configure line",
            altered(
                &option_line,
                &std::format!("configure {} -Dplatform=v2\n", options[0]),
            ),
            true,
        ),
    ] {
        std::fs::write(&inputs, &text).unwrap();
        let measured = measured(&install);
        let stdout = String::from_utf8_lossy(&measured.stdout);
        assert!(
            measured.status.success(),
            "{name}: {}",
            String::from_utf8_lossy(&measured.stderr)
        );
        let expected = if stale {
            "stale".to_string()
        } else {
            digests(std::slice::from_ref(&inputs))[0].1.clone()
        };
        let values: Vec<&str> = stdout
            .lines()
            .filter_map(|line| line.strip_prefix("Build inputs: "))
            .collect();
        assert_eq!(values, [expected.as_str()], "{name}: {stdout}");
    }
}

/// `native/install.sh` runs from `crates/spdk-sys`, so a relative PREFIX, LIBDIR, INCLUDEDIR or DIR would
/// resolve against that directory and, for `build`, reach SPDK's `configure` from the build tree; a
/// `--prefix` or `--libdir` among the configure options would move the installation away from the PREFIX
/// the build then measures; and `measure` hashes every archive under `PREFIX/lib`, so an occupied PREFIX
/// would lend an earlier install's archives to this build's lineage. The script refuses each before it
/// clones, measures or writes anything.
#[test]
fn a_relative_path_a_destination_override_or_an_occupied_prefix_is_refused_before_any_work() {
    let tree = Tree::new("install-refusals");
    let root = &tree.0;
    let stub = root.join("stub");
    std::fs::create_dir(&stub).unwrap();
    let called = recording_git(&stub);
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("native/install.sh");
    for (args, reason) in [
        (
            &["build", "opt/spdk", "--target-arch=x86-64-v2"][..],
            "is relative; name an absolute path",
        ),
        (
            &["record", "opt/spdk"],
            "is relative; name an absolute path",
        ),
        (
            &["measure", "/abs/lib", "include", "/abs/dir"],
            "is relative; name an absolute path",
        ),
        (
            &["build", "/opt/spdk", "--enable-asan", "--prefix=/elsewhere"],
            "the configure option --prefix=/elsewhere moves the installation away from PREFIX",
        ),
        (
            &["build", "/opt/spdk", "--libdir=/elsewhere/lib"],
            "the configure option --libdir=/elsewhere/lib moves the installation away from PREFIX",
        ),
    ] {
        let refused = bash(&stub).arg(&script).args(args).output().unwrap();
        let stderr = std::string::String::from_utf8_lossy(&refused.stderr);
        assert!(!refused.status.success(), "{args:?}: {stderr}");
        assert!(stderr.contains(reason), "{args:?}: {stderr}");
    }
    let occupied = root.join("occupied");
    std::fs::create_dir_all(occupied.join("lib")).unwrap();
    std::fs::write(occupied.join("lib/librte_net_stale.a"), "!<arch>\n").unwrap();
    let refused = bash(&stub)
        .arg(&script)
        .arg("build")
        .arg(&occupied)
        .output()
        .unwrap();
    let stderr = std::string::String::from_utf8_lossy(&refused.stderr);
    assert!(!refused.status.success(), "{stderr}");
    assert!(
        unlisted(root, &stderr)
            || stderr.contains(&std::format!(
                "{} is occupied; the controlled build installs into an empty PREFIX",
                occupied.display()
            )),
        "{stderr}"
    );
    assert_eq!(read_if_present(&called), None, "a refused build called git");
}

fn recording_git(stub: &Path) -> PathBuf {
    executable(
        stub,
        "git",
        "printf '%s\\n' \"$*\" >> \"$(dirname \"$0\")/called\"\nexit 1\n",
    );
    stub.join("called")
}

enum Answer {
    ReachesClone,
    Refused(String),
}

#[test]
fn the_build_reaches_git_clone_for_an_absent_or_empty_prefix_and_refuses_every_other_before_it() {
    use std::os::unix::fs::symlink;
    let tree = Tree::new("install-prefix");
    let root = &tree.0;
    let stub = root.join("stub");
    std::fs::create_dir(&stub).unwrap();
    let called = recording_git(&stub);
    std::fs::create_dir(root.join("empty")).unwrap();
    symlink("empty", root.join("link-to-empty")).unwrap();
    std::fs::create_dir(root.join("hidden-entry")).unwrap();
    std::fs::write(root.join("hidden-entry/.keep"), "").unwrap();
    symlink("nowhere", root.join("link-to-nothing")).unwrap();
    let no_toolchains = root.join("no-toolchains");
    std::fs::create_dir(&no_toolchains).unwrap();
    let register = root.join("no-register");
    // The stub's `git clone` fails, so a build that reaches it exits nonzero as a refused build does.
    let built = |prefix: &Path, variables: &[(&str, &Path)]| {
        let output = bash(&stub)
            .args([
                "-c",
                r#"source "$0" normalize && MIDR_EL1=$1 && build "$2""#,
            ])
            .arg(script())
            .arg(&register)
            .arg(prefix)
            .envs(variables.iter().copied())
            .output()
            .unwrap();
        let words = read_if_present(&called);
        if words.is_some() {
            std::fs::remove_file(&called).unwrap();
        }
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        assert!(!output.status.success(), "{}: {stderr}", prefix.display());
        (output.status.code(), words, stderr)
    };
    let judged = |name: &str, answer: Answer| {
        let (_, words, stderr) = built(&root.join(name), &[]);
        if unlisted(root, &stderr) {
            assert_eq!(words, None, "{name}: the refused build called git");
            return;
        }
        match answer {
            Answer::ReachesClone => {
                let words = words.unwrap_or_default();
                assert!(
                    words.starts_with("clone ") && words.lines().count() == 1,
                    "{name}: git was called with {words:?}: {stderr}"
                );
                assert!(!stderr.contains("native-install:"), "{name}: {stderr}");
            }
            Answer::Refused(reason) => {
                assert_eq!(words, None, "{name}: the refused build called git");
                let line = std::format!("native-install: {reason}");
                assert!(stderr.contains(&line), "{name}: {stderr}");
            }
        }
    };
    let shown = root.display();
    let refused = |tail: &str| Answer::Refused(std::format!("{shown}/{tail}"));
    let occupied = "hidden-entry is occupied; the controlled build installs into an empty PREFIX";
    let long = "n".repeat(256);
    for (name, answer) in [
        ("absent", Answer::ReachesClone),
        ("empty", Answer::ReachesClone),
        ("link-to-empty", Answer::ReachesClone),
        ("empty/.", Answer::ReachesClone),
        ("empty//.", Answer::ReachesClone),
        ("empty//absent", Answer::ReachesClone),
        ("hidden-entry", refused(occupied)),
        ("hidden-entry/.", refused(occupied)),
        (
            "link-to-nothing",
            refused("link-to-nothing names an entry that resolves to none: "),
        ),
        (
            "stub/git",
            refused(
                "stub/git is no directory; the controlled build installs into an empty directory",
            ),
        ),
        (
            "absent-parent/under",
            refused(&std::format!(
                "absent-parent/under names no entry, and its parent {shown}/absent-parent cannot be resolved: "
            )),
        ),
        (
            "absent/../hidden-entry",
            refused(&std::format!(
                "absent/../hidden-entry names no entry, and its parent {shown}/absent/.. cannot be resolved: "
            )),
        ),
        (
            "absent/.",
            refused("absent/. names no entry and ends in an empty component, `.` or `..`; "),
        ),
        (
            long.as_str(),
            refused(&std::format!("{long} cannot be resolved: ")),
        ),
        ("a$b", refused("a$b holds the byte `$`; ")),
        ("a\\b", refused("a\\\\b holds the byte `\\\\`; ")),
        ("a&b", refused("a&b holds the byte `&`; ")),
        ("a#b", refused("a#b holds the byte `#`; ")),
    ] {
        judged(name, answer);
    }
    executable(&stub, "ls", "exit 0\n");
    judged("hidden-entry", refused(occupied));
    std::fs::remove_file(stub.join("ls")).unwrap();
    let toolchains = [("RUSTUP_HOME", no_toolchains.as_path())];
    let (code, words, stderr) = built(&root.join("absent"), &toolchains);
    assert_eq!((code, words), (Some(127), None), "{stderr}");
    assert!(stderr.contains("tool.sh: "), "{stderr}");
    assert!(!root.join("absent").exists());
    assert!(
        std::fs::read_dir(root.join("empty"))
            .unwrap()
            .next()
            .is_none()
    );
}

#[test]
fn the_build_stops_before_git_clone_when_the_read_of_midr_el1_fails() {
    use std::os::unix::fs::symlink;
    let tree = Tree::new("install-register");
    let root = &tree.0;
    let stub = root.join("stub");
    std::fs::create_dir(&stub).unwrap();
    let called = recording_git(&stub);
    symlink("link-to-itself", root.join("link-to-itself")).unwrap();
    symlink("nowhere", root.join("link-to-nothing")).unwrap();
    let prefix = root.join("prefix");
    for name in ["link-to-itself", "link-to-nothing"] {
        let register = root.join(name);
        let output = bash(&stub)
            .args([
                "-c",
                r#"source "$0" normalize && MIDR_EL1=$1 && build "$2""#,
            ])
            .arg(script())
            .arg(&register)
            .arg(&prefix)
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{name}: {stderr}");
        let line = std::format!("native-install: reading {} failed: ", register.display());
        assert!(
            unlisted(root, &stderr) || stderr.contains(&line),
            "{name}: {stderr}"
        );
        assert_eq!(
            read_if_present(&called),
            None,
            "{name}: the refused build called git"
        );
        assert!(
            !prefix.exists(),
            "{name}: the refused build made its prefix"
        );
    }
}

/// `native/install.sh record` checks the controlled build's `build.txt` for exactly one nonempty `Source`
/// line, the line `select::lineage` requires once, and holds an install to the include-root rule its
/// readers apply (`select::include_root`, `scripts/rust-lane.sh`): the flags open with `-I<includedir>`
/// and name it once. Either failure refuses the install before anything is measured or written.
#[test]
fn record_checks_the_build_s_source_line_and_the_include_root_before_measuring() {
    let root = crate::generators_tests::scratch("install-record");
    let (pc, share) = (root.join("lib/pkgconfig"), root.join("share/spdk-sys"));
    std::fs::create_dir_all(&pc).unwrap();
    std::fs::create_dir_all(&share).unwrap();
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("native/install.sh");
    let record = || {
        let refused = std::process::Command::new("bash")
            .arg(&script)
            .arg("record")
            .arg(&root)
            .output()
            .unwrap();
        assert!(!refused.status.success());
        std::string::String::from_utf8(refused.stderr).unwrap()
    };
    for (build, reason) in [
        ("Patches: p\n", "names its Source 0 times"),
        (
            "Source: SPDK a DPDK b\nSource: SPDK a DPDK b\n",
            "names its Source 2 times",
        ),
        ("Source: \nPatches: p\n", "names an empty Source"),
    ] {
        std::fs::write(share.join("build.txt"), build).unwrap();
        let stderr = record();
        assert!(stderr.contains(reason), "{build:?}: {stderr}");
    }
    std::fs::write(share.join("build.txt"), "Source: SPDK a DPDK b\n").unwrap();
    for name in ["libdpdk", "spdk_nvme", "spdk_env_dpdk"] {
        std::fs::write(
            pc.join(std::format!("{name}.pc")),
            std::format!(
                "prefix={0}\nincludedir=${{prefix}}/include\nlibdir=${{prefix}}/lib\nName: {name}\n\
                 Description: {name}\nVersion: 1\nCflags: -I{0}/elsewhere -I${{includedir}} -mcpu=stub\n\
                 Libs: -L${{libdir}}\n",
                root.display()
            ),
        )
        .unwrap();
    }
    let stderr = record();
    assert!(
        stderr.contains(&std::format!(
            "the install's flags open with -I{0}/elsewhere, not its include root -I{0}/include",
            root.display()
        )),
        "{stderr}"
    );
    std::fs::remove_dir_all(&root).unwrap();
}
