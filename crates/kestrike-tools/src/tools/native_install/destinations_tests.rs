use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;

use super::{REFUSED_WHEN_SET, REFUSED_WITH_A_VALUE, first_refused};

fn refused(set: &[(&str, &[u8])]) -> Option<&'static str> {
    first_refused(|name| {
        let found = set.iter().find(|(key, _)| *key == name);
        found.map(|(_, value)| OsString::from_vec(value.to_vec()))
    })
}

#[test]
fn the_two_lists_hold_the_twelve_variables_that_can_move_the_installation() {
    assert_eq!(
        REFUSED_WITH_A_VALUE,
        [
            "DESTDIR",
            "MAKEFLAGS",
            "GNUMAKEFLAGS",
            "MAKEFILES",
            "PIP_ROOT",
            "PIP_CONFIG_FILE",
            "prefix"
        ]
    );
    assert_eq!(
        REFUSED_WHEN_SET,
        [
            "CONFIG_PREFIX",
            "CONFIG_LIBDIR",
            "bindir",
            "libdir",
            "includedir"
        ]
    );
}

#[test]
fn a_variable_of_the_first_list_is_refused_with_a_value_and_one_of_the_second_whenever_set() {
    assert_eq!(refused(&[]), None);
    for (name, value, answer) in [
        ("DESTDIR", &b"/elsewhere"[..], Some("DESTDIR")),
        ("DESTDIR", b"", None),
        ("DESTDIR", b"\xff", Some("DESTDIR")),
        ("MAKEFLAGS", b"DESTDIR=/elsewhere", Some("MAKEFLAGS")),
        ("MAKEFLAGS", b"", None),
        ("GNUMAKEFLAGS", b"-e", Some("GNUMAKEFLAGS")),
        ("GNUMAKEFLAGS", b"", None),
        ("MAKEFILES", b"/elsewhere.mk", Some("MAKEFILES")),
        ("MAKEFILES", b"", None),
        ("PIP_ROOT", b"/elsewhere", Some("PIP_ROOT")),
        ("PIP_ROOT", b"", None),
        (
            "PIP_CONFIG_FILE",
            b"/elsewhere.conf",
            Some("PIP_CONFIG_FILE"),
        ),
        ("PIP_CONFIG_FILE", b"", None),
        ("prefix", b"/elsewhere", Some("prefix")),
        ("prefix", b"", None),
        ("CONFIG_PREFIX", b"/elsewhere", Some("CONFIG_PREFIX")),
        ("CONFIG_PREFIX", b"", Some("CONFIG_PREFIX")),
        ("CONFIG_LIBDIR", b"/elsewhere/lib", Some("CONFIG_LIBDIR")),
        ("CONFIG_LIBDIR", b"", Some("CONFIG_LIBDIR")),
        ("bindir", b"/elsewhere/bin", Some("bindir")),
        ("bindir", b"", Some("bindir")),
        ("libdir", b"/elsewhere/lib", Some("libdir")),
        ("libdir", b"", Some("libdir")),
        ("includedir", b"/elsewhere/include", Some("includedir")),
        ("includedir", b"", Some("includedir")),
        ("PREFIX", b"/elsewhere", None),
        ("LIBDIR", b"/elsewhere/lib", None),
        ("PIP_INDEX_URL", b"https://index.example/simple", None),
        ("CFLAGS", b"-O2", None),
    ] {
        let shown = value.escape_ascii();
        assert_eq!(refused(&[(name, value)]), answer, "{name}={shown}");
    }
}

#[test]
fn the_first_list_is_searched_ahead_of_the_second_and_each_in_its_order() {
    let both: [(&str, &[u8]); 3] = [
        ("includedir", b"/elsewhere/include"),
        ("prefix", b"/elsewhere"),
        ("MAKEFILES", b"/elsewhere.mk"),
    ];
    assert_eq!(refused(&both), Some("MAKEFILES"));
    let set: [(&str, &[u8]); 3] = [("includedir", b""), ("bindir", b""), ("DESTDIR", b"")];
    assert_eq!(refused(&set), Some("bindir"));
}
