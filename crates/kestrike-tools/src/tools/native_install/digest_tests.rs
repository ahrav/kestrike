use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;

use super::{answered, record_prefix};

fn line(flags: &str) -> String {
    format!("Target: x86_64-unknown-linux-gnu. Flags: {flags} -Inative")
}

/// The record's prefix is its line's first include root without `/include`, and the install's
/// include root is its prefix and `/include`. The first rows give a prefix: another prefix than
/// the install's, the install's own, the empty one of a record taken at the root, the same for an
/// install at the root, the first of two roots behind `-Inative`, a record's root and an install's
/// that hold `/include` ahead of their last name, which give the whole path ahead of the last, a
/// record's root with `-I` inside a name, which keeps every byte behind the word's first two, and
/// one with a `*` in the place of a name. The others give none: a record's root that ends in
/// another name, in another case of `include` or in a slash, a line with no include root, a first
/// root that gives none ahead of one that would, a tab behind the root, which is no separator;
/// and an install whose prefix is the directory above its root's parent, that directory and `/*`,
/// which matches the parent as a pattern and is another path by its bytes, a directory under the
/// parent, the parent with a slash or a space behind it or a space or a line feed ahead of it,
/// the include root itself or empty, or whose include root ends in a slash or in another case of
/// `include`.
#[test]
fn a_record_gives_its_prefix_where_both_include_roots_are_a_prefix_and_include() {
    let install = "/opt/spdk/include";
    let local = "-I/usr/local/include -mrtm";
    for (includedir, prefix, flags, record) in [
        (install, "/opt/spdk", local, Some("/usr/local")),
        (
            "/usr/local/include",
            "/usr/local",
            local,
            Some("/usr/local"),
        ),
        (install, "/opt/spdk", "-I/include -mrtm", Some("")),
        ("/include", "", local, Some("/usr/local")),
        (
            install,
            "/opt/spdk",
            "-Inative -I/a/include -I/b/include",
            Some("/a"),
        ),
        (
            install,
            "/opt/spdk",
            "-I/srv/include/spdk/include",
            Some("/srv/include/spdk"),
        ),
        (
            "/opt/include/spdk/include",
            "/opt/include/spdk",
            local,
            Some("/usr/local"),
        ),
        (
            install,
            "/opt/spdk",
            "-I/srv/dpdk-Inc/include",
            Some("/srv/dpdk-Inc"),
        ),
        (install, "/opt/spdk", "-I/srv/*/include", Some("/srv/*")),
        (install, "/opt/spdk", "-I/usr/local/headers", None),
        (install, "/opt/spdk", "-I/usr/local/xinclude", None),
        (install, "/opt/spdk", "-I/usr/local/INCLUDE", None),
        (install, "/opt/spdk", "-I/usr/local/include/", None),
        (install, "/opt/spdk", "-mrtm", None),
        (install, "/opt/spdk", "-I/a/xinclude -I/b/include", None),
        (install, "/opt/spdk", "-I/a/include\t-mrtm", None),
        (install, "/opt", local, None),
        (install, "/opt/*", local, None),
        (install, "/opt/spdk/usr", local, None),
        (install, "\n/opt/spdk", local, None),
        (install, "/opt/spdk/", local, None),
        (install, "/opt/spdk ", local, None),
        (install, " /opt/spdk", local, None),
        (install, install, local, None),
        (install, "", local, None),
        ("/opt/spdk/include/", "/opt/spdk", local, None),
        ("/opt/spdk/INCLUDE", "/opt/spdk", local, None),
    ] {
        let line = line(flags);
        assert_eq!(
            record_prefix(includedir.as_bytes(), prefix.as_bytes(), line.as_bytes()),
            record.map(str::as_bytes),
            "{includedir:?} {prefix:?} {flags:?}"
        );
    }
}

/// The install's include root and its prefix are compared as the bytes they hold: a prefix that
/// is no UTF-8 gives the record's prefix where the include root is those bytes and `/include`,
/// and none where the include root holds the replacement character in the byte's place.
#[test]
fn an_install_s_prefix_that_is_no_utf8_is_compared_by_its_bytes() {
    let line = line("-I/usr/local/include");
    let prefix = b"/opt/sp\xffdk";
    let given = |includedir: &[u8]| record_prefix(includedir, prefix, line.as_bytes());
    assert_eq!(given(b"/opt/sp\xffdk/include"), Some(&b"/usr/local"[..]));
    assert_eq!(given("/opt/sp\u{fffd}dk/include".as_bytes()), None);
}

/// The word's line is `raw`, or `record ` and the record's prefix, with one line feed: the empty
/// prefix stands behind the space, so no answer is empty. A record's prefix that is no UTF-8, or
/// that holds a line feed, is refused with its bytes escaped, at exit 1 and with nothing on
/// standard output.
#[test]
fn the_answer_is_one_line_and_a_record_s_prefix_that_is_no_line_of_text_is_refused() {
    let install = OsStr::new("/opt/spdk/include");
    let prefix = OsStr::new("/opt/spdk");
    let printed = |line: &[u8]| answered(install, prefix, OsStr::from_bytes(line));
    let text = |flags: &str| printed(line(flags).as_bytes()).map_err(|stop| stop.stderr);
    assert_eq!(
        text("-I/usr/local/include"),
        Ok("record /usr/local\n".to_owned())
    );
    assert_eq!(text("-I/include"), Ok("record \n".to_owned()));
    assert_eq!(text("-I/usr/local"), Ok("raw\n".to_owned()));
    for (root, shown) in [
        (&b"-I/usr\n/local/include"[..], "/usr\\n/local"),
        (b"-I/usr/lo\xffcal/include", "/usr/lo\\xffcal"),
    ] {
        let stop = printed(root).expect_err("the record's prefix is refused");
        assert_eq!(
            (stop.code, stop.named, stop.stdout.as_str()),
            (1, true, ""),
            "{}",
            stop.stderr
        );
        let reason = format!("the record's prefix `{shown}` is no line of UTF-8 text");
        assert_eq!(stop.stderr, reason);
        let elsewhere = answered(install, OsStr::new("/opt"), OsStr::from_bytes(root));
        assert_eq!(elsewhere, Ok("raw\n".to_owned()), "{shown}");
    }
    let rootless = printed(b"-I/usr/lo\xffcal/headers");
    assert_eq!(rootless, Ok("raw\n".to_owned()));
}
