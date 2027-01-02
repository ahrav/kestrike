//! The check of the host's names files (`names.rs`), on the binder's
//! double: the fixture's ENI is bound or released alone over the fake
//! kernel, which notes every `ip` process, every command line and every
//! driver write, and a case plants its names files under the fixture's
//! root, where the host's `/etc/iproute2` stands.
//!
//! `ip` compares a word with every name of the word's names file before it
//! reads the word as a number. A host whose file gives another value the
//! name `4` therefore writes that value for a recorded `proto 4`, and a host
//! whose table names file gives a table the name `all` lists that one table
//! for `table all`. A bind that names a network interface, and a release
//! that restores one, refuse such a host ahead of the first `ip`
//! process and of any driver write.

use std::fs;
use std::os::unix::fs::symlink;

use super::binder::{Left, Released, mappings_path};
use super::binder_tests::{
    ALLOWLISTED, LATER_BOOT, bind_eni, bind_volume, new_binder, rebooted, request,
};
use super::expected_identity_tests::recorded_on_vfio;
use super::fake_routes4;
use super::fixture::{BDF, BOOT, ENI_BDF, FakeKernel, FakeMetadata, Fixture, VOLUME, data_opened};
use super::identity::ControllerIdentity;
use super::names;

/// The ENI's routes at a capture, listed by its name.
const ROUTES: &str = "ip -4 -o route show table all dev ens6";
/// The ENI's prefix route and a route under protocol 4 and scope 253, each
/// listed as a number, as a capture records them.
const RECORDED: &str = "10.0.1.0/24 proto kernel scope link src 10.0.1.5 metric 1003 \n\
                        10.9.0.0/16 proto 4 scope 253 \n";

/// The names files of a host, each by its place under the fixture's root
/// and its text, and the first line of the refusal of that host.
type Bent = (&'static [(&'static str, &'static str)], &'static str);

/// A host whose names files give the spellings `4` and `253` to protocol
/// 101 and to scope 51.
const NUMBERS: Bent = (
    &[
        ("etc/iproute2/rt_protos", "# local\n101\t4\n"),
        ("etc/iproute2/rt_scopes", "51\t253\n"),
    ],
    "Eni(Names(NamesRefusal { file: \"/etc/iproute2/rt_protos\", line: 2, \
     row: \"a name that spells a number\" }))",
);
/// A host whose table names file names table 7 as `0`.
const TABLE_0: Bent = (
    &[("etc/iproute2/rt_tables", "7\t0\n")],
    "Eni(Names(NamesRefusal { file: \"/etc/iproute2/rt_tables\", line: 1, \
     row: \"a name that spells a number\" }))",
);
/// A host whose table names file names table 7 as `all`.
const TABLE_ALL: Bent = (
    &[("etc/iproute2/rt_tables", "7\tall\n")],
    "Eni(Names(NamesRefusal { file: \"/etc/iproute2/rt_tables\", line: 1, \
     row: \"a table named all\" }))",
);

/// What the fake kernel noted: its command lines, its `ip` processes and
/// whether it saw no driver write.
fn noted(kernel: &FakeKernel) -> (Vec<String>, usize, bool) {
    let untouched = kernel.writes.borrow().is_empty();
    (
        kernel.runs.borrow().clone(),
        kernel.processes.borrow().len(),
        untouched,
    )
}

/// A release hands the tool each word of a recorded route. On a host whose
/// names files give a handed spelling to another value it runs no command:
/// the first assertion fails where the release replays the record, since
/// the fake kernel then holds `ip route replace 10.9.0.0/16 proto 4 scope
/// 253 dev if6` among its command lines. The record stays byte for byte,
/// and no group file is opened: the check answers ahead of the guards. The
/// fake kernel notes a process when it is fed, so the count of its starts
/// is held beside it to its reading behind the setup bind: a release that
/// started a listing ahead of the check and dropped it would feed it
/// nothing.
#[test]
fn a_release_on_a_host_whose_names_bend_a_handed_word_runs_no_command_and_keeps_its_record() {
    for (files, refusal) in [NUMBERS, TABLE_0, TABLE_ALL] {
        let fixture = Fixture::new(4096);
        let binder = new_binder(&fixture);
        (binder.kernel.outputs.borrow_mut()).insert(ROUTES.into(), Some(RECORDED.into()));
        fake_routes4::list(&binder.kernel);
        bind_eni(&binder, None, &FakeMetadata::new())
            .expect("premise: the bind on a host with no names file");
        let record = mappings_path(&fixture.state_dir());
        let written = fs::read(&record).expect("premise: the bind wrote its record");
        for (file, text) in files {
            fixture.file(file, text);
        }
        binder.kernel.runs.borrow_mut().clear();
        binder.kernel.processes.borrow_mut().clear();
        binder.kernel.writes.borrow_mut().clear();
        let started = binder.kernel.starts.borrow().len();
        let answer = binder.release(&[]).map_err(|error| error.to_string());
        assert_eq!(
            noted(&binder.kernel),
            (Vec::new(), 0, true),
            "(the command lines, the ip processes, no driver write) of a release beside {files:?}"
        );
        assert_eq!(binder.kernel.starts.borrow().len(), started, "{files:?}");
        assert!(binder.kernel.group_opens.borrow().is_empty(), "{files:?}");
        assert_eq!(answer, Err(refusal.to_owned()));
        assert_eq!(fs::read(&record).ok(), Some(written), "{files:?}");
    }
}

/// A bind lists the ENI's routes with `table all`. On such a host it starts
/// no `ip` process: the first assertion fails where the bind makes its
/// listing, since the fake kernel then holds `ip -4 -o route show table all
/// dev ens6` among its command lines. It writes no driver file and publishes
/// no record. The fake kernel notes a process when it is fed, so the count
/// of its starts is held to 0 beside it: a bind that started its four `ip`
/// programs ahead of the check would feed them nothing.
#[test]
fn a_bind_on_a_host_whose_names_bend_a_handed_word_starts_no_ip_process_and_leaves_no_record() {
    for (files, refusal) in [TABLE_0, TABLE_ALL, NUMBERS] {
        let fixture = Fixture::new(4096);
        for (file, text) in files {
            fixture.file(file, text);
        }
        let binder = new_binder(&fixture);
        let answer = bind_eni(&binder, None, &FakeMetadata::new())
            .map(drop)
            .map_err(|error| error.to_string());
        assert_eq!(
            noted(&binder.kernel),
            (Vec::new(), 0, true),
            "(the command lines, the ip processes, no driver write) of a bind beside {files:?}"
        );
        assert_eq!(binder.kernel.starts.borrow().len(), 0, "{files:?}");
        assert_eq!(answer, Err(refusal.to_owned()));
        assert!(!mappings_path(&fixture.state_dir()).exists(), "{files:?}");
    }
}

/// A bind over an earlier boot's record judges the names files as a bind with no record does, and its refusal
/// leaves ahead of the record's write. Behind a reboot the fixture's ENI stands recorded alone, and the bind
/// beside a table named `all` answers the check's refusal: it starts no `ip` program, feeds none a command and
/// writes no driver file, and the earlier boot's record stands byte for byte. With the file gone the next call
/// binds over that record.
#[test]
fn a_bind_over_an_earlier_boot_s_record_refused_for_the_names_files_keeps_that_record_byte_for_byte()
 {
    let (files, refusal) = TABLE_ALL;
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    let earlier = rebooted(&fixture, &binder, (false, true));
    for (file, text) in files {
        fixture.file(file, text);
    }
    binder.kernel.runs.borrow_mut().clear();
    binder.kernel.processes.borrow_mut().clear();
    binder.kernel.writes.borrow_mut().clear();
    let started = binder.kernel.starts.borrow().len();
    let (metadata, manifest) = (FakeMetadata::new(), Fixture::manifest_of(&binder.host));
    let over = request(false, true, &metadata, &manifest, &[]);
    let answer = (binder.bind_earlier(&over).0)
        .map(drop)
        .map_err(|error| error.to_string());
    assert_eq!(answer, Err(refusal.to_owned()));
    assert_eq!(binder.kernel.starts.borrow().len(), started);
    assert_eq!(
        noted(&binder.kernel),
        (Vec::new(), 0, true),
        "(the command lines, the ip processes, no driver write) of the refused bind"
    );
    let record = mappings_path(&fixture.state_dir());
    assert_eq!(fs::read(&record).ok(), Some(earlier));
    for (file, _) in files {
        fs::remove_file(fixture.root.join(file)).expect("premise: the planted names file");
    }
    let next = binder.bind_earlier(&over).0;
    let (cleared, mappings) = next.expect("the next call binds over the kept record");
    assert_eq!(
        (cleared.as_str(), mappings.boot.as_str()),
        (BOOT, LATER_BOOT)
    );
}

/// The names files of the tool's source, which hold the same bytes at its tags 6.1.0 and 6.10.0. Two of them
/// comment out entries, and `\x23` writes the number sign that opens such a line.
const STOCK: [(&str, &str); 5] = [
    (
        "rt_protos",
        "#\n# Reserved protocols.\n#\n0\tunspec\n1\tredirect\n2\tkernel\n3\tboot\n4\tstatic\n8\tgated\n9\tra\n10\tmrt\n\
         11\tzebra\n12\tbird\n13\tdnrouted\n14\txorp\n15\tntk\n16\tdhcp\n18\tkeepalived\n42\tbabel\n99\topenr\n\
         186\tbgp\n187\tisis\n188\tospf\n189\trip\n192\teigrp\n",
    ),
    (
        "rt_scopes",
        "#\n# reserved values\n#\n0\tglobal\n255\tnowhere\n254\thost\n253\tlink\n#\n# pseudo-reserved\n#\n200\tsite\n",
    ),
    (
        "rt_realms",
        "#\n# reserved values\n#\n0\tcosmos\n#\n# local\n#\n\x231\tinr.ac\n\x232\tinr.ruhep\n\x233\tfreenet\n\
         \x234\tradio-msu\n\x235\trussia\n\x236\tinternet\n",
    ),
    (
        "rt_dsfield",
        "# Differentiated field values\n# These include the DSCP and unused bits\n0x0\tdefault\n\
         # Newer RFC2597 values\n0x28\tAF11\n0x30\tAF12\n0x38\tAF13\n0x48\tAF21\n0x50\tAF22\n0x58\tAF23\n0x68\tAF31\n\
         0x70\tAF32\n0x78\tAF33\n0x88\tAF41\n0x90\tAF42\n0x98\tAF43\n# Older values RFC2474\n0x20\tCS1\n0x40\tCS2\n\
         0x60\tCS3\n0x80\tCS4\n0xA0\tCS5\n0xC0\tCS6\n0xE0\tCS7\n# RFC 2598\n0xB8\tEF\n",
    ),
    (
        "rt_tables",
        "#\n# reserved values\n#\n255\tlocal\n254\tmain\n253\tdefault\n0\tunspec\n#\n# local\n#\n\x231\tinr.ruhep\n",
    ),
];

/// What the check answers on the fixture's host: the refused file, its line and its row.
fn refusal(fixture: &Fixture) -> Option<(String, usize, &'static str)> {
    let refused = names::check(&fixture.host).err()?;
    Some((
        refused.file.display().to_string(),
        refused.line,
        refused.row,
    ))
}

/// What the check answers on a host that holds `files` alone, each by its place under the root and its text.
fn refusal_beside(files: &[(&str, &str)]) -> Option<(String, usize, &'static str)> {
    let fixture = Fixture::new(4096);
    for (file, text) in files {
        fixture.file(file, text);
    }
    refusal(&fixture)
}

/// Each refused construct of the closed form, one a host, is refused by its file and its line, and the check
/// reads on past the lines it takes. `ip` takes the line with text behind its name, reads a `+` as part of a
/// number, passes over a negative number, takes 256 one place past its table and ends its read of a file at a
/// line with no number and name; the check refuses each. A vertical tab, a form feed and a carriage return end
/// a name to C, and the first is no white space to Rust's ASCII set, so a name split at that set would hide
/// `tic` inside it. The last line needs no line feed, an entry may stand behind spaces and tabs, and a drop-in
/// file is judged as its kind's own file is. Each name the stock files give a protocol, a scope or a table is
/// built into `ip`, but for `openr` and for the table `unspec`, and is refused at another value; a table named
/// `local` at 7 would have the binder read a route of table 7 as the kernel's own entry of an address. A file
/// that gives protocol 4 or scope 253 another name takes `static` or `link` out of `ip`'s table, which prints
/// the built-in name before it reads the file and looks a word up behind it, so a replay of the recorded name
/// would fail on every run. A link whose target is gone is an entry that stands and cannot be read, as a listed
/// drop-in file, as a kind's own file and as a drop-in directory: it is no absent entry.
#[test]
fn each_construct_outside_the_closed_form_is_refused_by_its_file_and_its_line() {
    let number = "a number outside the form or its range";
    let form = "a line outside the form";
    let name = "a name that spells a number";
    let built_in = "a built-in name at another value";
    let slot = "a built-in value under another name";
    let unread = "an entry that cannot be read";
    let long = format!("#{}\n", "x".repeat(510));
    let large = "#\n".repeat(32_768) + "#";
    let many: String = (0..1025).map(|n| format!("{n}\tt{n}\n")).collect();
    let texts = [
        ("rt_protos", "4\tstatic\n4\n", 2, form),
        ("rt_protos", "4 static junk\n", 1, form),
        ("rt_protos", "4\tsta\x0btic\n", 1, form),
        ("rt_protos", "-1\tx\n", 1, number),
        ("rt_scopes", "+253\tlink\n", 1, number),
        ("rt_realms", "256\tx\n", 1, number),
        ("rt_tables", "4294967296\tx\n", 1, number),
        ("rt_dsfield", "0X10\tx\n", 1, number),
        ("rt_protos", "4static\n", 1, number),
        ("rt_protos", "4\tstatic\r\n\r\n", 2, number),
        ("rt_protos", "101\t4\n", 1, name),
        ("rt_protos", " \t101\t4\n", 1, name),
        ("rt_protos", "101\t4\r\n", 1, name),
        ("rt_protos", "101\t4\x0c\n", 1, name),
        ("rt_dsfield", "0x05\t0x1f\n", 1, name),
        ("rt_dsfield", "0x05\t0X1f\n", 1, name),
        ("rt_scopes", "51\t-253\n", 1, name),
        ("rt_realms", "7\t+0x10\n", 1, name),
        ("rt_protos", "4\tstatic\n3\tstatic\n", 2, built_in),
        ("rt_tables", "7\tlocal\n", 1, built_in),
        ("rt_protos", "4\tadmin\n", 1, slot),
        ("rt_scopes", "253\tonsite\n", 1, slot),
        ("rt_realms", "1\ta\n# b\n2\ta\n", 3, "a name at two values"),
        ("rt_tables", "7\tall\n", 1, "a table named all"),
        ("rt_tables", "7\tall", 1, "a table named all"),
        ("rt_protos", "4\tstatic\0 x\n", 1, "a NUL byte"),
        ("rt_tables", "254\tmain\0 x\n", 1, "a NUL byte"),
        ("rt_protos", &long, 1, "a line of 511 bytes or more"),
        ("rt_dsfield", &large, 0, "a file above the byte bound"),
        ("rt_tables", &many, 1025, "more entries than the bound"),
    ];
    for (file, text, line, row) in texts {
        let refused = Some((format!("/etc/iproute2/{file}"), line, row));
        let beside = refusal_beside(&[(&format!("etc/iproute2/{file}"), text)]);
        assert_eq!(beside, refused, "{:?}", &text[..text.len().min(40)]);
    }
    for (stock, other) in [(0, "openr"), (1, ""), (4, "unspec")] {
        let (file, text) = STOCK[stock];
        let entries = (text.lines().filter(|entry| !entry.starts_with('#')))
            .filter_map(|entry| entry.split_once('\t'));
        for (value, built) in entries.filter(|(_, built)| *built != other) {
            let moved = format!("{}\t{built}\n", 255 - value.parse::<u32>().unwrap());
            let refused = Some((format!("/etc/iproute2/{file}"), 1, built_in));
            let beside = refusal_beside(&[(&format!("etc/iproute2/{file}"), &moved)]);
            assert_eq!(beside, refused, "{built}");
        }
    }
    let hosts = [
        (
            &[("etc/iproute2/rt_scopes/x", "")][..],
            (
                "/etc/iproute2/rt_scopes",
                0,
                "an entry that is no regular file",
            ),
        ),
        (
            &[("usr/share/iproute2/rt_tables.d", "")],
            ("/usr/share/iproute2/rt_tables.d", 0, unread),
        ),
        (
            &[
                ("etc/iproute2/rt_realms", "1\ta\n"),
                ("usr/lib/iproute2/rt_realms", "2\ta\n"),
            ],
            ("/usr/lib/iproute2/rt_realms", 1, "a name at two values"),
        ),
        (
            &[("etc/iproute2/rt_tables.d/x.conf", "7\tall\n")],
            ("/etc/iproute2/rt_tables.d/x.conf", 1, "a table named all"),
        ),
        (
            &[("usr/lib/iproute2/rt_protos.d/x.conf", "101\t4\n")],
            ("/usr/lib/iproute2/rt_protos.d/x.conf", 1, name),
        ),
    ];
    for (files, (file, line, row)) in hosts {
        assert_eq!(refusal_beside(files), Some((file.to_owned(), line, row)));
    }
    let files: Vec<String> = (0..65)
        .map(|n| format!("usr/lib/iproute2/rt_protos.d/{n}.conf"))
        .collect();
    let files: Vec<(&str, &str)> = files.iter().map(|file| (file.as_str(), "")).collect();
    let refused = (
        "/usr/lib/iproute2/rt_protos.d".to_owned(),
        0,
        "more drop-in files than the bound",
    );
    assert_eq!(refusal_beside(&files), Some(refused));
    let looped = Fixture::new(4096);
    looped.file("etc/iproute2/rt_protos", "");
    symlink("rt_realms", looped.root.join("etc/iproute2/rt_realms")).unwrap();
    assert_eq!(
        refusal(&looped),
        Some(("/etc/iproute2/rt_realms".to_owned(), 0, unread))
    );
    for link in [
        "etc/iproute2/rt_tables.d/site.conf",
        "etc/iproute2/rt_scopes",
        "usr/share/iproute2/rt_protos.d",
    ] {
        let gone = Fixture::new(4096);
        fs::create_dir_all(gone.root.join(link).parent().unwrap()).unwrap();
        symlink("gone", gone.root.join(link)).unwrap();
        assert_eq!(refusal(&gone), Some((format!("/{link}"), 0, unread)));
    }
}

/// The stock files, written in the stock form into each of the three directories, pass, and a bind and a
/// release beside them run as on a host with no names file. A host at each bound of the form passes as well:
/// a line of 510 bytes, 65,536 bytes and 1,024 entries a file, 64 drop-in files, the greatest number of each
/// kind, a name of hexadecimal digits alone, a built-in name at its built-in value, one name at one value
/// in two directories, and a line of spaces and tabs, a comment and an entry behind such a lead. A drop-in
/// entry that is no `*.conf` file is not read.
#[test]
fn the_stock_files_and_a_host_at_each_bound_of_the_form_pass() {
    let stock = Fixture::new(4096);
    for (file, text) in STOCK {
        for directory in ["etc", "usr/share", "usr/lib"] {
            stock.file(&format!("{directory}/iproute2/{file}"), text);
        }
    }
    assert_eq!(
        STOCK.map(|(_, text)| (text.len(), text.lines().count())),
        [(219, 25), (92, 11), (112, 13), (331, 26), (87, 11)],
        "(the bytes, the lines) of each stock file"
    );
    assert_eq!(refusal(&stock), None);
    let binder = new_binder(&stock);
    bind_eni(&binder, None, &FakeMetadata::new()).expect("a bind beside the stock files");
    binder
        .release(&[])
        .expect("a release beside the stock files");

    let bounds = Fixture::new(4096);
    let long = format!("#{}\n0xff\tEF # the greatest value\n", "x".repeat(509));
    bounds.file("etc/iproute2/rt_dsfield", &long);
    let tables: String = (0..1024)
        .map(|n| format!("{}\tt{n}\n", u32::MAX - n))
        .collect();
    bounds.file("etc/iproute2/rt_tables", &tables);
    bounds.file("usr/share/iproute2/rt_realms", &"#\n".repeat(32_768));
    for n in 0..64 {
        let (file, text) = (
            format!("etc/iproute2/rt_protos.d/{n}.conf"),
            format!("{}\tp{n}\n", 100 + n),
        );
        bounds.file(&file, &text);
    }
    bounds.file(
        "etc/iproute2/rt_protos.d/notes",
        "no line of a names file\n",
    );
    bounds.file(
        "usr/lib/iproute2/rt_protos",
        "4\tstatic\n100\tp0\n255\tlast\n",
    );
    bounds.file("etc/iproute2/rt_realms", " \t\n \t# note\n \t255\tlast\n");
    assert_eq!(refusal(&bounds), None);
}

/// The check answers ahead of a release's device checks: a record whose interface no longer shows its PCI
/// vendor, which the device check refuses as `NotRecorded`, is refused for the names files.
#[test]
fn a_release_judges_the_names_files_ahead_of_its_device_checks() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    bind_eni(&binder, None, &FakeMetadata::new()).expect("premise: the bind");
    fixture.file("etc/iproute2/rt_tables", "7\tall\n");
    fs::remove_file(fixture.host.pci(ENI_BDF).join("vendor"))
        .expect("premise: the vendor attribute");
    let answer = binder.release(&[]).map_err(|error| error.to_string());
    assert_eq!(answer, Err(TABLE_ALL.1.to_owned()));
}

#[test]
fn a_release_whose_interface_left_restores_its_controller_beside_names_files_the_check_refuses() {
    for (files, refusal) in [NUMBERS, TABLE_0, TABLE_ALL] {
        for gone in [true, false] {
            let fixture = Fixture::new(4096);
            let binder = new_binder(&fixture);
            bind_eni(&binder, Some(VOLUME), &FakeMetadata::new())
                .expect("premise: the bind of a volume and an interface");
            let record = mappings_path(&fixture.state_dir());
            let written = fs::read(&record).expect("premise: the bind wrote its record");
            assert!(written.starts_with(b"format=5\n"), "premise: format 5");
            let on = |bdf: &str| fixture.host.driver(bdf);
            let moved = Some("vfio-pci".to_owned());
            assert_eq!((on(BDF), on(ENI_BDF)), (moved.clone(), moved.clone()));
            for (file, text) in files {
                fixture.file(file, text);
            }
            if gone {
                fs::remove_dir_all(fixture.host.pci(ENI_BDF)).expect("premise: the interface");
            }
            binder.kernel.runs.borrow_mut().clear();
            binder.kernel.processes.borrow_mut().clear();
            binder.kernel.writes.borrow_mut().clear();
            let answer = (binder.release_kept(&[]).0).map_err(|error| error.to_string());
            let (commands, processes, _) = noted(&binder.kernel);
            let writes = binder.kernel.writes.borrow().clone();
            let what = format!("beside {files:?}, the interface gone: {gone}");
            if !gone {
                assert_eq!(answer, Err(refusal.to_owned()), "{what}");
                assert_eq!((commands, processes, writes), (Vec::new(), 0, Vec::new()));
                assert_eq!((on(BDF), on(ENI_BDF)), (moved.clone(), moved), "{what}");
                assert_eq!(fs::read(&record).ok(), Some(written), "{what}");
                continue;
            }
            let left = vec![Left {
                bdf: ENI_BDF.to_owned(),
                eni: true,
                taken: false,
            }];
            assert_eq!(answer, Ok(Released::Skipped { left }), "{what}");
            assert_eq!((commands, processes), (Vec::new(), 0), "{what}");
            let on_interface =
                |(path, value): &(String, String)| path.contains(ENI_BDF) || value == ENI_BDF;
            assert!(!writes.iter().any(on_interface), "{what}: {writes:?}");
            assert_eq!(on(BDF).as_deref(), Some("nvme"), "{what}");
            let found = fs::symlink_metadata(&record).map_err(|error| error.kind());
            assert_eq!(found.err(), Some(std::io::ErrorKind::NotFound), "{what}");
        }
    }
}

/// Whether a watch on the directory the fixture plants as `/etc/iproute2` reads an open while `act` runs, and
/// the control: whether a second watch on that directory reads one while the check runs on the fixture's
/// host. A watch on a directory reads the open of each entry of it, so the check's open of a planted file
/// tells.
fn opened_under_the_planted_directory(fixture: &Fixture, act: impl FnOnce()) -> (bool, bool) {
    let planted = fixture.root.join("etc/iproute2");
    let opened = data_opened(&planted, act);
    let control = data_opened(&planted, || drop(names::check(&fixture.host)));
    (opened, control)
}

/// A record that holds no interface hands `ip` no word, so its release reads no names file: it restores the
/// controller beside a table named `all`, and no entry of the planted directory is opened while it runs. The
/// record is written through the mappings' writer, and no bind of the volume runs.
#[test]
fn a_release_of_a_record_with_no_interface_reads_no_names_file() {
    let fixture = Fixture::new(4096);
    fixture.file("etc/iproute2/rt_tables", "7\tall\n");
    recorded_on_vfio(&fixture, ControllerIdentity::EBS).expect("premise: the record");
    let binder = new_binder(&fixture);
    let mut released = None;
    let opened =
        opened_under_the_planted_directory(&fixture, || released = Some(binder.release(&[])));
    assert_eq!(
        opened,
        (false, true),
        "(an open under the planted directory by the release, by the check)"
    );
    released
        .expect("the act ran")
        .expect("a release of a record with no interface");
    assert!(!mappings_path(&fixture.state_dir()).exists());
}

/// A bind that names no interface hands `ip` no word, so it reads no names file: it binds the volume beside a
/// table named `all`, and no entry of the planted directory is opened while it runs.
#[test]
fn a_bind_that_names_no_interface_reads_no_names_file() {
    let fixture = Fixture::new(4096);
    fixture.file("etc/iproute2/rt_tables", "7\tall\n");
    let binder = new_binder(&fixture);
    let mut bound = None;
    let opened = opened_under_the_planted_directory(&fixture, || {
        bound = Some(bind_volume(&binder, VOLUME, ALLOWLISTED));
    });
    assert_eq!(
        opened,
        (false, true),
        "(an open under the planted directory by the bind, by the check)"
    );
    bound
        .expect("the act ran")
        .expect("a bind of a volume alone");
}

/// A capture that read the printed listing recorded a type of service as `ip` lists it, under a name or as
/// `0x` and hexadecimal digits, a capture of the tool's JSON records it as `0x` and two digits, and
/// the check's table covers those two forms. `ip` reads a word that no line of `rt_dsfield` names as
/// hexadecimal digits, behind a sign and `0x` or `0X` or neither, so an `EF` is the stock file's name of 184
/// on a host with that file and the number 239 on a host without it. A release refuses the record that holds a
/// number in another form than `0x` and its digits, ahead of any command and with the record kept, and
/// replays the record that holds a name or that form, handing `ip` the word as recorded.
#[test]
fn a_release_refuses_a_recorded_type_of_service_that_spells_a_number_in_another_form() {
    for (tos, named, refused) in [
        ("10", false, true),
        ("+0x10", false, true),
        ("0X10", false, true),
        ("EF", false, true),
        ("0x10", false, false),
        ("EF", true, false),
    ] {
        let fixture = Fixture::new(4096);
        if named {
            fixture.file("etc/iproute2/rt_dsfield", STOCK[3].1);
        }
        let binder = new_binder(&fixture);
        let mut mappings =
            bind_eni(&binder, None, &FakeMetadata::new()).expect("premise: the bind");
        // The record of a capture that took a type of service as the one word the listing held.
        let route = format!("10.9.0.0/16 tos {tos} scope link");
        (mappings.eni.as_mut().unwrap().net.routes).push(route);
        mappings
            .write(&mappings_path(&fixture.state_dir()))
            .unwrap();
        binder.kernel.runs.borrow_mut().clear();
        binder.kernel.processes.borrow_mut().clear();
        binder.kernel.writes.borrow_mut().clear();
        let answer = binder.release(&[]).map_err(|error| error.to_string());
        let kept = mappings_path(&fixture.state_dir()).exists();
        match refused {
            true => {
                assert_eq!(answer, Err("Mappings(Format(\"eni.routes\"))".to_owned()));
                assert_eq!(
                    (noted(&binder.kernel), kept),
                    ((Vec::new(), 0, true), true),
                    "{tos}"
                );
            }
            false => {
                let replayed = format!("ip route replace 10.9.0.0/16 tos {tos} scope link dev if6");
                assert!(binder.kernel.runs.borrow().contains(&replayed), "{tos}");
                assert_eq!((answer, kept), (Ok(()), false), "{tos}");
            }
        }
    }
}

/// A record written by another hand can hold a bad type of service ahead of an attribute that is cut short,
/// or ahead of a second `tos`: the route reader gives up at the cut attribute, and it keeps the last `tos`
/// alone. A release judges each word behind `tos` as the reader takes it, and refuses both records ahead of
/// any command with the record kept.
#[test]
fn a_release_judges_a_recorded_type_of_service_where_the_route_reader_takes_it() {
    for route in ["10.9.0.0/16 tos 10 metric", "10.9.0.0/16 tos 10 tos 0x10"] {
        let fixture = Fixture::new(4096);
        let binder = new_binder(&fixture);
        let mut mappings = bind_eni(&binder, None, &FakeMetadata::new()).unwrap();
        (mappings.eni.as_mut().unwrap().net.routes).push(route.into());
        mappings
            .write(&mappings_path(&fixture.state_dir()))
            .unwrap();
        binder.kernel.runs.borrow_mut().clear();
        binder.kernel.processes.borrow_mut().clear();
        binder.kernel.writes.borrow_mut().clear();
        let answer = binder.release(&[]).map_err(|error| error.to_string());
        assert_eq!(answer, Err("Mappings(Format(\"eni.routes\"))".to_owned()));
        let kept = mappings_path(&fixture.state_dir()).exists();
        assert_eq!(
            (noted(&binder.kernel), kept),
            ((Vec::new(), 0, true), true),
            "{route}"
        );
    }
}
