//! The root of a `proc` mounted with `subset=pid` holds the task directories
//! and the links `self` and `thread-self` and no other entry: `sys` and
//! `meminfo` are absent there. Its
//! record of the mount table has the type `proc` and the root `/`, as the
//! record of a `proc` mounted with no option has, and names the option among
//! its superblock options, the record's last field. These cases hold each
//! reader of a whole `proc` to that field: under a record that names
//! `subset=` there, no entry below `proc` is read as the kernel's own, one
//! the mount shows as one it lacks, so an entry absent under the option is
//! not read as absent from the kernel.
//!
//! The records' last fields are the kernel's: `proc_show_options` prints
//! `subset=pid` behind `gid=` and `hidepid=` and prints no `hidepid=off`,
//! read at v5.8 and at v6.12, and one run on a 6.1 kernel printed each of
//! the fields the cases take from it. A row whose record no kernel read
//! here prints says so in its own words.

use std::fs;
use std::io;

use super::fixture::{BOOT, Fixture, INSTANCE, RELEASE};
use super::identity::{Mounts, PLANTED_BASE};
use super::identity_tests::{RESPELLED_ROOT, RESPELLED_SYS, respelled};

/// The root file system and a whole `sysfs` attached to it, the records
/// ahead of the `proc` records of each table.
const ROOT: &str =
    "20 1 259:1 / / rw - xfs /dev/nvme0n1p1 rw\n21 20 0:25 / /sys rw - sysfs sysfs rw\n";
/// The superblock options of a `proc` mounted with no option of its own.
const PLAIN: &str = "rw";
/// The superblock options of a `proc` mounted with `subset=pid`, and of a
/// plain one behind a remount with that option.
const SUBSET: &str = "rw,subset=pid";
/// The superblock options of a `proc` mounted with `hidepid=invisible` and
/// `subset=pid`: `subset=pid` stands behind the other options of the file
/// system.
const HIDDEN_SUBSET: &str = "rw,hidepid=invisible,subset=pid";
/// The three records each table is read under, with whether the `proc` is
/// the whole one.
const RECORDS: [(&str, bool); 3] = [(PLAIN, true), (SUBSET, false), (HIDDEN_SUBSET, false)];
/// The fixture's `proc/uptime`, an entry `subset=pid` hides.
const UPTIME: &str = "100.00 400.00";

/// A `proc` at `/proc` with root `/`, mount ID 22 and device `0:24`, whose
/// record ends in `superblock`.
fn proc_ending(superblock: &str) -> String {
    format!("22 20 0:24 / /proc rw,nosuid,nodev,noexec,relatime - proc proc {superblock}\n")
}

/// The read-only bind of that `proc` instance's `sys` directory on itself.
/// A bind shows the superblock of the mount it was made from, so its record
/// ends as that mount's does.
fn sys_bind_ending(superblock: &str) -> String {
    format!("23 22 0:24 /sys /proc/sys ro,nosuid,nodev,noexec,relatime - proc proc {superblock}\n")
}

/// One table under three `proc` records, ending `rw`, `rw,subset=pid` and
/// `rw,hidepid=invisible,subset=pid`. Under the first, each entry below
/// `proc` is the kernel's own: one the option would hide, one it would
/// show, and the entries below the bind of `/proc/sys` on itself, through
/// which the binder reads the boot ID and the kernel's release; the
/// instance ID it reads from sysfs, the board's asset tag. Under the
/// other two, `Host::shown` refuses each of them with an
/// error of a kind other than `NotFound`, and each reader gives no answer:
/// the mount on top at `proc` is no whole `proc`, and neither is the mount
/// the bind is attached to. A fixture's files stand under each table, so
/// the record alone tells them apart, as it does on a host.
///
/// The bind under a parent that names the option is a layout a host can
/// hold: where the kernel takes a remount of a plain `proc` with
/// `subset=pid` under a standing bind of its `sys` directory, both records
/// name the option, since the bind shows the same superblock, and the bind
/// goes on showing the entries below `sys`. The rule refuses them with
/// every other entry. The pair that ends `rw,subset=pid` is the one the
/// run printed behind such a remount; the pair that ends
/// `rw,hidepid=invisible,subset=pid` no run printed, and it follows from
/// the first by the kernel's source, which prints one superblock's options
/// for a mount and for a bind of it.
///
/// A `whole` that judges a record by its type and its root alone passes
/// each entry under the second and the third record.
#[test]
fn an_entry_below_a_proc_whose_record_names_subset_is_refused_where_the_plain_record_shows_it() {
    let fixture = Fixture::new(4096);
    let host = &fixture.host;
    let judged = |entry: &str| {
        let entry = host.proc.join(entry);
        let shown = host.kernel(&entry).map(drop);
        shown.map_err(|refused| refused.kind())
    };
    for (superblock, shown) in RECORDS {
        let answer = if shown {
            Ok(())
        } else {
            Err(io::ErrorKind::Other)
        };
        fixture.table(&format!("{ROOT}{}", proc_ending(superblock)));
        for entry in ["uptime", "thread-self/net/dev"] {
            assert_eq!(
                judged(entry),
                answer,
                "{entry} under the proc on top at the base, its record ending {superblock}"
            );
        }
        assert_eq!(
            host.kernel_text(&host.proc.join("uptime")).as_deref(),
            shown.then_some(UPTIME),
            "the uptime's text, the proc record ending {superblock}"
        );
        fixture.table(&format!(
            "{ROOT}{}{}",
            proc_ending(superblock),
            sys_bind_ending(superblock)
        ));
        for entry in ["sys/kernel/osrelease", "sys/kernel/random/boot_id"] {
            assert_eq!(
                judged(entry),
                answer,
                "{entry} under the bind of /proc/sys on itself, its parent's record ending {superblock}"
            );
        }
        assert_eq!(
            host.shown_instance_and_boot(),
            shown.then(|| (INSTANCE.to_owned(), BOOT.to_owned())),
            "the instance ID of sysfs and the boot ID under the bind, its parent's record ending \
             {superblock}"
        );
        assert_eq!(
            host.kernel_text(&host.proc.join("sys/kernel/osrelease"))
                .as_deref(),
            shown.then_some(RELEASE),
            "the kernel's release under the bind, its parent's record ending {superblock}"
        );
    }
}

/// The superblock options of a `proc` record, its last field, decide
/// whether the mount is the whole `proc`, and they decide it wherever they
/// name `subset=`: directly behind the access mode, behind other options,
/// and ahead of one, and with whatever value. The kernel, read at v5.8 and
/// at v6.12, writes `subset=pid` behind its other options of the file
/// system, takes no other value of the option, and prints it among the
/// superblock options of a `proc` and nowhere else. So the rows with an
/// option behind it, with another value, with the words among the
/// per-mount options and with the words on a `sysfs` record hold records
/// that no such kernel prints, and each says so: the rule reads each option
/// of the last field, wherever it stands, asks the option's name alone,
/// and asks it of a `proc` alone. The per-mount options, the
/// record's sixth field, decide nothing: the words `subset=pid` there leave
/// a plain `proc` whole, and their absence there leaves a restricted one
/// refused. A read-only `proc` is whole as a writable one is. The option is
/// procfs's own: the same words on a `sysfs` record leave the `sysfs`
/// whole.
///
/// Each row is held to `Host::whole` and to `Host::shown` of an entry below
/// the base. A `whole` that reads the per-mount options refuses the row
/// that names the words there and passes each row whose sixth field is
/// plain; one that compares the superblock options with `rw,subset=pid`
/// whole passes the rows that carry another option; and one that asks for
/// the option `subset=pid` whole passes the row with another value. The
/// rule reads `subset=` alone and reads it as the start of an option: a
/// `whole` that refuses a `proc` for `hidepid=` as well refuses the row
/// that names `hidepid=` and no `subset=`, and one that looks for the
/// text `subset=` anywhere in the field refuses the row whose option
/// `xsubset=pid` only ends in those words.
#[test]
fn a_proc_record_is_whole_by_its_superblock_options_alone_wherever_they_name_subset() {
    let fixture = Fixture::new(4096);
    let host = &fixture.host;
    let plain = "rw,nosuid,nodev,noexec,relatime";
    for (mount, superblock, whole, row) in [
        (plain, "rw", true, "a proc mounted with no option"),
        (
            "ro,nosuid,nodev,noexec,relatime",
            "ro",
            true,
            "a read-only proc",
        ),
        (
            plain,
            "rw,hidepid=invisible",
            true,
            "hidepid= with no subset=",
        ),
        (
            plain,
            "rw,xsubset=pid",
            true,
            "an option that ends in the words subset=pid and is another, a record no kernel read \
             here prints",
        ),
        (plain, "rw,subset=pid", false, "subset=pid alone"),
        (
            plain,
            "rw,hidepid=invisible,subset=pid",
            false,
            "subset=pid behind hidepid=",
        ),
        (
            plain,
            "rw,gid=5,hidepid=invisible,subset=pid",
            false,
            "subset=pid behind gid= and hidepid=",
        ),
        (
            plain,
            "rw,subset=pid,hidepid=invisible",
            false,
            "subset=pid ahead of another option, a record no kernel read here prints",
        ),
        (
            plain,
            "rw,subset=task",
            false,
            "subset= with another value than pid, a record no kernel read here prints",
        ),
        (
            "rw,relatime,subset=pid",
            "rw",
            true,
            "the words among the per-mount options alone, a record no kernel read here prints",
        ),
    ] {
        fixture.table(&format!(
            "{ROOT}22 20 0:24 / /proc {mount} - proc proc {superblock}\n"
        ));
        let text = host.mount_table().unwrap();
        let mounts = Mounts::of(&text, host)
            .unwrap_or_else(|refused| panic!("premise: the table's check passes {row}: {refused}"));
        assert_eq!(
            host.whole(&mounts, &host.proc, "proc"),
            whole.then_some(22),
            "the whole proc on top at the base, {row}"
        );
        assert_eq!(
            host.shown(&mounts, &host.proc.join("uptime")).is_ok(),
            whole,
            "an entry below the base, {row}"
        );
    }
    fixture.table(&format!(
        "20 1 259:1 / / rw - xfs /dev/nvme0n1p1 rw\n\
         21 20 0:25 / /sys rw - sysfs sysfs rw,subset=pid\n{}",
        proc_ending(PLAIN)
    ));
    let text = host.mount_table().unwrap();
    let mounts = Mounts::of(&text, host).unwrap();
    assert_eq!(
        host.whole(&mounts, &host.sys, "sysfs"),
        Some(21),
        "a sysfs record whose superblock options hold the words, a record no kernel read here \
         prints, stays the whole sysfs"
    );
    assert_eq!(
        host.kernel_text(&host.sys.join("kernel/uevent_seqnum"))
            .as_deref(),
        Some("7065"),
        "an entry below that sysfs"
    );
}

/// Where the table holds no record at or below the canonical name of
/// `proc`, an entry is judged from the place of the one record that carries
/// the ID of the mount whose root `proc` as spelled is, and only where that
/// record is the whole `proc`. A record there that names `subset=` gives no
/// such place, so the entry is refused, where the same record without the
/// option shows it, and so is an entry below the bind of that mount's `sys`
/// directory on itself. The fixture names the mount at another spelling
/// than the base's canonical name, and the case plants the mount's ID at
/// the base.
#[test]
fn a_proc_base_judged_from_its_mount_s_place_is_refused_where_that_record_names_subset() {
    let fixture = respelled();
    let host = &fixture.host;
    fs::write(host.proc.join(PLANTED_BASE), "22\n").unwrap();
    for (superblock, shown) in RECORDS {
        let proc = format!("22 20 0:24 / /host/proc rw - proc proc {superblock}\n");
        let bind = format!("23 22 0:24 /sys /host/proc/sys ro - proc proc {superblock}\n");
        for (rows, entry, text, layout) in [
            (proc.clone(), "uptime", UPTIME, "the proc mount alone"),
            (
                format!("{proc}{bind}"),
                "sys/kernel/osrelease",
                RELEASE,
                "the bind of its sys directory on itself",
            ),
        ] {
            fixture.table(&format!("{RESPELLED_ROOT}{RESPELLED_SYS}{rows}"));
            assert_eq!(
                host.kernel_text(&host.proc.join(entry)).as_deref(),
                shown.then_some(text),
                "{entry} from the place of the proc mount, {layout}, the proc record ending {superblock}"
            );
        }
    }
}

/// `Host::soft_offline` reads two switches below `proc/sys/vm`, and takes a
/// kernel with neither as one that offlines no page. On a plain `proc` it
/// keeps each of its answers: the switch at 1 and at 0, no switch beside
/// the setting of the memory failures, and neither file. The root of a
/// `proc` mounted with `subset=pid` holds no `sys`, so both files are
/// absent there whatever the kernel's build holds. With `sys` gone from the
/// fixture, the plain record still reads as a kernel with neither file,
/// and the record that names the option ends the read with an error of a
/// kind other than `NotFound`, where a reader that takes that mount for
/// the whole `proc` answers that soft offline is off.
///
/// The cover is asked ahead of the read, also of a switch that reads. A
/// bind of `/proc/sys` on itself goes on showing the switch under a
/// parent whose record names the option: with the switch at 1 there, the
/// read ends with the same error, where a reader that asked the cover
/// only of an absent file answers that soft offline is on. The control:
/// the same switch under the plain records reads as on.
#[test]
fn soft_offline_ends_with_an_error_where_the_proc_hides_its_switches() {
    let fixture = Fixture::new(4096);
    let host = &fixture.host;
    let vm = host.proc.join("sys/vm");
    let read = || host.soft_offline().map_err(|unread| unread.kind());
    fixture.table(&format!("{ROOT}{}", proc_ending(PLAIN)));
    fs::create_dir(&vm).unwrap();
    for (switch, recovery, answer) in [
        (Some("1\n"), true, Some(true)),
        (Some("0\n"), true, Some(false)),
        (None, true, None),
        (None, false, Some(false)),
    ] {
        for (name, text) in [
            ("enable_soft_offline", switch),
            ("memory_failure_recovery", recovery.then_some("1\n")),
        ] {
            match text {
                Some(text) => fs::write(vm.join(name), text).unwrap(),
                None => drop(fs::remove_file(vm.join(name))),
            }
        }
        assert_eq!(
            read(),
            Ok(answer),
            "a plain proc, the switch {switch:?} and the memory failures' setting {recovery}"
        );
    }
    fs::write(vm.join("enable_soft_offline"), "1\n").unwrap();
    for (superblock, answer) in [
        (PLAIN, Ok(Some(true))),
        (SUBSET, Err(io::ErrorKind::Other)),
        (HIDDEN_SUBSET, Err(io::ErrorKind::Other)),
    ] {
        fixture.table(&format!(
            "{ROOT}{}{}",
            proc_ending(superblock),
            sys_bind_ending(superblock)
        ));
        assert_eq!(
            read(),
            answer,
            "a switch that reads 1 below the bind of /proc/sys on itself, its parent's record \
             ending {superblock}"
        );
    }
    fixture.table(&format!("{ROOT}{}", proc_ending(PLAIN)));
    fs::remove_dir_all(host.proc.join("sys")).unwrap();
    assert_eq!(
        read(),
        Ok(Some(false)),
        "premise: the files of a proc that hides sys, under the plain record"
    );
    for superblock in [SUBSET, HIDDEN_SUBSET] {
        fixture.table(&format!("{ROOT}{}", proc_ending(superblock)));
        assert_eq!(
            read(),
            Err(io::ErrorKind::Other),
            "a proc that hides sys, its record ending {superblock}"
        );
    }
}
