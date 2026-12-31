use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::PathBuf;

use super::binding::{
    BOOT, Binder, Check, DISCARD, HANDING, Handing, Host, INSTANCE, Kernel, Manifest, OwnerLock,
    Record, RecordStep, Recorded, Restoring, SCRIPT, Scripted, Started, SysfsKernel,
    admitted_volume, attached, boot_id, controller_of, eio_on, handoff_cleared_with,
    handoff_opened, held, mappings_path, moved, output_quiet, private_to, requests_a_volume_alone,
    reusable, spawn_quiet, without_eni,
};
use super::inputs::Inputs;
use super::inputs_tests::fifo;
use super::measure::{
    Device, Left, ReadDeadline, SHIPPED_INSTALL_RUN, Standing, approved, as_admitted, bind,
    device as probed, finished, handed_back, held_to, release, returned,
};
use super::measure_steps_tests::{freed, made_host};
use super::measure_tests::{clock, inputs, provenance};
use super::owner::Refused;
use super::owner_tests::{Scratch, scripted};
use super::record::{Binding, Provenance, Unjudged, ended};
use super::tools::sha256_of;

pub(crate) const HELD_DISCARD: &str = "cell-discard holds an entry: with no command of the cell running, move it to a free name outside the state directory, leave the mappings file where one stands, and run the command again";

pub(crate) const SERIAL: &str = "vol0123456789abcdef0";
const OTHER_SERIAL: &str = "vol0123456789abcdef1";
pub(crate) const THIRD_SERIAL: &str = "vol0123456789abcdef2";
pub(crate) const BDF: &str = "0000:00:1f.0";
const OTHER_BDF: &str = "0000:00:1e.0";
const HANDOFF: &str = "cell-release";
const AMPLE: Left<'static> = &|| std::time::Duration::from_secs(10);
const BRIEF: Left<'static> = &|| std::time::Duration::from_millis(100);
pub(crate) const EBS: (&str, &str) = ("Amazon Elastic Block Store", "0x8061");
const INSTANCE_STORAGE: (&str, &str) = ("Amazon EC2 NVMe Instance Storage", "0xcd01");

fn written(path: PathBuf, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

pub(crate) fn planted(
    host: &Host,
    name: &str,
    bdf: &str,
    serial: &str,
    (model, device): (&str, &str),
) {
    let pci = host.sys().join("bus/pci/devices").join(bdf);
    written(pci.join("vendor"), "0x1d0f\n");
    written(pci.join("device"), &format!("{device}\n"));
    let class = host.sys().join("class/nvme").join(name);
    written(class.join("serial"), &format!("{serial:<20}\n"));
    written(class.join("model"), &format!("{model:<40}\n"));
    symlink(&pci, class.join("device")).unwrap();
    let namespace = class.join(format!("{name}n1"));
    written(namespace.join("nsid"), "1\n");
    written(
        namespace.join("size"),
        &format!("{}\n", (64u64 << 30) / 512),
    );
    written(namespace.join("queue/logical_block_size"), "512\n");
    node(host, &format!("{name}n1"), serial);
}

pub(crate) fn stated(host: &Host, name: &str, serial: &str) {
    let class = host.sys().join("class/nvme").join(name);
    written(class.join("serial"), &format!("{serial:<20}\n"));
}

fn node(host: &Host, namespace: &str, serial: &str) {
    let block = host.sys().join("block").join(namespace);
    written(block.join("device/serial"), &format!("{serial:<20}\n"));
}

fn named(inputs: &Inputs, namespace: &str) -> Inputs {
    Inputs {
        device: PathBuf::from("/dev").join(namespace),
        ..inputs.clone()
    }
}

pub(crate) fn renew(scratch: &Scratch, dir: &std::path::Path, made: bool) {
    let left = scratch.renewed(dir, made);
    assert!(
        left.is_empty(),
        "the reset of {} left {left:?}",
        dir.display()
    );
}

pub(crate) fn locked(state: &std::path::Path) -> OwnerLock {
    freed(|| OwnerLock::acquire(state).map_err(|_| "the owner lock".to_owned())).unwrap()
}

fn listing(dir: &std::path::Path) -> Vec<std::ffi::OsString> {
    let mut names: Vec<_> = (std::fs::read_dir(dir).unwrap())
        .map(|entry| entry.unwrap().file_name())
        .collect();
    names.sort();
    names
}

pub(crate) fn rebooted(state: &std::path::Path, boot: &str) {
    let path = mappings_path(state);
    let text = std::fs::read_to_string(&path).unwrap();
    let lines: Vec<String> = (text.lines())
        .map(|line| match line.starts_with("boot=") {
            true => format!("boot={boot}"),
            false => line.to_owned(),
        })
        .collect();
    assert_ne!(lines.join("\n"), text.trim_end(), "{boot:?}");
    std::fs::write(&path, format!("{}\n", lines.join("\n"))).unwrap();
}

#[test]
fn a_record_of_another_volume_address_or_kind_is_refused_at_the_attach_check_and_the_release() {
    let _quiet = spawn_quiet();
    let scratch = Scratch::new();
    let state = scratch.path().join("state");
    std::fs::create_dir(&state).unwrap();
    let mappings = Record::sample();
    let path = mappings_path(&state);
    mappings.write(&scratch.held_at(&state));
    let pair = mappings.pair();
    let host = made_host(scratch.path(), pair.0, pair.1);
    let lock = locked(&state);
    let (recorded, current) = held(&lock, pair).unwrap().unwrap();
    assert!(current && recorded.serial() == SERIAL);
    let admitted = admitted_volume(&lock, pair, SERIAL, Some(&recorded));
    assert_eq!(admitted.as_ref(), Ok(&recorded));
    let other = admitted_volume(&lock, pair, OTHER_SERIAL, None);
    assert_eq!(other, Err(Refused::new("mappings-volume")));
    let elsewhere = moved(&recorded, OTHER_BDF);
    let rehomed = admitted_volume(&lock, pair, SERIAL, Some(&elsewhere));
    assert_eq!(rehomed, Err(Refused::new("mappings-volume")));
    drop(lock);

    let binder = Binder::new(host, state.clone());
    let before = (std::fs::read(&path).unwrap(), listing(&state));
    let refusal = Err("release: the mappings file: mappings-volume".to_owned());
    let other = freed(|| release(OTHER_SERIAL, None, &binder, || u64::MAX));
    assert_eq!(other, refusal);
    let rehomed = freed(|| release(SERIAL, Some(&elsewhere), &binder, || u64::MAX));
    assert_eq!(rehomed, refusal);
    assert_eq!((std::fs::read(&path).unwrap(), listing(&state)), before);

    if let Some(local) = mappings.of_another_kind() {
        local.write(&scratch.held_at(&state));
        let unkind = freed(|| release(SERIAL, None, &binder, || u64::MAX));
        assert_eq!(
            unkind,
            Err("release: the mappings file: mappings".to_owned())
        );
    }
}

#[test]
fn a_mappings_file_swapped_behind_the_admission_is_refused_at_the_bind_and_the_attach_check() {
    let scratch = Scratch::new();
    let state = scratch.path().join("state");
    std::fs::create_dir(&state).unwrap();
    let inputs = inputs(&state);
    let mappings = Record::sample();
    let path = mappings_path(&state);
    mappings.write(&scratch.held_at(&state));
    let pair = mappings.pair();
    let host = made_host(scratch.path(), pair.0, pair.1);
    on_driver(&host, BDF, "vfio-pci");
    on_driver(&host, OTHER_BDF, "vfio-pci");
    let lock = locked(&state);
    let device = probed(&inputs.base(), &host, &lock).unwrap();
    assert_eq!(
        (device.step, device.serial.as_str()),
        (Binding::Reuse, SERIAL)
    );
    let recorded = device.bound.clone().unwrap();
    let admitted = admitted_volume(&lock, pair, &device.serial, Some(&recorded));
    assert_eq!(admitted.as_ref(), Ok(&recorded));

    mappings
        .swapped(OTHER_SERIAL, recorded.bdf())
        .write(&scratch.held_at(&state));
    let refused = admitted_volume(&lock, pair, &device.serial, Some(&recorded));
    assert_eq!(refused, Err(Refused::new("mappings-volume")));
    assert_ne!(probed(&inputs.base(), &host, &lock).as_ref(), Ok(&device));

    mappings
        .swapped(SERIAL, OTHER_BDF)
        .write(&scratch.held_at(&state));
    let refused = admitted_volume(&lock, pair, &device.serial, Some(&recorded));
    assert_eq!(refused, Err(Refused::new("mappings-volume")));
    let binder = Binder::new(host, state.clone());
    let before = (std::fs::read(&path).unwrap(), listing(&state));
    let mut now = clock();
    let limit: (&mut dyn FnMut() -> Option<u64>, u64) = (&mut now, u64::MAX);
    let manifest = mappings.manifest();
    let bound = bind(&device, &manifest, &binder, lock, limit, &inputs.base());
    let changed = "the device changed behind its admission".to_owned();
    assert_eq!(bound, Err((changed, Standing::Unrestored)));
    assert_eq!((std::fs::read(&path).unwrap(), listing(&state)), before);
}

#[test]
fn a_controller_of_another_kind_is_refused_and_an_ebs_controller_is_admitted_for_a_bind() {
    let scratch = Scratch::new();
    let state = scratch.path().join("state");
    std::fs::create_dir(&state).unwrap();
    let inputs = inputs(&state);
    let host = made_host(scratch.path(), INSTANCE, BOOT);
    planted(&host, "nvme1", "0000:00:1f.0", SERIAL, EBS);
    planted(&host, "nvme2", OTHER_BDF, OTHER_SERIAL, INSTANCE_STORAGE);
    let lock = locked(&state);

    let controller = host.resolved(SERIAL).unwrap();
    assert_eq!(
        (
            controller.namespace(),
            controller.bdf(),
            controller.capacity()
        ),
        ("nvme1n1", "0000:00:1f.0", 64 << 30)
    );
    let device = probed(&inputs.base(), &host, &lock).unwrap();
    assert_eq!(
        (device.step, device.serial.as_str()),
        (Binding::Bind, SERIAL)
    );
    assert_eq!((device.size, device.bound.as_ref()), (64 << 30, None));
    assert_eq!(device.resolved, Some(controller));

    assert!(host.resolved(OTHER_SERIAL).is_err());
    let local = probed(&named(&inputs, "nvme2n1").base(), &host, &lock).unwrap_err();
    assert!(local.starts_with("the controller: "), "{local}");
}

#[test]
fn a_device_whose_serial_resolves_to_no_controller_or_to_another_node_is_refused() {
    let scratch = Scratch::new();
    let state = scratch.path().join("state");
    std::fs::create_dir(&state).unwrap();
    let inputs = inputs(&state);
    let host = made_host(scratch.path(), INSTANCE, BOOT);
    planted(&host, "nvme1", "0000:00:1f.0", SERIAL, EBS);
    node(&host, "nvme3n1", OTHER_SERIAL);
    node(&host, "nvme4n1", SERIAL);
    let lock = locked(&state);
    let before = listing(&state);

    assert!(host.resolved(OTHER_SERIAL).is_err());
    let absent = probed(&named(&inputs, "nvme3n1").base(), &host, &lock).unwrap_err();
    assert!(absent.starts_with("the controller: "), "{absent}");
    let elsewhere = probed(&named(&inputs, "nvme4n1").base(), &host, &lock).unwrap_err();
    assert_eq!(elsewhere, "the serial resolves to nvme1n1");
    let unread = probed(&named(&inputs, "nvme5n1").base(), &host, &lock).unwrap_err();
    assert_eq!(unread, "the serial is unreadable");
    assert_eq!(held(&lock, (INSTANCE, BOOT)), Ok(None));
    assert_eq!(listing(&state), before);
}

#[test]
fn the_attach_of_either_form_is_one_forward_to_the_driver_s_attach() {
    let forward = |name: &str| {
        format!(
            "#[inline(always)]\npub(crate) fn attach<'l>(\n    host: &Host,\n    lock: &'l OwnerLock,\n    \
             registration: &mut ArenaRegistration<'_>,\n    config: SpdkConfig,\n    own: Pair,\n    \
             limits: ReservationLimits,\n) -> Result<SpdkDisk<'l>, SpdkAttachError> {{\n    \
             SpdkDisk::{name}(&host.0, &lock.0, registration, config, own, limits)\n}}\n"
        )
    };
    let attach_of = |source: &'static str| {
        let from = source
            .find("#[inline(always)]\npub(crate) fn attach<")
            .unwrap();
        let end = source[from..].find("\n}\n").unwrap() + "\n}\n".len();
        source[from..from + end].to_owned()
    };
    let (head, start) = ("attach_without_authority", "attach_qualification");
    let expected = match include_str!("binding.rs") == include_str!("binding_start.rs") {
        true => forward(start),
        false => forward(head),
    };
    assert_eq!(attach_of(include_str!("binding.rs")), expected);
    assert_eq!(attach_of(include_str!("binding_start.rs")), forward(start));
    for source in [include_str!("binding.rs"), include_str!("binding_start.rs")] {
        assert_eq!(source.matches("fn attach<").count(), 1);
    }
}

#[test]
fn the_authority_pair_of_the_head_form_is_the_gate_fixture_s_read_and_of_the_start_form_the_fixture_pair()
 {
    let stated = |body: &str| {
        format!(
            "pub(crate) fn authority_pair(authority: &crate::storage::ServingAuthority) -> Option<Pair> {{\n\
             {body}}}\n"
        )
    };
    let read = stated("    crate::storage::gate_fixture::token_pair(authority)\n");
    let fixture = stated("    let _ = authority;\n    Some(crate::storage::gate_fixture::own())\n");
    let pair_of = |source: &'static str| {
        let from = source.find("pub(crate) fn authority_pair(").unwrap();
        let end = source[from..].find("\n}\n").unwrap() + "\n}\n".len();
        source[from..from + end].to_owned()
    };
    let expected = match include_str!("binding.rs") == include_str!("binding_start.rs") {
        true => &fixture,
        false => &read,
    };
    assert_eq!(&pair_of(include_str!("binding.rs")), expected);
    assert_eq!(pair_of(include_str!("binding_start.rs")), fixture);
    for source in [include_str!("binding.rs"), include_str!("binding_start.rs")] {
        assert_eq!(source.matches("fn authority_pair(").count(), 1);
    }
}

fn group_entries(group: &str) -> Vec<&str> {
    let (mut depth, mut from, mut entries) = (0usize, 0usize, Vec::new());
    for (at, c) in group.char_indices() {
        match c {
            '}' if depth == 0 => {
                entries.push(&group[from..at]);
                return entries;
            }
            ',' if depth == 0 => {
                entries.push(&group[from..at]);
                from = at + 1;
            }
            '{' => depth += 1,
            '}' => depth -= 1,
            _ => {}
        }
    }
    entries.push(&group[from..]);
    entries
}

fn soak_names(text: &str) -> std::collections::BTreeSet<String> {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let ident = |text: &str| -> String { text.chars().take_while(|c| word(*c)).collect() };
    let mut named = std::collections::BTreeSet::new();
    let mut through = |path: &str| {
        let Some(rest) = path.strip_prefix("soak") else {
            return;
        };
        if rest.starts_with(word) {
            return;
        }
        let Some(rest) = rest.strip_prefix("::") else {
            named.insert("self".to_owned());
            return;
        };
        match rest.strip_prefix('{') {
            Some(group) => named.extend(group_entries(group).into_iter().map(str::trim).map(ident)),
            None => drop(named.insert(ident(rest))),
        }
    };
    for (at, _) in text.match_indices("crate::") {
        let rest = &text[at + "crate::".len()..];
        match rest.strip_prefix('{') {
            Some(group) => group_entries(group)
                .into_iter()
                .map(str::trim)
                .for_each(&mut through),
            None => through(rest),
        }
    }
    named.remove("");
    named
}

#[test]
fn the_soak_scan_reads_single_paths_and_brace_grouped_imports() {
    let names = |text: &str| soak_names(text).into_iter().collect::<Vec<_>>();
    let single = concat!("let dir = crate::", "soak::STORE_DIR;");
    assert_eq!(names(single), ["STORE_DIR"]);
    let grouped = concat!("use crate::", "soak::{Draw, read_step};");
    assert_eq!(names(grouped), ["Draw", "read_step"]);
    let spread = concat!(
        "use crate::",
        "soak::{\n    SoakFailure,\n    store::{Tenancy, Records},\n    format as soak_format,\n};"
    );
    assert_eq!(names(spread), ["SoakFailure", "format", "store"]);
    let module = concat!("use crate::", "soak::{self};");
    assert_eq!(names(module), ["self"]);
    let nested = concat!("use crate::", "{soak::Draw, storage::Volume};");
    assert_eq!(names(nested), ["Draw"]);
    let both = concat!(
        "use crate::",
        "{\n    native::Environment,\n    soak::{Records, draw as drawn},\n    storage::{Disk, Volume},\n};"
    );
    assert_eq!(names(both), ["Records", "draw"]);
    for whole in ["soak;", "soak as store;", "{soak, storage::Volume};"] {
        let whole = format!("use crate::{whole}\nlet drawn = soak::draw(lock, pair);");
        assert_eq!(names(&whole), ["self"], "{whole}");
    }
    let other = concat!("use crate::", "{soaked::Draw, storage::soak::Tenancy};");
    assert_eq!(names(other), Vec::<String>::new());
    let unclosed = concat!("use crate::", "{soak::Draw, storage::{Volume");
    assert_eq!(names(unclosed), ["Draw"]);
    let behind = concat!("return/**/r#\"\\\"#; let dir = crate::", "soak::STORE_DIR;");
    assert_eq!(
        names(&uncommented(behind, true)),
        ["STORE_DIR"],
        "a path behind a raw string that stands directly behind a block comment"
    );
}

/// In `cell`, a direct reference to an item of `HEAD_ONLY` belongs in a `head_form` macro body, a binding form or a file under `binding/`. The walk reads the binding cases as it reads every other file of the cell: the listed texts they hold stand in literals, which the walk blanks. The list holds the volume's `write_members`, `write_join`, `checkpoint_run`, `stage_unit_run` and `UnitDone::Written`; the watermark members `apart_units`, `read_units` and `spare_rights`; the attach shape and the queue grant, with the driver config's `queue_pairs` and the identify data's `queue` and `grant`; the platform's `lock_program`, with the arena's `platform` and the test platform's `LockProgram`; a path into the module `io2`; the crate's `DmaObserved`; the volume's `waiting_runs` and `ring`; the `Disk` methods `ring`, `submit_write_list` and `write_lane`; the gate double's `with_medium_open`; the host plan's `keeping`; the volume config's `best_fit` and `hold_full`; the suffix limits' `rest_ns`; the `Disk` methods `long_write`, `service_waits` and `statistics_handle`; the volume config's `payload_parts`, behind any receiver, and its `kept_bytes`; the crate's `KeptBytes` and `Rest` by their paths; the body checker's module and `HEADER_TAG_LEN`; the host plan's `tests`, `sizing` and `planned_shape` and the host's `config`; the owner's `MAINTAIN_PASS_` constants by their path; `History(`, a publication's refusal with its shortage; the volume's `cpus_tests`; the calls `seat_current`, `lend_ahead`, `certify_to`, `capture_key_pair`, `index_key_pair`, `invalidate_sparing`, `rest_until_certified` and `returning`; the members `lends_checked`, `rx_drawn` and `filling_slots`; and the simulated drive's `Unwind::Pushed`. The case reads the listed texts alone: a file that names an unlisted item the start commit lacks passes it, and only a build of the start form refuses that file. No text tells the two members `kind`, of the recorded NVMe entry and of the attach facts, from the cell's own `kind` members: they stand in no row, and a build of the start form is what holds them. The walk finds no listed item: outside the two binding files, the files under `binding/` and the bodies of `head_form`, no text of the cell names one, since a tree whose start form builds leaves no line out.
#[test]
fn the_run_s_volume_items_the_start_commit_lacks_stand_behind_the_binding_file() {
    let held = outside_head_form(concat!(
        "a();\nsuper::binding::head_form",
        "! { x.checkpoint_run(); { y(); } }\nb();\n"
    ));
    assert_eq!(held, "a();\nsuper::binding::\nb();\n");
    let body = |inside: &str| format!("super::binding::head_form{} {{ {inside} }}\n", '!');
    let correct = [
        body("let brace = \"}\"; x.checkpoint_run();"),
        body("let (open, close) = ('{', b'}'); x.stage_unit_run(run);"),
        body("let raw = r#\"}\"}\"#; /* } */ x.checkpoint_run(); // }\n"),
        "if values.write_join == 0 {}\n".to_owned(),
        "let said = \"// volume.write_join = join; x.checkpoint_run()\";\n".to_owned(),
        "// x.checkpoint_run()\n/* y.stage_unit_run( /* */ */ z();\n".to_owned(),
        "fn lent<'a>(held: &'a str) -> &'a str { held }\n".to_owned(),
        body("return/* note */r#\"a\"}\"#;"),
    ];
    for source in correct {
        assert_eq!(head_only(&source), [""; 0], "{source}");
    }
    let direct = [
        ("values.write_join = 4096;\n".to_owned(), ".write_join ="),
        (
            "let members = report.write_members;\n".to_owned(),
            ".write_members",
        ),
        (
            "let slashes = \"//\"; x.checkpoint_run();\n".to_owned(),
            ".checkpoint_run()",
        ),
        (
            "let quote = '\"'; x.stage_unit_run(run);\n".to_owned(),
            ".stage_unit_run(",
        ),
        (
            body("let brace = \"}\";") + "x.checkpoint_run();\n",
            ".checkpoint_run()",
        ),
        (
            "return/**/r#\"\\\"#; x.checkpoint_run();\n".to_owned(),
            ".checkpoint_run()",
        ),
        (
            "let marks = VolumeWatermarks { apart_units: 1, ..held };\n".to_owned(),
            "apart_units:",
        ),
        (
            "let marks = VolumeWatermarks { read_units: 1, ..held };\n".to_owned(),
            "read_units:",
        ),
        (
            "let marks = VolumeWatermarks { spare_rights: 1, ..held };\n".to_owned(),
            "spare_rights:",
        ),
        (
            "let shape = crate::storage::AttachShape { ..held };\n".to_owned(),
            "AttachShape",
        ),
        (
            "let grant: Option<crate::storage::QueueGrant> = None;\n".to_owned(),
            "QueueGrant",
        ),
        (
            "let config = SpdkConfig { queue_pairs: 2, ..held };\n".to_owned(),
            "queue_pairs:",
        ),
        (
            "let pairs = config.queue_pairs;\n".to_owned(),
            ".queue_pairs",
        ),
        (
            "let locked = platform.lock_program();\n".to_owned(),
            ".lock_program(",
        ),
        (
            "let locks = log.calls(Call::LockProgram).len();\n".to_owned(),
            "LockProgram",
        ),
        (
            "use super::super::io2::tenure_tests::acquired_once_free;\n".to_owned(),
            "io2::",
        ),
        (
            "let queue = facts.identify.queue();\n".to_owned(),
            ".queue()",
        ),
        (
            "facts.identify.grant(granted);\n".to_owned(),
            "identify.grant(",
        ),
        (
            "let platform = arena.platform();\n".to_owned(),
            "arena.platform()",
        ),
        (
            "let platform = rig.arena().platform();\n".to_owned(),
            "arena().platform()",
        ),
        (
            "let read = crate::native::DmaObserved::read(&host.0);\n".to_owned(),
            "DmaObserved",
        ),
        (
            "let spent = self.volume.waiting_runs() == 0;\n".to_owned(),
            ".waiting_runs()",
        ),
        (
            "let limits = SuffixLimits { rest_ns: 50_000_000, ..held };\n".to_owned(),
            "rest_ns:",
        ),
        ("self.volume.ring();\n".to_owned(), ".ring()"),
        ("fn ring(&mut self) -> u32 { 0 }\n".to_owned(), "fn ring(&"),
        (
            "let refused = unsafe { capped.submit_write_list(token, device, &pieces) };\n"
                .to_owned(),
            "submit_write_list",
        ),
        ("self.disk.write_lane(lane);\n".to_owned(), "write_lane"),
        (
            "let open = disk.with_medium_open();\n".to_owned(),
            "with_medium_open",
        ),
        (
            "let kept = crate::host::plan::keeping(config, validated, &index, total).1;\n"
                .to_owned(),
            "plan::keeping",
        ),
        ("let fit = volume.best_fit;\n".to_owned(), "volume.best_fit"),
        ("volume.hold_full = true;\n".to_owned(), "volume.hold_full"),
        (
            "let long = self.disk.long_write();\n".to_owned(),
            "long_write",
        ),
        (
            "fn service_waits(&self) -> bool { self.disk.service_waits() }\n".to_owned(),
            "service_waits",
        ),
        (
            "let handle = self.disk.statistics_handle();\n".to_owned(),
            "statistics_handle",
        ),
        (
            "volume.payload_parts = parts;\n".to_owned(),
            ".payload_parts",
        ),
        (
            "let parts = config.volume().payload_parts;\n".to_owned(),
            ".payload_parts",
        ),
        (
            "volume.kept_bytes = bytes;\n".to_owned(),
            "volume.kept_bytes",
        ),
        (
            "let none = crate::storage::KeptBytes::NONE;\n".to_owned(),
            "storage::KeptBytes",
        ),
        (
            "use crate::net::body_check::{Checkers, Held, Job};\n".to_owned(),
            "net::body_check",
        ),
        (
            "const BODY_AT: usize = HEADER_LEN + HEADER_TAG_LEN;\n".to_owned(),
            "HEADER_TAG_LEN",
        ),
        (
            "let rest = crate::storage::Rest::NONE;\n".to_owned(),
            "storage::Rest",
        ),
        (
            "let _memory = crate::host::plan::tests::holding_mib(350);\n".to_owned(),
            "plan::tests::",
        ),
        (
            "use crate::host::plan::sizing::Sizing;\n".to_owned(),
            "plan::sizing",
        ),
        (
            "let (kind, shape) = crate::host::plan::planned_shape(word);\n".to_owned(),
            "plan::planned_shape",
        ),
        (
            "use crate::host::config::ENGINE_BYTES;\n".to_owned(),
            "host::config",
        ),
        (
            "let turns = crate::net::MAINTAIN_PASS_TURNS;\n".to_owned(),
            "net::MAINTAIN_PASS_",
        ),
        (
            "Err(FillPublishError::History(_)) => declined(),\n".to_owned(),
            "History(",
        ),
        (
            "use crate::storage::volume::cpus_tests::policy;\n".to_owned(),
            "cpus_tests",
        ),
        (
            "let seated = set.seat_current();\n".to_owned(),
            ".seat_current(",
        ),
        ("volume.lend_ahead(true);\n".to_owned(), ".lend_ahead("),
        ("volume.certify_to(0);\n".to_owned(), ".certify_to("),
        (
            "let pair = storage.capture_key_pair();\n".to_owned(),
            ".capture_key_pair(",
        ),
        (
            "let stated = storage.index_key_pair();\n".to_owned(),
            ".index_key_pair(",
        ),
        (
            "let checked = volume.counters().lends_checked;\n".to_owned(),
            ".lends_checked",
        ),
        (
            "let ended = storage.invalidate_sparing(&key, reads, tries, &mut budget);\n".to_owned(),
            ".invalidate_sparing(",
        ),
        (
            "let rested = storage.rest_until_certified(rest);\n".to_owned(),
            ".rest_until_certified(",
        ),
        (
            "let drawn = datagrams.rx_drawn();\n".to_owned(),
            ".rx_drawn",
        ),
        (
            "let slots = domain.filling_slots;\n".to_owned(),
            ".filling_slots",
        ),
        (
            "control.unwind_next(Some(Unwind::Pushed));\n".to_owned(),
            "Unwind::Pushed",
        ),
        ("storage.platform.returning();\n".to_owned(), ".returning()"),
    ];
    for (source, item) in direct {
        assert_eq!(head_only(&source), [item], "{source}");
    }
    let own = ["binding.rs", "binding_start.rs"];
    let scanned: Vec<(String, String)> = cell_sources()
        .into_iter()
        .filter(|(name, _)| !own.contains(&name.as_str()) && !name.starts_with("binding/"))
        .collect();
    assert!(scanned.len() > 40, "{}", scanned.len());
    let cases = scanned.iter().any(|(name, _)| name == "binding_tests.rs");
    assert!(cases, "the walk reads the binding cases");
    for directory in ["owner_tests/", "measure/"] {
        let read = scanned.iter().any(|(name, _)| name.starts_with(directory));
        assert!(read, "{directory}: the walk reads each subdirectory");
    }
    let mut named = Vec::new();
    for (name, text) in &scanned {
        let found = head_only(text).into_iter();
        named.extend(found.map(|item| format!("{name}: {item}")));
    }
    // The walk finds no listed item outside the bodies of `head_form`, in the files it reads: a tree whose start form builds leaves no line out.
    named.sort_unstable();
    assert_eq!(named, [""; 0]);
    let head_form = include_str!("binding.rs") != include_str!("binding_start.rs");
    let (head, start) = (
        uncommented(include_str!("binding.rs"), false),
        uncommented(include_str!("binding_start.rs"), false),
    );
    let forward = "volume.write_join = join;";
    let control = format!("// {forward}\n/* {forward}\n/* */ */\nkept();\n");
    let control = uncommented(&control, false);
    assert_eq!(control.trim(), "kept();", "a forward in a comment");
    let quoted = format!("let slashes = \"//\"; {forward} let star = \"/*\";\n");
    assert_eq!(
        uncommented(&quoted, false),
        quoted,
        "a forward between two string literals"
    );
    for item in [
        forward,
        "volume.checkpoint_run()",
        "volume.stage_unit_run(",
        "UnitDone::Written { slot, unit, count }",
        "(report.writes_submitted, report.write_members)",
        "apart_units: u64::MAX,",
        "read_units: 0,",
        "spare_rights: 0,",
        "let pairs = entry.map(|entry| AttachShape::queue_pairs(entry.kind));",
        "facts.identify.queue()?,",
        "(io, queue.pairs < requested)",
        "if let Err(unlocked) = arena.platform().lock_program() {",
        "use super::super::io2::tenure_tests::{acquired_once_free, lifecycle_once_free};",
        "let observed = DmaObserved::read(&host.0);",
        "queue_pairs: pairs.unwrap_or(super::super::CONFIG.queue_pairs),",
        "volume.waiting_runs()",
        "unsafe { self.disk.submit_write_list(token, device, pieces) }",
        "self.disk.ring()",
        "self.disk.write_lane(lane);",
        "fn ring(&mut self) -> u32 {",
        "rest_ns: 50_000_000,",
        "(volume.best_fit, volume.hold_full) = (best_fit, hold_full);",
        "let row = crate::storage::AttachShape::named(kind);",
        "crate::host::plan::keeping(config, validated, index, total).1",
        "self.disk.long_write()",
        "self.disk.service_waits()",
        "self.disk.statistics_handle()",
        "volume.payload_parts = parts;",
        "pub(crate) use super::arrival::{Arrival, Buffers, over as arrival_over};",
        "pub(crate) use crate::storage::KeptBytes;",
        "pub(crate) use crate::storage::Rest;",
        "crate::net::MAINTAIN_PASS_TURNS,",
        "pub(crate) const UNMAPPED: DeviceKind = crate::storage::AttachShape::UNMAPPED;",
        "matches!(error, crate::storage::FillPublishError::History(_))",
        "volume.kept_bytes = bytes;",
        "crate::host::plan::tests::holding_mib(mib)",
        "volume.counters().lends_checked",
        "storage.invalidate_sparing(key, spares, tries, budget)",
        "set.seat_current()",
        "volume.lend_ahead(true);",
        "volume.certify_to(0);",
        "if let Some(pair) = storage.capture_key_pair() {",
        "storage.platform.returning();",
        "arena.platform().returning();",
        "storage.rest_until_certified(rest)",
        "domain.short()",
        "domain.filling_slots",
    ] {
        assert_eq!(head.contains(item), head_form, "{item}");
        assert!(!start.contains(item), "{item}");
    }
}

const HEAD_ONLY: [&str; 60] = [
    ".write_members",
    ".write_join =",
    "volume.write_join",
    "volume().write_join",
    ".checkpoint_run()",
    ".stage_unit_run(",
    "UnitDone::Written {",
    "apart_units:",
    "read_units:",
    "spare_rights:",
    "AttachShape",
    "QueueGrant",
    "queue_pairs:",
    ".queue_pairs",
    ".lock_program(",
    "LockProgram",
    "io2::",
    ".queue()",
    "identify.grant(",
    "arena.platform()",
    "arena().platform()",
    "DmaObserved",
    ".waiting_runs()",
    "rest_ns:",
    ".ring()",
    "fn ring(&",
    "submit_write_list",
    "write_lane",
    "with_medium_open",
    "plan::keeping",
    "volume.best_fit",
    "volume.hold_full",
    "long_write",
    "service_waits",
    "statistics_handle",
    ".payload_parts",
    "volume.kept_bytes",
    "storage::KeptBytes",
    "net::body_check",
    "HEADER_TAG_LEN",
    "storage::Rest",
    "plan::tests::",
    "plan::sizing",
    "plan::planned_shape",
    "host::config",
    "net::MAINTAIN_PASS_",
    "History(",
    "cpus_tests",
    ".seat_current(",
    ".lend_ahead(",
    ".certify_to(",
    ".capture_key_pair(",
    ".index_key_pair(",
    ".lends_checked",
    ".invalidate_sparing(",
    ".rest_until_certified(",
    ".rx_drawn",
    ".filling_slots",
    "Unwind::Pushed",
    ".returning()",
];

/// `head_only` returns the `HEAD_ONLY` items in `source` outside comments, literal text and `head_form` bodies. An item that ends in ` =` counts as an assignment unless a second `=` follows it.
fn head_only(source: &str) -> Vec<&'static str> {
    let text = outside_head_form(&uncommented(source, true));
    let names = |item: &&str| {
        let assigns = |at: usize| !text[at + item.len()..].starts_with('=');
        let mut places = text.match_indices(*item).map(|(at, _)| at);
        places.any(|at| !item.ends_with(" =") || assigns(at))
    };
    HEAD_ONLY.into_iter().filter(names).collect()
}

/// `outside_head_form` counts braces to find the end of each `head_form` body. Callers must supply text in which every brace is a token.
fn outside_head_form(text: &str) -> String {
    let opening = concat!("head_form", "! {");
    let (mut kept, mut rest) = (String::new(), text);
    while let Some(at) = rest.find(opening) {
        kept.push_str(&rest[..at]);
        let body = &rest[at + opening.len() - 1..];
        let mut depth = 0_i32;
        let end = body.char_indices().find(|&(_, c)| {
            depth += i32::from(c == '{') - i32::from(c == '}');
            c == '}' && depth == 0
        });
        let end = end.map(|(at, _)| at + 1).expect("a head_form body closes");
        rest = &body[end..];
    }
    kept.push_str(rest);
    kept
}

/// `cell_sources` pairs source text with paths relative to the `cell` directory, including paths in subdirectories.
fn cell_sources() -> Vec<(String, String)> {
    use std::io::Read;
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;
    const ENTRIES: usize = 1024;
    const BYTES: u64 = 4 << 20;
    let open = |path: &std::path::Path, flags: i32| {
        let mut options = std::fs::OpenOptions::new();
        options.read(true).custom_flags(libc::O_NOFOLLOW | flags);
        options.open(path)
    };
    let cell = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/storage/device/spdk/hardware_tests/cell");
    let root = open(&cell, libc::O_DIRECTORY).expect("the cell's directory");
    let (mut held, mut sources, mut seen) = (vec![(String::new(), root)], Vec::new(), 0);
    while let Some((prefix, directory)) = held.pop() {
        let through = format!("/proc/self/fd/{}", directory.as_raw_fd());
        let through = std::path::Path::new(&through);
        for entry in std::fs::read_dir(through).unwrap() {
            seen += 1;
            assert!(seen <= ENTRIES, "above {ENTRIES} entries");
            let entry = entry.unwrap();
            let name = entry.file_name().into_string().expect("a UTF-8 name");
            let (kind, path) = (entry.file_type().unwrap(), through.join(&name));
            let name = format!("{prefix}{name}");
            assert!(!kind.is_symlink(), "{name}: a symbolic link");
            if kind.is_dir() {
                let below = open(&path, libc::O_DIRECTORY);
                held.push((format!("{name}/"), below.expect("a subdirectory")));
            } else if name.ends_with(".rs") {
                let file = open(&path, libc::O_NONBLOCK).expect("a source");
                let stated = file.metadata().unwrap();
                let regular = stated.is_file() && stated.len() <= BYTES;
                assert!(regular, "{name}: no regular file of at most {BYTES} bytes");
                let mut text = String::new();
                file.take(BYTES + 1).read_to_string(&mut text).unwrap();
                assert!(text.len() as u64 <= BYTES, "{name}: above {BYTES} bytes");
                sources.push((name, text));
            }
        }
    }
    sources.sort();
    sources
}

/// `uncommented` strips line comments and nested block comments, and keeps `//` and `/*` inside a string or character literal as the literal's text. With `blank` set it also drops the text between each literal's quotes.
fn uncommented(source: &str, blank: bool) -> String {
    let (mut code, mut rest, mut depth) = (String::new(), source, 0_usize);
    while let Some(next) = rest.chars().next() {
        let before = source[..source.len() - rest.len()].chars().next_back();
        let taken = if rest.starts_with("/*") {
            depth += 1;
            2
        } else if depth > 0 {
            let closes = rest.starts_with("*/");
            depth -= usize::from(closes);
            if closes { 2 } else { next.len_utf8() }
        } else if rest.starts_with("//") {
            rest.find('\n').unwrap_or(rest.len())
        } else if let Some((open, len, close)) = literal(rest, before) {
            let kept = if blank { open } else { len - close };
            code.push_str(&rest[..kept]);
            code.push_str(&rest[len - close..len]);
            len
        } else {
            code.push(next);
            next.len_utf8()
        };
        rest = &rest[taken..];
    }
    code
}

/// For a string or character literal at the start of `rest`, `literal` returns three byte counts: opening delimiter length (through the quote), total literal length, and closing delimiter length. `literal` recognizes `b`, `c`, or `r` as a prefix only at an identifier boundary, determined by the preceding character `before`.
fn literal(rest: &str, before: Option<char>) -> Option<(usize, usize, usize)> {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let prefixes = ["br", "cr", "b", "c", "r"].into_iter();
    let mut lens = (prefixes.filter(|prefix| rest.starts_with(prefix))).map(str::len);
    let prefix = match before.is_some_and(word) {
        true => 0,
        false => lens.next().unwrap_or(0),
    };
    let raw = rest[..prefix].ends_with('r');
    let hashes = rest[prefix..].bytes().take_while(|byte| *byte == b'#');
    let hashes = if raw { hashes.count() } else { 0 };
    let open = prefix + hashes + 1;
    let quote = rest[prefix + hashes..].chars().next()?;
    if raw && quote == '"' {
        let closing = format!("\"{}", "#".repeat(hashes));
        let end = rest[open..].find(&closing).map(|at| open + at);
        return Some(match end {
            Some(end) => (open, end + closing.len(), closing.len()),
            None => (open, rest.len(), 0),
        });
    }
    if raw || !matches!(quote, '"' | '\'') {
        return None;
    }
    let mut inside = rest[open..].char_indices();
    if quote == '\'' {
        let (_, first) = inside.clone().next()?;
        let closed = rest[open + first.len_utf8()..].starts_with('\'');
        if first != '\\' {
            return closed.then_some((open, open + first.len_utf8() + 1, 1));
        }
    }
    let mut escaped = false;
    let end = inside.find(|&(_, c)| {
        let ends = !escaped && c == quote;
        escaped = !escaped && c == '\\';
        ends
    });
    Some(match end {
        Some((at, _)) => (open, open + at + 1, 1),
        None => (open, rest.len(), 0),
    })
}

/// Shared executor files may reference `crate::soak::STORE_DIR` and `crate::soak::SoakFailure` directly.
#[test]
fn the_soak_items_the_start_commit_lacks_stand_behind_the_binding_file() {
    const ROWS: [&str; 13] = [
        "Draw",
        "draw",
        "Tenancy",
        "Records",
        "Reach",
        "read_step",
        "format",
        "begin_replay",
        "window_open",
        "head_form",
        "forward_single_reach",
        "forward_write_list",
        "dry_ring",
    ];
    const MACROS: [&str; 5] = [
        "head_form",
        "forward_single_reach",
        "forward_write_list",
        "dry_ring",
        "refusal_cases",
    ];
    let mut named = std::collections::BTreeSet::new();
    let mut head_forms = std::collections::BTreeMap::new();
    let sources = cell_sources();
    for (name, text) in &sources {
        let form = ["binding.rs", "binding_start.rs"];
        if form.contains(&name.as_str()) || name.starts_with("binding/") {
            continue;
        }
        let uses = text.matches(concat!("head_form", "!")).count();
        if uses > 0 {
            head_forms.insert(name.clone(), uses);
        }
        named.extend(soak_names(&outside_head_form(&uncommented(text, true))));
    }
    let reach = sources
        .iter()
        .find(|(name, _)| name == "owner_tests/reach.rs");
    let reach = reach
        .map(|(_, text)| text.as_str())
        .expect("the reach cases");
    let held: std::collections::BTreeSet<String> =
        ["STORE_DIR", "SoakFailure"].map(str::to_owned).into();
    assert!(named.is_subset(&held), "{named:?}");
    let expected: std::collections::BTreeMap<String, usize> = [
        ("ahead.rs".to_owned(), 1),
        ("arrival.rs".to_owned(), 1),
        ("arrival_tests.rs".to_owned(), 2),
        ("binding_tests.rs".to_owned(), 2),
        ("clocked_tests.rs".to_owned(), 1),
        ("commands_tests.rs".to_owned(), 1),
        ("commands_tests/replaced.rs".to_owned(), 1),
        ("composition_tests.rs".to_owned(), 1),
        ("counted.rs".to_owned(), 1),
        ("device.rs".to_owned(), 1),
        ("device_tests.rs".to_owned(), 6),
        ("exercise_tests.rs".to_owned(), 1),
        ("holds_tests/gone.rs".to_owned(), 1),
        ("journal_tests.rs".to_owned(), 1),
        ("lent.rs".to_owned(), 1),
        ("loads_tests.rs".to_owned(), 2),
        ("measure.rs".to_owned(), 4),
        ("measure_steps_tests.rs".to_owned(), 2),
        ("measure_tests.rs".to_owned(), 5),
        ("memory.rs".to_owned(), 1),
        ("memory_tests.rs".to_owned(), 1),
        ("merge_tests.rs".to_owned(), 2),
        ("owner_tests.rs".to_owned(), 9),
        ("owner_tests/program_lock.rs".to_owned(), 1),
        ("owner_tests/reach.rs".to_owned(), 1),
        ("owners.rs".to_owned(), 1),
        ("owners_tests.rs".to_owned(), 1),
        ("peer.rs".to_owned(), 1),
        ("peer_tests.rs".to_owned(), 1),
        ("phases.rs".to_owned(), 1),
        ("phases_tests.rs".to_owned(), 7),
        ("plan_tests/composed/fragments_tests.rs".to_owned(), 2),
        ("plan_tests/composed/measure_tests.rs".to_owned(), 4),
        ("plan_tests/composed/rig_tests.rs".to_owned(), 1),
        ("plan_tests/composed/run_tests.rs".to_owned(), 2),
        ("plan_tests/composed/standing_tests.rs".to_owned(), 5),
        ("plan_tests/composed/turn_tests.rs".to_owned(), 19),
        ("plan_tests/composed/young_tests.rs".to_owned(), 2),
        ("replace_tests/act.rs".to_owned(), 1),
        ("returned_tests.rs".to_owned(), 1),
        ("rules_tests.rs".to_owned(), 2),
        ("seconds_tests.rs".to_owned(), 1),
        ("shape_tests.rs".to_owned(), 5),
        ("shipped.rs".to_owned(), 1),
        ("shipped_ebs_tests.rs".to_owned(), 1),
        ("shipped_hdd_tests.rs".to_owned(), 1),
        ("shipped_tests.rs".to_owned(), 1),
        ("sim.rs".to_owned(), 1),
        ("volumes_tests.rs".to_owned(), 1),
    ]
    .into();
    assert_eq!(head_forms, expected, "the uses of the head form's macro");
    let opening = concat!("super::super::binding::head_form", "! {\n");
    assert!(reach.starts_with(opening));
    let body = reach.trim_end();
    let mut depth = 0_i32;
    let closing = body.char_indices().find(|&(_, c)| {
        depth += i32::from(c == '{') - i32::from(c == '}');
        c == '}' && depth == 0
    });
    let end = closing.map(|(at, _)| at + 1);
    assert_eq!(end, Some(body.len()), "the macro's brace ends the file");
    let module = |line: &str| line.trim_start().starts_with("mod ");
    assert!(!reach.lines().any(module), "the macro holds no module line");
    for source in [include_str!("binding.rs"), include_str!("binding_start.rs")] {
        assert_eq!(source.matches("macro_rules!").count(), MACROS.len());
        for name in MACROS {
            assert_eq!(
                source.matches(&format!("macro_rules! {name} {{")).count(),
                1,
                "{name}"
            );
        }
    }
    let recipe = include_str!("start-commit-recipe.md");
    for row in ROWS {
        for source in [include_str!("binding.rs"), include_str!("binding_start.rs")] {
            assert!(source.contains(row), "{row}");
        }
        assert!(recipe.contains(&format!("`{row}")), "{row}");
    }
}

/// Callers strip comments and literal contents from `code`. After removing whitespace, `direct_child_starts` reports `ExactChild::spawn` and `ExactChild::spawn_under` references that violate the call contract: the last argument must be `&[]`, be the whole call `child_env(..).as_slice()` with or without the prefix `super::tools_tests::`, or name a local whose `let` initializer contains `child_env(`. The local's `let` is the last one ahead of the call whose block is still open at the call. Local references may include a leading `&` and a trailing `.as_slice()`.
fn direct_child_starts(code: &str) -> Vec<String> {
    let code: String = code.chars().filter(|c| !c.is_whitespace()).collect();
    let name = concat!("ExactChild", "::spawn");
    let (mut direct, mut from) = (Vec::new(), 0);
    while let Some(found) = code[from..].find(name) {
        let at = from + found;
        let call = &code[at..];
        let behind = &call[name.len()..];
        let behind = behind.strip_prefix("_under").unwrap_or(behind);
        let head = call.len() - behind.len();
        let (mut depth, mut start, mut arguments, mut end) = (0_i32, 1, Vec::new(), None);
        for (at, c) in behind.char_indices() {
            depth += i32::from("([{".contains(c)) - i32::from(")]}".contains(c));
            if depth == 0 || (depth == 1 && c == ',') {
                arguments.push(&behind[start.min(at)..at]);
                start = at + 1;
            }
            if depth == 0 {
                end = Some(at);
                break;
            }
        }
        let bound = |env: &str| {
            let local = env.strip_prefix('&').unwrap_or(env);
            let local = local.strip_suffix(".as_slice()").unwrap_or(local);
            let named = !local.is_empty() && local.chars().all(|c| c.is_alphanumeric() || c == '_');
            let binding = format!("let{local}=");
            let mut ahead = code[..at].rfind(&binding).filter(|_| named);
            while let Some(last) = ahead {
                let value = &code[last + binding.len()..at];
                let mut depth = 0_i32;
                let open = value.chars().all(|c| {
                    depth += i32::from(c == '{') - i32::from(c == '}');
                    depth >= 0
                });
                if open {
                    let value = value.split(';').next().unwrap_or(value);
                    return value.contains("child_env(");
                }
                ahead = code[..last].rfind(&binding);
            }
            false
        };
        let adapted = |env: &str| {
            let call = env.strip_prefix("super::tools_tests::").unwrap_or(env);
            let inner = call.strip_prefix("child_env(");
            let inner = inner.and_then(|rest| rest.strip_suffix(").as_slice()"));
            let mut depth = 0_i32;
            inner.is_some_and(|inner| {
                let open = inner.chars().all(|c| {
                    depth += i32::from("([{".contains(c)) - i32::from(")]}".contains(c));
                    depth >= 0
                });
                open && depth == 0
            })
        };
        let env = arguments.iter().rev().find(|argument| !argument.is_empty());
        let called = behind.starts_with('(') && end.is_some();
        let through = env.is_some_and(|env| *env == "&[]" || adapted(env) || bound(env));
        if !(called && through) {
            let shown = end.map_or(call.len(), |end| head + end + 1);
            direct.push(call[..shown].to_owned());
        }
        from = at + name.len();
    }
    direct
}

#[test]
fn each_child_a_shared_file_of_the_cell_starts_takes_its_environment_through_child_env() {
    let rows: [(&str, &[&str]); 21] = [
        ("let child = ExactChild::spawn(ID, &[]).unwrap();", &[]),
        ("ExactChild::spawn(id, child_env(env).as_slice())", &[]),
        (
            "ExactChild::spawn_under(program, &WORDS, id, super::tools_tests::child_env(&env).as_slice(),\n)",
            &[],
        ),
        (
            "let env = super::tools_tests::child_env(env.as_slice());\nlet child = ExactChild::spawn_under(program, &WORDS, id, env.as_slice());",
            &[],
        ),
        (
            "let inherited = child_env(&inherited); ExactChild::spawn(CASE, &inherited)",
            &[],
        ),
        (
            "let env = given; ExactChild::spawn(id, env.as_slice())",
            &["ExactChild::spawn(id,env.as_slice())"],
        ),
        (
            "let env = child_env(&given); let env = other; ExactChild::spawn(id, &env)",
            &["ExactChild::spawn(id,&env)"],
        ),
        (
            "crate::exact_child::ExactChild::spawn(id, env).unwrap()",
            &["ExactChild::spawn(id,env)"],
        ),
        (
            "ExactChild::spawn(child_env(id), &inherited)",
            &["ExactChild::spawn(child_env(id),&inherited)"],
        ),
        (
            "ExactChild::spawn_under(program, &[], id, env.as_slice())",
            &["ExactChild::spawn_under(program,&[],id,env.as_slice())"],
        ),
        (
            "ExactChild::\n    spawn(pair(id, &[]), env)",
            &["ExactChild::spawn(pair(id,&[]),env)"],
        ),
        ("let start = ExactChild::spawn;", &["ExactChild::spawn;"]),
        (
            "ExactChild::spawn(a, &[]); ExactChild::spawn(b, c)",
            &["ExactChild::spawn(b,c)"],
        ),
        (
            "fn a() { let env = child_env(&given); } fn b() { ExactChild::spawn(id, &env) }",
            &["ExactChild::spawn(id,&env)"],
        ),
        (
            "{ let env = child_env(&given); } ExactChild::spawn(id, &env)",
            &["ExactChild::spawn(id,&env)"],
        ),
        (
            "let env = child_env(&given); { let env = other; } ExactChild::spawn(id, &env)",
            &[],
        ),
        (
            "ExactChild::spawn(id, my_child_env(env).as_slice())",
            &["ExactChild::spawn(id,my_child_env(env).as_slice())"],
        ),
        (
            "ExactChild::spawn(id, { child_env(env); raw })",
            &["ExactChild::spawn(id,{child_env(env);raw})"],
        ),
        (
            "ExactChild::spawn(id, child_env(a).into_iter().chain(raw).collect::<Vec<_>>().as_slice())",
            &[
                "ExactChild::spawn(id,child_env(a).into_iter().chain(raw).collect::<Vec<_>>().as_slice())",
            ],
        ),
        (
            "ExactChild::spawn_under(program, &WORDS, id, child_env(env).iter().as_slice())",
            &["ExactChild::spawn_under(program,&WORDS,id,child_env(env).iter().as_slice())"],
        ),
        (
            "ExactChild::spawn_under(program, &WORDS, id, other::child_env(env).as_slice())",
            &["ExactChild::spawn_under(program,&WORDS,id,other::child_env(env).as_slice())"],
        ),
    ];
    for (code, direct) in rows {
        assert_eq!(direct_child_starts(code), direct, "{code}");
    }
    let mut direct = Vec::new();
    for (name, text) in cell_sources() {
        let form = ["binding.rs", "binding_start.rs"];
        if form.contains(&name.as_str()) || name.starts_with("binding/") {
            continue;
        }
        let code = outside_head_form(&uncommented(&text, true));
        let found = direct_child_starts(&code).into_iter();
        direct.extend(found.map(|call| format!("{name}: {call}")));
    }
    assert_eq!(direct, Vec::<String>::new());
}

fn record_names(source: &str) -> std::collections::BTreeSet<String> {
    let tokens = crate::oracle::guard_tests::tokens(source);
    let path = [concat!("rec", "ords"), "::"];
    let mut named = std::collections::BTreeSet::new();
    for at in 0..tokens.len() {
        if !tokens[at..].starts_with(&path) {
            continue;
        }
        let rest = &tokens[at + path.len()..];
        if rest.first() != Some(&"{") {
            named.extend(rest.first().map(|name| (*name).to_owned()));
            continue;
        }
        let (mut depth, mut leads) = (0_usize, true);
        for &token in &rest[1..] {
            match token {
                "{" => depth += 1,
                "}" if depth == 0 => break,
                "}" => depth -= 1,
                "," if depth == 0 => leads = true,
                name if depth == 0 && leads => {
                    named.insert(name.to_owned());
                    leads = false;
                }
                _ => {}
            }
        }
    }
    named.remove("self");
    named
}

fn top_items(source: &str) -> std::collections::BTreeSet<String> {
    const KINDS: [&str; 9] = [
        "struct", "enum", "union", "const", "static", "fn", "type", "trait", "mod",
    ];
    let tokens = crate::oracle::guard_tests::tokens(source);
    let mut held = std::collections::BTreeSet::new();
    let (mut depth, mut at) = (0_usize, 0);
    while at < tokens.len() {
        let ahead = tokens[..at]
            .iter()
            .rposition(|token| !["const", "unsafe", "async", "extern", "\"\""].contains(token));
        let ahead = ahead.map_or(&tokens[..0], |last| &tokens[..=last]);
        let public = ahead.ends_with(&["pub"]) || ahead.ends_with(&["pub", "(", "crate", ")"]);
        match tokens[at] {
            "{" | "(" | "[" => depth += 1,
            "}" | ")" | "]" => depth = depth.saturating_sub(1),
            kind if depth == 0 && public && KINDS.contains(&kind) => {
                let name = tokens[at + 1..]
                    .iter()
                    .find(|token| !["fn", "unsafe", "async", "extern", "\"\""].contains(*token));
                held.extend(name.map(|name| (*name).to_owned()));
            }
            "use" if depth == 0 && public => {
                let mut last = None;
                for &token in &tokens[at + 1..] {
                    at += 1;
                    match token {
                        ";" | "," | "}" => held.extend(last.take().map(str::to_owned)),
                        "{" | "::" | "as" => {}
                        name => last = Some(name),
                    }
                    if token == ";" {
                        break;
                    }
                }
            }
            _ => {}
        }
        at += 1;
    }
    held
}

#[test]
fn the_record_items_that_the_shared_files_name_are_items_of_the_start_commit() {
    let names = |text: &str| record_names(text).into_iter().collect::<Vec<_>>();
    let single = concat!("let cap = crate::failover::rec", "ords::ATTEMPTS_MAX;");
    assert_eq!(names(single), ["ATTEMPTS_MAX"]);
    let grouped = concat!(
        "use crate::failover::rec",
        "ords::{\n    Ancestry, Layout as Laid, self,\n    nested::{Inner, Other},\n    slot_units,\n};"
    );
    assert_eq!(
        names(grouped),
        ["Ancestry", "Layout", "nested", "slot_units"]
    );
    let apart = concat!(
        "use crate::failover::rec",
        "ords;\nlet r = rec",
        "ords::Reach::Shared;"
    );
    assert_eq!(names(apart), ["Reach"]);
    let other = concat!(
        "// rec",
        "ords::Hidden\nlet text = \"rec",
        "ords::Quoted\"; recorded::Step;"
    );
    assert_eq!(names(other), Vec::<String>::new());
    let items = top_items(concat!(
        "pub use crate::failover::bounds::{MAX_REGISTRANTS, Bounds as Held};\n",
        "use crate::net::ownership::Shard;\n",
        "pub(crate) use super::flip::volume_state;\n",
        "pub const ATTEMPTS_MAX: u32 = 64;\n",
        "pub struct Layout { pub slots: u32 }\n",
        "impl Layout { pub const fn inner(&self) -> u32 { fn local() {} self.slots } }\n",
        "pub const fn slot_units(slots: u32) -> u64 { 0 }\n",
        "pub enum Reach { Shared }\n",
        "pub(crate) const unsafe fn held() {}\n",
        "fn private() {}\n",
        "const fn private_const() {}\n",
        "pub(super) fn of_the_parent() {}\n",
        "pub(in crate::failover) struct OfTheTree;\n",
        "struct Private;\n",
        "mod tests { struct Hidden; }\n",
    ));
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    assert_eq!(
        items,
        [
            "ATTEMPTS_MAX",
            "Held",
            "Layout",
            "MAX_REGISTRANTS",
            "Reach",
            "held",
            "slot_units",
            "volume_state",
        ]
    );
    let cell = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/storage/device/spdk/hardware_tests/cell");
    let mut tree = Vec::new();
    crate::oracle::guard_tests::sources(&cell, &cell, &mut tree);
    let forms = ["binding.rs", "binding_start.rs"];
    let head = [
        "counted.rs",
        "lent.rs",
        "owners.rs",
        "owners_tests.rs",
        "shipped.rs",
        "shipped_tests.rs",
        "shipped_ebs_tests.rs",
        "shipped_hdd_tests.rs",
    ];
    tree.retain(|(path, _)| {
        let alone = forms.contains(&path.as_str()) || head.contains(&path.as_str());
        !alone && !path.starts_with("binding/")
    });
    for read in ["owner.rs", "binding_tests.rs", "owner_tests/reach.rs"] {
        let found = tree.iter().filter(|(path, _)| path == read).count();
        assert_eq!(found, 1, "premise: the scan reads {read}");
    }
    let named_in = |files: &[(String, String)]| -> Vec<(String, String)> {
        let names = |(path, text): &(String, String)| {
            let names = record_names(&outside_head_form(&uncommented(text, true))).into_iter();
            names.map(|name| (path.clone(), name)).collect::<Vec<_>>()
        };
        files.iter().flat_map(names).collect()
    };
    let named = named_in(&tree);
    for (file, item) in [("owner.rs", "slot_units"), ("shape.rs", "Layout")] {
        let found = named
            .iter()
            .any(|(path, name)| path == file && name == item);
        assert!(found, "premise: {file} names {item}");
    }
    let Some(blob) = start_files() else {
        return;
    };
    let held = top_items(&blob("failover/records.rs"));
    for item in [
        "ShardRecord",
        "ATTEMPTS_MAX",
        "slot_units",
        "MAX_REGISTRANTS",
    ] {
        assert!(
            held.contains(item),
            "premise: the start commit holds {item}"
        );
    }
    let lacking = |files: &[(String, String)]| -> Vec<String> {
        let lacked = named_in(files)
            .into_iter()
            .filter(|(_, name)| !held.contains(name));
        lacked
            .map(|(path, name)| format!("{path}: {name}"))
            .collect()
    };
    assert_eq!(lacking(&tree), Vec::<String>::new());
    let reach = concat!("use crate::failover::rec", "ords::{Ancestry, Reach};\n");
    let planted = [("planted.rs".to_owned(), reach.to_owned())];
    assert_eq!(lacking(&planted), ["planted.rs: Reach"]);
    let opening = concat!("super::binding::head_form", "! {\n");
    let behind = [("planted.rs".to_owned(), format!("{opening}{reach}}}\n"))];
    assert_eq!(lacking(&behind), Vec::<String>::new());
}

#[test]
fn the_crate_s_seccomp_module_is_named_in_the_binding_file_alone() {
    let (rooted, pathed) = (concat!("crate::", "seccomp"), concat!("seccomp", "::"));
    let names = |text: &str| text.contains(rooted) || text.contains(pathed);
    for sample in [
        format!("    {rooted}::install(&filter, 0);"),
        format!("use {rooted};"),
        format!("use crate::{{entropy, {pathed}install}};"),
    ] {
        assert!(names(&sample), "{sample}");
    }
    for sample in [
        "// The system call's number is the first word of `seccomp_data`.",
        "libc::prctl(libc::PR_SET_SECCOMP, mode, address, unused, unused)",
    ] {
        assert!(!names(sample), "{sample}");
    }
    let cell = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/storage/device/spdk/hardware_tests/cell");
    let mut tree = Vec::new();
    crate::oracle::guard_tests::sources(&cell, &cell, &mut tree);
    for read in [
        "binding_start.rs",
        "device_tests.rs",
        "owner_tests/reach.rs",
    ] {
        let found = tree.iter().filter(|(path, _)| path == read).count();
        assert_eq!(found, 1, "premise: the scan reads {read}");
    }
    let naming = tree
        .iter()
        .filter(|(path, text)| path != "binding.rs" && names(text));
    let naming: Vec<&str> = naming.map(|(path, _)| path.as_str()).collect();
    assert_eq!(naming, Vec::<&str>::new());
}

/// The start commit's crate holds no `ServingAuthority` method that carries a layout and no settled try of the capture mutex under the head's name, and its own try returns the guard alone where the head's returns an `Unsettled`. A file of the executor that names one of the three outside the binding file stops the start form's build, so each stands in one form of the binding file and every other file calls `cold_authority` and `membership`.
#[test]
fn the_layout_carrier_and_the_capture_mutex_s_try_are_named_in_the_binding_file_alone() {
    let carrier = concat!("laid", "_out");
    let tries = [
        concat!("capture_membership", "_guard"),
        concat!("capture_membership", "_lock"),
    ];
    let wait = concat!("generation_wait", "_us");
    let sourced = concat!("authority.war", "m()");
    let names = |text: &str| {
        text.contains(carrier)
            || text.contains(wait)
            || text.contains(sourced)
            || tries.iter().any(|name| text.contains(name))
    };
    for sample in [
        format!("let volume = cold(rig, storage, authority.{carrier}(layout))?;"),
        format!("let capture = storage.pool().{}().ok()?;", tries[0]),
        format!("let capture = pool.{}()?.settle();", tries[1]),
        format!("let wait = Duration::from_micros(authority.{wait}());"),
        format!("self.warmed |= {sourced}.is_some();"),
    ] {
        assert!(names(&sample), "{sample}");
    }
    for sample in [
        "let volume = cold(rig, storage, super::binding::cold_authority(authority, layout))?;",
        "let capture = super::binding::membership(storage).ok()?;",
        "let wait = super::binding::generation_wait(&authority);",
        "let warm = super::binding::warm_sourced(authority);",
    ] {
        assert!(!names(sample), "{sample}");
    }
    let cell = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/storage/device/spdk/hardware_tests/cell");
    let mut tree = Vec::new();
    crate::oracle::guard_tests::sources(&cell, &cell, &mut tree);
    for read in ["ops.rs", "owner.rs", "owner_tests.rs", "binding_tests.rs"] {
        let found = tree.iter().filter(|(path, _)| path == read).count();
        assert_eq!(found, 1, "premise: the scan reads {read}");
    }
    let forms = ["binding.rs", "binding_start.rs"];
    let naming = tree
        .iter()
        .filter(|(path, text)| !forms.contains(&path.as_str()) && names(text));
    let naming: Vec<&str> = naming.map(|(path, _)| path.as_str()).collect();
    assert_eq!(naming, Vec::<&str>::new());
    let (head, start) = (include_str!("binding.rs"), include_str!("binding_start.rs"));
    for (form, text) in [("binding.rs", head), ("binding_start.rs", start)] {
        for function in [
            "fn cold_authority(",
            "fn membership(",
            "fn generation_wait(",
            "fn warm_sourced(",
        ] {
            assert_eq!(text.matches(function).count(), 1, "{form}: {function}");
        }
    }
    let recipe = include_str!("start-commit-recipe.md");
    for row in [
        "| `cold_authority` | ",
        "| `membership` | ",
        "| `generation_wait` | ",
        "| `warm_sourced` | ",
    ] {
        assert_eq!(recipe.matches(row).count(), 1, "{row}");
    }
    if head != start {
        assert!(head.contains(carrier) && head.contains(tries[0]));
        assert!(head.contains(wait) && !start.contains(wait));
        assert!(head.contains(sourced) && !start.contains(sourced));
        assert!(!head.contains(tries[1]));
        assert!(!start.contains(carrier) && !start.contains(tries[0]));
        assert!(start.contains(tries[1]));
    }
}

#[test]
fn the_fixture_s_volume_on_a_cpu_set_is_named_in_the_binding_file_alone() {
    let entry = concat!("test_volume", "_on");
    let cell = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/storage/device/spdk/hardware_tests/cell");
    let mut tree = Vec::new();
    crate::oracle::guard_tests::sources(&cell, &cell, &mut tree);
    for read in ["binding_start.rs", "owner.rs", "binding_tests.rs"] {
        let found = tree.iter().filter(|(path, _)| path == read).count();
        assert_eq!(found, 1, "premise: the scan reads {read}");
    }
    let start_form = include_str!("binding.rs") == include_str!("binding_start.rs");
    let forwards = include_str!("binding.rs").contains(entry);
    assert_eq!(forwards, !start_form, "the head form alone forwards to it");
    let naming = tree
        .iter()
        .filter(|(path, text)| path != "binding.rs" && text.contains(entry));
    let naming: Vec<&str> = naming.map(|(path, _)| path.as_str()).collect();
    assert_eq!(naming, Vec::<&str>::new());
}

/// In both binding forms, `volume_on` matches `test_volume_with` when `cpus` is the calling thread's affinity mask.
#[test]
fn the_volume_on_the_thread_s_own_cpus_is_the_fixture_s_volume() {
    let cpus = crate::storage::CpuSet::current().unwrap();
    for (payload, units, slots) in [(1 << 20, 64, 4), (1 << 30, 4096, 1025)] {
        let on = super::binding::volume_on(cpus, payload, units, slots);
        let fixture = crate::storage::test_volume_with(payload, units, slots);
        assert_eq!(on, fixture, "{payload} {units} {slots}");
    }
    let spare = crate::storage::CpuSet::from_cpus(&[3, 200]).unwrap();
    let placed = super::binding::volume_on(spare, 1 << 20, 64, 4);
    assert_eq!(placed.recovery.cpus, spare);
}

#[test]
fn the_recovery_report_s_peak_of_warm_reads_is_read_in_the_binding_file_alone() {
    let read = concat!("recovery_report().warm_reads", "_peak");
    let names = |text: &str| {
        let dense: String = text.chars().filter(|c| !c.is_whitespace()).collect();
        dense.contains(read)
    };
    let (report, member) = read.split_once('.').unwrap();
    for sample in [
        format!("let peak = Some(volume.{read});"),
        format!("let peak = volume\n    .{report}\n    .{member};"),
    ] {
        assert!(names(&sample), "{sample}");
    }
    for sample in [
        "super::binding::warm_reads_peak(warm.volume())",
        "let warm = volume.recovery_report().warm;",
        "assert_eq!((record.open, peak), (Opened::Warm, Some(reads)));",
    ] {
        assert!(!names(sample), "{sample}");
    }
    let cell = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/storage/device/spdk/hardware_tests/cell");
    let mut tree = Vec::new();
    crate::oracle::guard_tests::sources(&cell, &cell, &mut tree);
    for read in ["owner.rs", "owner_tests.rs", "binding_tests.rs"] {
        let found = tree.iter().filter(|(path, _)| path == read).count();
        assert_eq!(found, 1, "premise: the scan reads {read}");
    }
    let forms = ["binding.rs", "binding_start.rs"];
    let naming = tree
        .iter()
        .filter(|(path, text)| !forms.contains(&path.as_str()) && names(text));
    let naming: Vec<&str> = naming.map(|(path, _)| path.as_str()).collect();
    assert_eq!(naming, Vec::<&str>::new());
    let (head, start) = (include_str!("binding.rs"), include_str!("binding_start.rs"));
    for (form, text) in [("binding.rs", head), ("binding_start.rs", start)] {
        let defined = text.matches("fn warm_reads_peak<").count();
        assert_eq!(defined, 1, "{form}");
    }
    let recipe = include_str!("start-commit-recipe.md");
    assert_eq!(recipe.matches("| `warm_reads_peak` | ").count(), 1);
    assert!(!names(start), "binding_start.rs");
    assert_eq!(names(head), head != start, "binding.rs");
}

/// `binding.rs` isolates head-form references to the patch-set constants. In the start form, `patch_sets()` uses `"start-form"` as the sentinel for both the installed and committed patch sets.
#[test]
fn the_native_library_s_patch_sets_are_named_in_the_binding_file_alone() {
    let lacked = [
        concat!("INSTALL", "_PATCHES"),
        concat!("COMMIT", "_PATCHES"),
    ];
    let names = |text: &str| lacked.iter().any(|name| text.contains(name));
    assert!(names(&format!("let built = spdk_sys::{};", lacked[1])));
    assert!(!names("let sets = super::binding::patch_sets();"));
    let cell = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/storage/device/spdk/hardware_tests/cell");
    let mut tree = Vec::new();
    crate::oracle::guard_tests::sources(&cell, &cell, &mut tree);
    for read in ["record.rs", "measure.rs", "binding_tests.rs"] {
        let found = tree.iter().filter(|(path, _)| path == read).count();
        assert_eq!(found, 1, "premise: the scan reads {read}");
    }
    let naming = tree
        .iter()
        .filter(|(path, text)| path != "binding.rs" && names(text));
    let naming: Vec<&str> = naming.map(|(path, _)| path.as_str()).collect();
    assert_eq!(naming, Vec::<&str>::new());
    let (head, start) = (include_str!("binding.rs"), include_str!("binding_start.rs"));
    for (form, text) in [("binding.rs", head), ("binding_start.rs", start)] {
        let defined = text.matches("fn patch_sets() -> ").count();
        assert_eq!(defined, 1, "{form}");
    }
    let recipe = include_str!("start-commit-recipe.md");
    assert_eq!(recipe.matches("| `patch_sets` | ").count(), 1);
    assert_eq!(names(head), head != start, "binding.rs");
    let word = "start-form";
    let stated = format!("    (Some(\"{word}\"), \"{word}\")\n");
    assert_eq!(start.matches(&stated).count(), 1, "binding_start.rs");
    let digest = |set: &str| {
        set.len() == 64 && (set.bytes()).all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    };
    assert!(!digest(word));
    let (installed, committed) = super::binding::patch_sets();
    if head == start {
        assert_eq!((installed, committed), (Some(word), word));
    } else {
        assert!(digest(committed), "{committed}");
        assert!(installed.is_none_or(digest), "{installed:?}");
    }
}

/// `binding.rs` is the one file of the executor that names the binder's rule of the staging names its owner lock's acquisition sweeps. Each form defines `swept` once: the head form hands the name to that rule, and the start form answers `false` for every name, since the start commit's acquisition sweeps nothing. A file of the executor that named the rule outside the binding file would stop the start form's build, whose bind module holds no such item.
#[test]
fn the_binder_s_swept_staging_name_rule_is_named_in_the_binding_file_alone() {
    let rule = concat!("swept", "_name");
    let names = |text: &str| text.contains(rule);
    assert!(names(&format!("    bind::{rule}(name)")));
    assert!(!names("        binding::swept(spelled)"));
    let cell = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/storage/device/spdk/hardware_tests/cell");
    let mut tree = Vec::new();
    crate::oracle::guard_tests::sources(&cell, &cell, &mut tree);
    for read in ["binding_start.rs", "measure.rs", "binding_tests.rs"] {
        let found = tree.iter().filter(|(path, _)| path == read).count();
        assert_eq!(found, 1, "premise: the scan reads {read}");
    }
    let naming = tree
        .iter()
        .filter(|(path, text)| path != "binding.rs" && names(text));
    let naming: Vec<&str> = naming.map(|(path, _)| path.as_str()).collect();
    assert_eq!(naming, Vec::<&str>::new());
    let (head, start) = (include_str!("binding.rs"), include_str!("binding_start.rs"));
    for (form, text) in [("binding.rs", head), ("binding_start.rs", start)] {
        assert_eq!(text.matches("fn swept(").count(), 1, "{form}");
    }
    let recipe = include_str!("start-commit-recipe.md");
    assert_eq!(recipe.matches("| `swept` | ").count(), 1);
    assert_eq!(names(head), head != start, "binding.rs");
    let stated = "pub(crate) fn swept(_name: &[u8]) -> bool {\n    false\n}\n";
    assert_eq!(start.matches(stated).count(), 1, "binding_start.rs");
    let digest = "0123456789abcdef".repeat(4);
    let refused = format!("authority-refused-{digest}.tmp");
    let unconfirmed = format!("authority-unconfirmed-{digest}.tmp");
    let taken = [
        "mappings.tmp",
        "authority.tmp",
        refused.as_str(),
        unconfirmed.as_str(),
    ];
    for name in taken {
        let held = super::binding::swept(name.as_bytes());
        assert_eq!(held, head != start, "{name}");
    }
    let short = format!("authority-refused-{}.tmp", "0".repeat(63));
    let upper = format!("authority-refused-{}.tmp", digest.to_uppercase());
    let free = [
        "notes.tmp",
        "authority",
        "authority.TMP",
        short.as_str(),
        "Authority.tmp",
        upper.as_str(),
        "authority.tmp.tmp",
    ];
    for name in free {
        assert!(!super::binding::swept(name.as_bytes()), "{name}");
    }
}

#[test]
fn the_attach_budget_of_nvme_and_hdd_stands_in_the_binding_file_and_the_measure_reads_it_twice() {
    use super::binding::attach_budget;
    use super::owner::ENGINE_BUDGET;
    let (head, start) = (include_str!("binding.rs"), include_str!("binding_start.rs"));
    for (form, text) in [("binding.rs", head), ("binding_start.rs", start)] {
        assert_eq!(text.matches("fn attach_budget(").count(), 1, "{form}");
    }
    let recipe = include_str!("start-commit-recipe.md");
    assert_eq!(recipe.matches("| `attach_budget` | ").count(), 1);
    let own = if head == start { 1 << 28 } else { 1 << 30 };
    assert_eq!((ENGINE_BUDGET, attach_budget("nvme")), (1 << 28, own));
    assert_eq!(attach_budget("hdd"), own);
    for kind in [
        "ebs",
        "HDD",
        "io2",
        "io2-served",
        "",
        "NVME",
        "nvme ",
        "nvme2",
    ] {
        assert_eq!(attach_budget(kind), ENGINE_BUDGET, "{kind:?}");
    }
    let cell = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/storage/device/spdk/hardware_tests/cell");
    let mut tree = Vec::new();
    crate::oracle::guard_tests::sources(&cell, &cell, &mut tree);
    let calling = (tree.iter())
        .filter(|(path, text)| !path.ends_with("_tests.rs") && text.contains("attach_budget("));
    let mut calling: Vec<&str> = calling.map(|(path, _)| path.as_str()).collect();
    calling.sort_unstable();
    assert_eq!(calling, ["binding.rs", "binding_start.rs", "measure.rs"]);
    let (measure, device) = (include_str!("measure.rs"), include_str!("device.rs"));
    let read = [
        (
            measure,
            "    super::shape::dry_checked(&sized, budget_of(&sized, &workload.kind), arena)?;\n",
        ),
        (
            measure,
            "                let budget = budget_of(&plan.shape, &workload.kind);\n                super::shape::dry_checked(&plan.storing(), budget, Arena::Cell)\n",
        ),
        (
            measure,
            "                        bench.under(budget).bounded(),\n",
        ),
        (
            device,
            "            tick: self.tick,\n            budget: self.budget,\n",
        ),
        (
            device,
            "        let mut budget = EngineBudget::new(budget);\n        match Volume::attach(\n",
        ),
        (
            include_str!("owner.rs"),
            "    let rig = (rig.planner(), rig.arena().config());\n    (planned(rig, disk, (shape, layout), file, session).map(Some)).map_err(refused)\n",
        ),
        (
            include_str!("shape.rs"),
            "    let mut budget = EngineBudget::new(planner.budget);\n    (budget.charge(charge)).map_err(|over| variant(&AttachError::Envelope(over)))?;\n",
        ),
    ];
    for (source, text) in read {
        assert_eq!(source.matches(text).count(), 1, "{text}");
    }
    assert_eq!(measure.matches("attach_budget(").count(), 1);
    assert_eq!(measure.matches("budget_of(").count(), 3);
}

#[test]
fn the_open_reason_and_the_coded_checks_are_named_in_the_binding_file_alone() {
    let lacked = [concat!("Open", "Reason"), concat!("Cod", "ed")];
    let names = |text: &str| lacked.iter().any(|name| text.contains(name));
    for sample in [
        format!("use crate::storage::{{{}, MetadataOutcome}};", lacked[0]),
        format!("fn code(check: &impl {}) -> String", lacked[1]),
    ] {
        assert!(names(&sample), "{sample}");
    }
    for sample in [
        "super::binding::gated_returned(&open.reason_code)",
        "use crate::storage::MetadataOutcome;",
    ] {
        assert!(!names(sample), "{sample}");
    }
    let cell = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/storage/device/spdk/hardware_tests/cell");
    let mut tree = Vec::new();
    crate::oracle::guard_tests::sources(&cell, &cell, &mut tree);
    for read in ["rules.rs", "rules_tests.rs", "binding_tests.rs"] {
        let found = tree.iter().filter(|(path, _)| path == read).count();
        assert_eq!(found, 1, "premise: the scan reads {read}");
    }
    let naming = tree
        .iter()
        .filter(|(path, text)| path != "binding.rs" && names(text));
    let naming: Vec<&str> = naming.map(|(path, _)| path.as_str()).collect();
    assert_eq!(naming, Vec::<&str>::new());
    let (head, start) = (include_str!("binding.rs"), include_str!("binding_start.rs"));
    for (form, text) in [("binding.rs", head), ("binding_start.rs", start)] {
        let defined = text.matches("fn gated_returned(").count();
        assert_eq!(defined, 1, "{form}");
    }
    let recipe = include_str!("start-commit-recipe.md");
    assert_eq!(
        recipe
            .matches("| `retire_code`, `gated_returned` | ")
            .count(),
        1
    );
    assert_eq!(names(head), head != start, "binding.rs");
}

#[test]
fn the_shim_s_log_functions_and_the_environment_s_latch_are_named_in_the_hold_s_two_files_alone() {
    let shim = concat!("spdk_sys", "_log_");
    let latch = [
        concat!("Environment::", "latched"),
        concat!("Environment::", "ahead"),
    ];
    let names = |text: &str| text.contains(shim) || latch.iter().any(|name| text.contains(name));
    for sample in [
        format!("        unsafe {{ sys::{shim}hold() }};"),
        format!("use spdk_sys::{shim}take;"),
        format!("let read = {}();", latch[0]),
        format!("{}(install)", latch[1]),
    ] {
        assert!(names(&sample), "{sample}");
    }
    for sample in [
        "let held = unsafe { super::binding::HeldLog::begin() };",
        "spdk_sys::spdk_nvme_transport_id_parse(&raw mut id, text)",
        "Environment::initialize(&config)",
    ] {
        assert!(!names(sample), "{sample}");
    }
    let cell = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/storage/device/spdk/hardware_tests/cell");
    let mut tree = Vec::new();
    crate::oracle::guard_tests::sources(&cell, &cell, &mut tree);
    tree.sort();
    for read in ["binding_start.rs", "commands_tests.rs", "measure.rs"] {
        let found = tree.iter().filter(|(path, _)| path == read).count();
        assert_eq!(found, 1, "premise: the scan reads {read}");
    }
    let naming = tree.iter().filter(|(_, text)| names(text));
    let naming: Vec<&str> = naming.map(|(path, _)| path.as_str()).collect();
    assert_eq!(naming, ["binding/held_log.rs", "binding/held_log_tests.rs"]);
    let recipe = include_str!("start-commit-recipe.md");
    let flat = recipe.split_whitespace().collect::<Vec<_>>().join(" ");
    let rule = concat!(
        "`cell/binding/held_log.rs` and its cases' file `cell/binding/held_log_tests.rs` are the two files of the ",
        "executor that name a log function of the shim or the environment's latch",
    );
    assert_eq!(flat.matches(rule).count(), 1, "the recipe's rule");
}

/// The arm of `forward_single_reach!` in the head form.
const FORWARD_HEAD: &str = concat!(
    "    () => {\n",
    "        fn single_reach(&self) -> Option<crate::storage::SingleReach<'_>> {\n",
    "            self.disk.single_reach()\n",
    "        }\n",
    "\n",
    "        fn drained(&self) -> bool {\n",
    "            self.disk.drained()\n",
    "        }\n",
    "\n",
    "        fn lost(&self) -> bool {\n",
    "            self.disk.lost()\n",
    "        }\n",
    "\n",
    "        fn loss_word(&self) -> Option<crate::storage::LossWord> {\n",
    "            self.disk.loss_word()\n",
    "        }\n",
    "    };\n",
);

/// The arm of `forward_single_reach!` in the start form.
const FORWARD_START: &str = "    () => {};\n";

/// The arm of `forward_write_list!` in the head form.
const LIST_HEAD: &str = concat!(
    "    () => {\n",
    "        fn long_write(&self) -> u32 {\n",
    "            self.disk.long_write()\n",
    "        }\n",
    "\n",
    "        unsafe fn submit_write_list(\n",
    "            &mut self,\n",
    "            token: crate::storage::CommandToken,\n",
    "            device: crate::storage::DeviceRange,\n",
    "            pieces: &[crate::storage::DmaRange],\n",
    "        ) -> Result<(), crate::storage::SubmitRefusal> {\n",
    "            self.admit(device)?;\n",
    "            #[cfg(test)]\n",
    "            if self.unlisted {\n",
    "                let reason = crate::storage::RefusalReason::Unsupported;\n",
    "                return Err(crate::storage::SubmitRefusal { reason, code: None });\n",
    "            }\n",
    "            // SAFETY: For an admitted `device`, the caller must satisfy the inner driver's `submit_write_list` preconditions for the unchanged `token`, `device`, and `pieces`.\n",
    "            unsafe { self.disk.submit_write_list(token, device, pieces) }?;\n",
    "            commanded(1);\n",
    "            (self.out).sent(token, device.byte_len(), || {\n",
    "                self.disk.geometry().queue_depth\n",
    "            });\n",
    "            Ok(())\n",
    "        }\n",
    "\n",
    "        fn service_waits(&self) -> bool {\n",
    "            self.disk.service_waits()\n",
    "        }\n",
    "\n",
    "        fn statistics_handle(&self) -> Option<crate::storage::StatisticsHandle> {\n",
    "            self.disk.statistics_handle()\n",
    "        }\n",
    "\n",
    "        fn ring(&mut self) -> u32 {\n",
    "            self.disk.ring()\n",
    "        }\n",
    "\n",
    "        fn write_lane(&mut self, lane: Option<(u32, u64)>) {\n",
    "            self.disk.write_lane(lane);\n",
    "        }\n",
    "    };\n",
);

/// The arm of `forward_write_list!` in the start form.
const LIST_START: &str = "    () => {};\n";

/// The arm of `dry_ring!` in the head form.
const DRY_HEAD: &str = concat!(
    "    () => {\n",
    "        fn ring(&mut self) -> u32 {\n",
    "            0\n",
    "        }\n",
    "    };\n",
);

/// The arm of `dry_ring!` in the start form.
const DRY_START: &str = "    () => {};\n";

/// Besides `attach`, the binding forms differ in three macros so both can share the `Disk` impls of the cell's two drivers. The capped driver expands `forward_single_reach!` and `forward_write_list!`. In the head form the first gives four methods, `single_reach`, `drained`, `lost` and `loss_word`, each of which returns the inner driver's answer; the second gives six: `long_write`, `service_waits`, `statistics_handle` and `ring`, each of which returns the inner driver's answer, `write_lane`, which hands the lane to the inner driver, and `submit_write_list`, which forwards a list that ends at or below the cap. The start form expands both to an empty token stream. The dry driver in `cell/shape.rs` expands `dry_ring!`: the head form gives the one method `ring`, which answers 0, and the start form nothing.
#[test]
fn the_capped_driver_takes_two_items_from_the_binding_file_and_none_in_the_start_form() {
    let form = |name: &str, arm: &str| {
        format!("macro_rules! {name} {{\n{arm}}}\npub(crate) use {name};\n")
    };
    let of = |source: &'static str, name: &str| {
        let from = source.find(&format!("macro_rules! {name} {{")).unwrap();
        let end = format!("pub(crate) use {name};\n");
        let to = source[from..].find(&end).unwrap() + end.len();
        &source[from..from + to]
    };
    let head_form = include_str!("binding.rs") != include_str!("binding_start.rs");
    for (name, head, start) in [
        ("forward_single_reach", FORWARD_HEAD, FORWARD_START),
        ("forward_write_list", LIST_HEAD, LIST_START),
        ("dry_ring", DRY_HEAD, DRY_START),
    ] {
        let (stated, absent) = (form(name, head), form(name, start));
        let expected = if head_form { &stated } else { &absent };
        assert_eq!(of(include_str!("binding.rs"), name), expected, "{name}");
        assert_eq!(of(include_str!("binding_start.rs"), name), absent, "{name}");
    }
    for source in [include_str!("binding.rs"), include_str!("binding_start.rs")] {
        assert_eq!(source.matches("macro_rules!").count(), 5);
        for name in [
            "forward_single_reach",
            "forward_write_list",
            "dry_ring",
            "head_form",
            "refusal_cases",
        ] {
            assert_eq!(
                source.matches(&format!("macro_rules! {name} {{")).count(),
                1
            );
        }
    }
    let cap = include_str!("cap.rs");
    assert_eq!(cap.matches("binding::").count(), 2);
    assert!(cap.contains("\n    super::binding::forward_single_reach!();\n"));
    assert!(cap.contains("\n    super::binding::forward_write_list!();\n"));
    let shape = include_str!("shape.rs");
    assert_eq!(shape.matches("binding::dry_ring!").count(), 1);
    assert!(shape.contains("\n    super::binding::dry_ring!();\n"));
}

/// `braced` returns the lines of `source` between its one `open` line and the next line that holds a closing brace alone.
fn braced<'a>(source: &'a str, open: &str) -> &'a str {
    assert_eq!(source.matches(open).count(), 1, "{open:?}");
    let from = source.find(open).unwrap() + open.len();
    let closing = from - 1 + source[from - 1..].find("\n}\n").unwrap();
    &source[from..closing.max(from)]
}

/// `methods` lists the names of the `fn` and `unsafe fn` items that open a line of `block` behind exactly `indent` blanks.
fn methods(block: &str, indent: usize) -> Vec<&str> {
    let pad = " ".repeat(indent);
    let lines = block.lines().filter_map(|line| line.strip_prefix(&pad));
    let items = lines.map(|item| item.strip_prefix("unsafe ").unwrap_or(item));
    let named = items.filter_map(|item| item.strip_prefix("fn "));
    named
        .filter_map(|rest| rest.split_once('('))
        .map(|(name, _)| name)
        .collect()
}

/// The capped driver defines each method of the tree's `Disk` trait once: its impl in `cell/cap.rs` names some and expands the tree's arms of `forward_single_reach!` and `forward_write_list!` for the others. Most of the trait's methods have a default, so a method that none of the three names compiles and answers with its default through the capped driver.
#[test]
fn the_capped_driver_defines_each_method_of_the_tree_s_disk_trait() {
    let sample =
        "    /// `fn noted(`\n    fn plain(&self);\n    unsafe fn raw(\n        fn nested() {}\n";
    assert_eq!(methods(sample, 4), ["plain", "raw"]);
    assert_eq!(methods(sample, 8), ["nested"]);
    assert_eq!(braced("\nopen {\n}\nopen\n", "\nopen {\n"), "");
    assert_eq!(
        braced("\nopen {\n    a\n    }\n}\n", "\nopen {\n"),
        "    a\n    }"
    );
    let declared = include_str!("../../../disk.rs");
    let mut declared = methods(braced(declared, "\npub unsafe trait Disk {\n"), 4);
    for required in ["geometry", "pick_completions", "quiesce"] {
        let held = declared.contains(&required);
        assert!(held, "premise: the trait declares {required}");
    }
    let own = "\nunsafe impl<D: Disk> Disk for Capped<D> {\n";
    let own = braced(include_str!("cap.rs"), own);
    let expanded = own.matches("\n    super::binding::forward_single_reach!();\n");
    assert_eq!(expanded.count(), 1, "premise: the impl expands the macro");
    let expanded = own.matches("\n    super::binding::forward_write_list!();\n");
    assert_eq!(expanded.count(), 1, "premise: the impl expands the macro");
    let arm = "\nmacro_rules! forward_single_reach {\n";
    let arm = braced(include_str!("binding.rs"), arm);
    let list = "\nmacro_rules! forward_write_list {\n";
    let list = braced(include_str!("binding.rs"), list);
    let mut defined = [methods(own, 4), methods(arm, 8), methods(list, 8)].concat();
    declared.sort_unstable();
    defined.sort_unstable();
    assert_eq!(
        defined, declared,
        "the capped driver's methods, then the trait's"
    );
}

const ADAPTER: &str = "adapter";
const ATTACH: &str = "attach";
const FORWARD: &str = "forward";
const REFUSAL: &str = "refusal";
const VERDICT: &str = "verdict";
const SOAK: &str = "soak";
const INSTALL: &str = "install";
const FIXTURE: &str = "fixture";
const HELD: &str = "held";
const RUN: &str = "run";
const RECORD: &str = "record";
const TENURE: &str = "tenure";
const PEAK: &str = "peak";
const DEVICE: &str = "device";
const FORMAT_ID: &str = "format-id";
const PATCHES: &str = "patches";
const BUDGET: &str = "budget";
const CLOCKED: &str = "clock";
const RETURNED: &str = "returned";
const QUIET: &str = "quiet";
const BOUNDED: &str = "bounded";
const QUEUE: &str = "queue";
const PROGRAM: &str = "program";
const ONCE_FREE: &str = "once-free";
const FRAMES: &str = "frames";
const DRY: &str = "dry";
const SUFFIX: &str = "suffix";
const FIT: &str = "fit";
const KEPT: &str = "kept";
const LACKED: &str = "lacked";

/// The start form supplies stand-ins for the soak items the head form re-exports.
const SOAK_START: &str = concat!(
    "pub(crate) enum Reach {}\n",
    "\n",
    "pub(crate) enum Records {}\n",
    "\n",
    "pub(crate) struct Tenancy {\n",
    "    pub(crate) authority: crate::storage::ServingAuthority,\n",
    "    pub(crate) records: Option<Records>,\n",
    "}\n",
    "\n",
    "pub(crate) struct Draw(Tenancy);\n",
    "\n",
    "impl Draw {\n",
    "    pub(crate) fn take(self, _lock: &bind::OwnerLock) -> Result<Tenancy, String> {\n",
    "        Ok(self.0)\n",
    "    }\n",
    "}\n",
    "\n",
    "pub(crate) fn draw(lock: &mut bind::OwnerLock, _own: Pair) -> Draw {\n",
    "    Draw(Tenancy {\n",
    "        authority: crate::soak::",
    "tenure_authority(lock),\n",
    "        records: None,\n",
    "    })\n",
    "}\n",
    "\n",
    "pub(crate) fn read_step<P: crate::storage::Platform, D: crate::storage::Disk>(\n",
    "    _volume: &mut crate::storage::Volume<'_, '_, P, D>,\n",
    "    records: &mut Records,\n",
    "    _closed: &mut u32,\n",
    ") -> Result<(), crate::soak::SoakFailure> {\n",
    "    match *records {}\n",
    "}\n",
    "\n",
    "pub(crate) fn format<P: crate::storage::Platform, D: crate::storage::Disk>(\n",
    "    volume: &mut crate::storage::Volume<'_, '_, P, D>,\n",
    "    _records: Option<&mut Records>,\n",
    ") -> Result<(), crate::soak::SoakFailure> {\n",
    "    volume\n",
    "        .format()\n",
    "        .map_err(|outcome| crate::soak::SoakFailure::Metadata { outcome })\n",
    "}\n",
    "\n",
    "pub(crate) fn begin_replay<P: crate::storage::Platform, D: crate::storage::Disk>(\n",
    "    volume: &mut crate::storage::Volume<'_, '_, P, D>,\n",
    "    _records: Option<&mut Records>,\n",
    ") -> Result<Option<bool>, crate::soak::SoakFailure> {\n",
    "    if volume.readiness() != crate::storage::Readiness::Loaded {\n",
    "        return Ok(Some(false));\n",
    "    }\n",
    "    let feed = volume.storage().feed;\n",
    "    Ok(Some(volume.begin_replay(feed, 0).is_ok()))\n",
    "}\n",
    "\n",
    "pub(crate) fn window_open<P: crate::storage::Platform, D: crate::storage::Disk>(\n",
    "    _volume: &mut crate::storage::Volume<'_, '_, P, D>,\n",
    ") -> bool {\n",
    "    true\n",
    "}\n",
);

const INSTALL_START: &str = concat!(
    "    let program = libc::sock_fprog {\n",
    "        len: u16::try_from(filter.len()).expect(\"a filter's statements fit a u16 count\"),\n",
    "        filter: filter.as_ptr().cast_mut(),\n",
    "    };\n",
    "    let (set, unused): (libc::c_ulong, libc::c_ulong) = (1, 0);\n",
    "    // SAFETY: `prctl` reads its four operands after the option as `unsigned long` values, the `c_ulong` type of each operand here, and `PR_SET_NO_NEW_PRIVS` reads them as integers alone.\n",
    "    let unprivileged =\n",
    "        unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, set, unused, unused, unused) };\n",
    "    assert_eq!(\n",
    "        unprivileged,\n",
    "        0,\n",
    "        \"premise: this thread sets no_new_privs: {}\",\n",
    "        io::Error::last_os_error()\n",
    "    );\n",
    "    let mode = libc::c_ulong::from(libc::SECCOMP_MODE_FILTER);\n",
    "    let address = (&raw const program).expose_provenance() as libc::c_ulong;\n",
    "    // SAFETY: `prctl` reads its four operands after the option as `c_ulong` values. The second is the address of `program`, which points at the statements of `filter`; both live through the call, during which the kernel reads and copies them.\n",
    "    let installed = unsafe { libc::prctl(libc::PR_SET_SECCOMP, mode, address, unused, unused) };\n",
    "    assert_eq!(\n",
    "        installed,\n",
    "        0,\n",
    "        \"premise: this thread installs its filter: {}\",\n",
    "        io::Error::last_os_error()\n",
    "    );\n",
);

const FIXTURE_START: &str = concat!(
    "    use crate::storage::{HostShare, IO_UNIT, NodeMask, RecordConfig, RecoveryLimits};\n",
    "    crate::storage::VolumeConfig {\n",
    "        raw_bytes: payload + units as usize * IO_UNIT,\n",
    "        metadata_units: units,\n",
    "        slot_count: slots,\n",
    "        alloc_search_words: crate::storage::work_bound((payload / IO_UNIT) as u64, slots, 1),\n",
    "        read_ops: 2,\n",
    "        read_commands: 2,\n",
    "        read_ahead: 0,\n",
    "        metadata_commands: 1,\n",
    "        metadata_retries: 2,\n",
    "        clock: crate::storage::TEST_CLOCK,\n",
    "        feed: crate::storage::TEST_FEED,\n",
    "        block_roots: 0,\n",
    "        reserve_units: 1,\n",
    "        record: RecordConfig { chunk_len: 8192 },\n",
    "        nodes: NodeMask::from_nodes(&[0]).expect(\"node zero fits\"),\n",
    "        maintenance: None,\n",
    "        recovery: RecoveryLimits {\n",
    "            cpus,\n",
    "            helpers: 2,\n",
    "            jobs: 4,\n",
    "            input_bytes: 4 * 4096,\n",
    "            output_bytes: 4 * 4096 * 24,\n",
    "            adopt: 4,\n",
    "            io: HostShare {\n",
    "                bytes: 1 << 40,\n",
    "                interval: 1,\n",
    "                owners: 1,\n",
    "            },\n",
    "        },\n",
    "    }\n",
);

/// Each `(category, head_text, start_text)` entry replaces one or more complete lines of `binding.rs` with `start_text` to produce `binding_start.rs`. Entries follow file order. `adapter` covers `bind` API differences; `attach` covers driver attachment and detachment; `verdict` covers block-write verdicts in checkpoint seals, metadata areas, and their tests; `forward` covers the capped driver's forwards of `single_reach`, `drained`, `lost` and `loss_word`, its forwards of `long_write`, `submit_write_list`, `service_waits`, `statistics_handle`, `ring` and `write_lane` in a macro of their own, and the `mod` line of their cases' file `binding/forward_tests.rs`; `dry` covers the dry driver's `ring`, which the start form leaves out; `install` covers the install of a thread's seccomp filter; `fixture` covers the fixture volume built on a given CPU set, whose fixture entry the start commit lacks; `soak` covers the soak items the start commit lacks and the head form's macro; `refusal` covers the macro around the cases that arm the test allocator's refusal; `run` covers the checkpoint-unit write join, run and run staging, which the start commit's volume lacks, and at the list's end the count of the runs that wait for a flush, which the start form answers with 0; `held` covers the hold on the lines SPDK and DPDK log, which the start form declares as a type with no value, and the owner's SIGTERM guard and banner, which the start form takes from `Serving::start`; `tenure` covers the layout a cold open's authority carries to its attach, the settled try of the capture mutex, the wait of an authority's generation and the reading of an authority's warm source, none of which the start commit's crate holds under the head's name; `record` covers the shard record and the session the cell plans with, which the start form takes from the start commit's store and recovery fixtures; `peak` covers the most slot and suffix reads a warm open held outstanding at once, which the start form reads as `None`; `patches` covers the native library's two patch sets, which the start form states as the word `start-form`; `budget` covers the attach budget of the kind `nvme`, which the start form gives as the storage's budget for every kind; `clock` covers the measure's clock word, the shipped provider's open, the clock report's reading, an open's label and the selected attach shape, which the start form answers with the scripted word, an error, `unread`, `shared` and no selection; `quiet` covers the read of the stop mark ahead of an environment, which the head form takes from `binding/proof.rs` beside the `mod` line of its cases' file `binding/quiet_tests.rs`, and which the start form holds as the standing read; `bounded` covers the measure command's draw and its limits, the look of a turn at the serving window and the record's member `serving`, which the head form takes from `binding/bounded.rs` and which the start form holds as the fixture's draw and limits and two functions that return `None`; `queue` covers the config the bind step is asked, at its call and for a count of queue pairs, and the queue grant an attach states, which the start form answers with a config of the queue depth alone, no grant and a null `queue` member; `program` covers the lock of the program's pages, which the start form leaves out; `once-free` covers the two helpers by which a case asks a busy owner lock or lifecycle lock again, which the head form takes from the module `io2` and the start form holds as a retry of its own; `frames` covers the words by which a start refuses a host for its DMA posture, which the head form takes from the crate's admission, the rule of held frames within it, and the start form from a read of its own of the two roads under the caller's allowance; `suffix` covers the limits of a suffix log that a case opens, to which the head form gives a pacing deadline that the start commit's type does not hold; `fit` covers the volume config's two switches of joined writes, the parts of its payload and the attach shape's row of the switches and of the bytes of a kept tail, none of which the start form sets or states; `kept` covers the tails the host's plan keeps, which the start form answers with the validated config as given; `lacked` covers the items of the crate that the cell's shared files and cases reach through the binding file and that the start commit lacks or holds in another form: the arrival of a fill in fragments with its buffers, the types of the kept bytes and of the owner's rest, the pass of the log's stage, the kind of a turn written by hand, the suffix log's refusal of a publication, the bytes of a kept tail, the share of the test process's memory, the count of the checked lends, the sparing invalidation, the seat of the owner's thread, the lend ahead of a cold tenure, the key pair of a clean stop's cut, the return of an input check's ranges, the rest of a composed storage and the two readings of a maintenance report's domain, each of which the start form answers as the start commit's code does at that place.
const REPLACEMENTS: [(&str, &str, &str); 100] = [
    (
        ADAPTER,
        "//! Cell commands check the recorded EBS volume against the admitted serial through the owner lock, and name an EBS volume in each resolution and bind request.\n",
        "//! Cell commands check the recorded EBS volume against the admitted serial through the owner lock, and name the volume by its serial in each resolution and bind request.\n",
    ),
    (
        ADAPTER,
        "use super::measure::{Ahead, Left, MODEL, NO_END, NODE_POLL, PAIR, Unlocated, marked};\n",
        concat!(
            "use super::measure::{\n",
            "    Ahead, CONTROLLERS, Left, MODEL_OR_PAIR, NO_END, NODE_POLL, Unlocated, marked,\n",
            "};\n",
        ),
    ),
    (
        ADAPTER,
        concat!(
            "    self, BindError, BindRequest, Controller, DeviceKind, DeviceRequest, IdentityError, Mappings,\n",
            "    MappingsError, NvmeBinding, VfioPosture, WcManifest, serial_of,\n",
        ),
        concat!(
            "    self, BindError, BindRequest, Controller, IdentityError, Mappings, MappingsError, NvmeBinding,\n",
            "    VfioPosture, WcManifest, serial_of,\n",
        ),
    ),
    (
        ADAPTER,
        concat!(
            "pub(crate) use crate::",
            "bind::{Census, Kernel, Started, SysfsKernel};\n",
        ),
        concat!(
            "pub(crate) use crate::",
            "bind::{Kernel, Started, SysfsKernel};\n",
        ),
    ),
    (
        ADAPTER,
        concat!(
            "mod kinds;\n",
            "#[cfg_attr(\n",
            "    not(test),\n",
            "    expect(\n",
            "        unused_imports,\n",
            "        reason = \"the composed measure, a module of the test build, alone calls `by_kind` and `labelled`\"\n",
            "    )\n",
            ")]\n",
            "pub(crate) use kinds::{by_kind, kinds_subcommand, labelled};\n",
            "\n",
        ),
        concat!(
            "pub(crate) fn kinds_subcommand(_: super::subcommands::Kinds) -> ! {\n",
            "    super::said::entered();\n",
            "    super::said::written(&super::subcommands::list());\n",
            "    std::process::exit(super::subcommands::LISTED)\n",
            "}\n",
            "\n",
            "/// `by_kind` returns the EBS binder for every workload kind. Its `attached` method checks the requested kind against `KIND` and reports the requested name on mismatch.\n",
            "pub(crate) fn by_kind(\n",
            "    _: &dyn Fn(&str) -> Option<std::ffi::OsString>,\n",
            "    _: &str,\n",
            "    binder: Binder,\n",
            ") -> Result<Box<dyn super::measure::Steps>, String> {\n",
            "    Ok(Box::new(binder))\n",
            "}\n",
            "\n",
            "pub(crate) fn labelled(_: &dyn Fn(&str) -> Option<std::ffi::OsString>) {}\n",
            "\n",
        ),
    ),
    (
        QUIET,
        concat!(
            "pub(crate) mod proof;\n",
            "pub(crate) use proof::{claimed, quiet};\n",
            "#[cfg(test)]\n",
            "mod quiet_tests;\n",
        ),
        concat!(
            "/// `quiet` is the read of the stop mark ahead of an environment. The start commit holds no proof of a quiet controller, so the start form's read is [`marked`]'s whole, and a mark of this boot refuses the start.\n",
            "pub(crate) fn quiet(_: &Host, _: &Recorded, state: &Path, boot: &str) -> Result<(), String> {\n",
            "    marked(state, boot)\n",
            "}\n",
            "\n",
            "pub(crate) fn claimed(_: &Host, _: &Recorded) -> Result<(), Refused> {\n",
            "    Ok(())\n",
            "}\n",
        ),
    ),
    (
        ADAPTER,
        "pub(crate) struct Recorded(NvmeBinding, Mappings);\n",
        concat!(
            "pub(crate) struct Recorded {\n",
            "    nvme: NvmeBinding,\n",
            "    serial: String,\n",
            "    whole: Mappings,\n",
            "}\n",
        ),
    ),
    (
        ADAPTER,
        "        (self.0.resolve(&DeviceRequest::stated(None, serial, None)))\n",
        "        (self.0.resolve(serial))\n",
    ),
    (
        ADAPTER,
        concat!(
            "    pub(crate) fn untyped_identity(&self) -> Option<(&'static str, (u16, u16))> {\n",
            "        None\n",
            "    }\n",
            "\n",
            "    pub(crate) fn located(&self, serial: &str) -> Result<Resolved, Unlocated> {\n",
            "        self.0\n",
            "            .resolve(&DeviceRequest::stated(None, serial, None))\n",
            "            .map(Resolved)\n",
            "            .map_err(unlocated)\n",
            "    }\n",
            "\n",
        ),
        concat!(
            "    pub(crate) fn untyped_identity(&self) -> Option<(&'static str, (u16, u16))> {\n",
            "        let expected = self.0.controller_identity();\n",
            "        Some((expected.model, expected.pci))\n",
            "    }\n",
            "\n",
            "    pub(crate) fn located(&self, serial: &str) -> Result<Resolved, Unlocated> {\n",
            "        self.0.resolve(serial).map(Resolved).map_err(|error| {\n",
            "            let unread = match &error {\n",
            "                IdentityError::NotFound => Some(CONTROLLERS),\n",
            "                IdentityError::NotEbs => Some(MODEL_OR_PAIR),\n",
            "                IdentityError::Attribute(name) => Some(*name),\n",
            "                _ => None,\n",
            "            };\n",
            "            Unlocated {\n",
            "                answer: format!(\"{error:?}\"),\n",
            "                absent: matches!(error, IdentityError::Namespaces(0)),\n",
            "                unread: unread.map(str::to_owned),\n",
            "            }\n",
            "        })\n",
            "    }\n",
            "\n",
        ),
    ),
    (
        ADAPTER,
        "        match self.0.resolve(&DeviceRequest::stated(None, serial, None)) {\n",
        "        match self.0.resolve(serial) {\n",
    ),
    (
        ADAPTER,
        concat!(
            "fn unlocated(error: IdentityError) -> Unlocated {\n",
            "    let unread = match &error {\n",
            "        IdentityError::Attribute(name) => Some(*name),\n",
            "        IdentityError::KindModel { read: None, .. } => Some(MODEL),\n",
            "        IdentityError::KindPci { read: None, .. } => Some(PAIR),\n",
            "        _ => None,\n",
            "    };\n",
            "    Unlocated {\n",
            "        answer: format!(\"{error:?}\"),\n",
            "        absent: matches!(\n",
            "            error,\n",
            "            IdentityError::NotFound | IdentityError::Namespaces(0)\n",
            "        ),\n",
            "        unread: unread.map(str::to_owned),\n",
            "    }\n",
            "}\n",
            "\n",
        ),
        "",
    ),
    (
        ATTACH,
        "    SpdkDisk::attach_without_authority(&host.0, &lock.0, registration, config, own, limits)\n",
        "    SpdkDisk::attach_qualification(&host.0, &lock.0, registration, config, own, limits)\n",
    ),
    (
        ATTACH,
        "    crate::storage::gate_fixture::token_pair(authority)\n",
        concat!(
            "    let _ = authority;\n",
            "    Some(crate::storage::gate_fixture::own())\n",
        ),
    ),
    (
        VERDICT,
        "type Seal = (Crc32c, crate::storage::device::BlockWrite);\n",
        "type Seal = Crc32c;\n",
    ),
    (
        VERDICT,
        "    Some((Crc32c::detect(), storage.block_write()?))\n",
        concat!("    let _ = storage;\n", "    Some(Crc32c::detect())\n"),
    ),
    (
        VERDICT,
        "    Area::new(profile, units, facts.block_write)\n",
        concat!("    let _ = facts;\n", "    Area::new(profile, units)\n"),
    ),
    (
        TENURE,
        concat!("    authority.laid", "_out(layout)\n"),
        concat!("    let _ = layout;\n", "    authority\n"),
    ),
    (
        TENURE,
        concat!(
            "    std::time::Duration::from_micros(authority.generation_wait",
            "_us())\n"
        ),
        concat!(
            "    let _ = authority;\n",
            "    std::time::Duration::ZERO\n"
        ),
    ),
    (
        TENURE,
        concat!("    authority.war", "m().is_some()\n"),
        concat!("    let _ = authority;\n", "    false\n"),
    ),
    (
        TENURE,
        concat!("    storage.pool().capture_membership", "_guard()\n"),
        concat!("    storage.pool().capture_membership", "_lock()\n"),
    ),
    (
        RUN,
        concat!("    volume.write_join = join;\n", "    Ok(())\n"),
        concat!(
            "    let _ = volume;\n",
            "    match join {\n",
            "        0 => Ok(()),\n",
            "        _ => Err(\"write_join: the start form joins no checkpoint units\".to_owned()),\n",
            "    }\n",
        ),
    ),
    (
        RUN,
        concat!("    let _ = join;\n", "    true\n"),
        "    join == 0\n",
    ),
    (
        RUN,
        concat!(
            "        retired_units,\n",
            "        apart_units: u64::MAX,\n",
            "        read_units: 0,\n",
            "        spare_rights: 0,\n",
        ),
        "        retired_units,\n",
    ),
    (
        SUFFIX,
        concat!(
            "/// The limits of a suffix log that a case opens: the four values given, under a pacing deadline of 50 ms from an open block's first record.\n",
            "#[cfg(test)]\n",
            "pub(crate) fn suffix_limits(\n",
            "    flush_ns: u32,\n",
            "    queue_blocks: usize,\n",
            "    oldest_ns: u64,\n",
            "    uncertified: u64,\n",
            ") -> crate::storage::recovery::suffix::SuffixLimits {\n",
            "    crate::storage::recovery::suffix::SuffixLimits {\n",
            "        flush_ns,\n",
            "        queue_blocks,\n",
            "        oldest_ns,\n",
            "        uncertified,\n",
            "        rest_ns: 50_000_000,\n",
            "    }\n",
            "}\n",
        ),
        concat!(
            "/// The limits of a suffix log that a case opens: the four values given, which are the members the start commit's limits hold, with `flush_ns` in that type's `u64`.\n",
            "#[cfg(test)]\n",
            "pub(crate) fn suffix_limits(\n",
            "    flush_ns: u32,\n",
            "    queue_blocks: usize,\n",
            "    oldest_ns: u64,\n",
            "    uncertified: u64,\n",
            ") -> crate::storage::recovery::suffix::SuffixLimits {\n",
            "    crate::storage::recovery::suffix::SuffixLimits {\n",
            "        flush_ns: u64::from(flush_ns),\n",
            "        queue_blocks,\n",
            "        oldest_ns,\n",
            "        uncertified,\n",
            "    }\n",
            "}\n",
        ),
    ),
    (
        RUN,
        "    volume.checkpoint_run()\n",
        concat!("    let _ = volume;\n", "    1\n"),
    ),
    (
        RUN,
        "    volume.stage_unit_run(possible, stage, (unit, count))\n",
        concat!(
            "    match count {\n",
            "        1 => volume.stage_unit_write(possible, stage, unit),\n",
            "        _ => Err(crate::storage::UnitRefused::Range),\n",
            "    }\n",
        ),
    ),
    (
        RUN,
        "    crate::storage::UnitDone::Written { slot, unit, count }\n",
        concat!(
            "    let _ = count;\n",
            "    crate::storage::UnitDone::Written { slot, unit }\n",
        ),
    ),
    (
        RUN,
        "    (report.writes_submitted, report.write_members)\n",
        "    (report.writes_submitted, report.writes_submitted)\n",
    ),
    (
        VERDICT,
        concat!(
            "\n",
            "#[cfg(test)]\n",
            "mod verdict_tests {\n",
            "    use super::super::ops::{Op, Outcome};\n",
            "    use super::super::owner::{CellRig, Opened, Storages, stop};\n",
            "    use super::super::owner_tests::{\n",
            "        KEYS, Scratch, all, clean_stop, drive, opened, private, put, shape, zero,\n",
            "    };\n",
            "    use super::super::sim::Sim;\n",
            "    use super::super::state;\n",
            "    use super::{area, seal};\n",
            "    use crate::failover::records::ACTIVATION_UNIT;\n",
            "    use crate::storage::Disk;\n",
            "    use crate::storage::PersistenceProfile;\n",
            "    use crate::storage::device::BlockWrite;\n",
            "    use crate::storage::recovery::AreaRefusal;\n",
            "    use crate::storage::test_platform::TestPlatform;\n",
            "    use crate::storage::volume_fixture::OneBlock;\n",
            "\n",
            "    #[test]\n",
            "    fn the_seal_holds_no_verdict_until_the_storage_does_and_then_the_storage_s() {\n",
            "        let storage = crate::storage::owner_fixture::storage(2);\n",
            "        assert!(seal(&storage).is_none());\n",
            "        for write in [BlockWrite::Sealed, BlockWrite::Atomic] {\n",
            "            storage.set_block_write(write).unwrap();\n",
            "            assert_eq!(seal(&storage).map(|(_, held)| held), Some(write));\n",
            "        }\n",
            "    }\n",
            "\n",
            "    /// The fixture's 4096-byte unit distinguishes the two verdicts: `Area::new` accepts it under `Atomic` and returns `AreaRefusal::SealedUnit` under `Sealed`.\n",
            "    #[test]\n",
            "    fn the_area_is_built_under_the_block_write_verdict_of_the_attach_facts() {\n",
            "        let mut facts = crate::storage::volume_fixture::facts_for(1 << 22, 16_384);\n",
            "        let profile = PersistenceProfile::derive(&facts).expect(\"the fixture's profile derives\");\n",
            "        let units = ACTIVATION_UNIT + 1;\n",
            "        facts.block_write = BlockWrite::Atomic;\n",
            "        let atomic = area(profile.clone(), units, &facts).map(|area| area.block_write());\n",
            "        assert_eq!(atomic, Ok(BlockWrite::Atomic));\n",
            "        facts.block_write = BlockWrite::Sealed;\n",
            "        let sealed = area(profile, units, &facts).map(|area| area.block_write());\n",
            "        assert_eq!(sealed, Err(AreaRefusal::SealedUnit { unit: 4096 }));\n",
            "    }\n",
            "\n",
            "    #[test]\n",
            "    fn zeroing_under_the_sealed_verdict_leaves_no_saved_state() {\n",
            "        let _facts = OneBlock::hold(BlockWrite::Sealed);\n",
            "        let scratch = Scratch::new();\n",
            "        let arena = shape().arena(TestPlatform::heap(4096));\n",
            "        let mut rig = Sim::new(&arena, shape().bytes);\n",
            "        let storages = Storages::default();\n",
            "        let (record, mut tenure) = opened(&mut rig, scratch.path(), &storages);\n",
            "        assert_eq!((record.open, record.owner_file), (Opened::Cold, false));\n",
            "        let filled = drive(&mut rig, scratch.path(), &mut tenure, &all(Op::Fill));\n",
            "        assert_eq!(filled, vec![Outcome::Acked; KEYS as usize]);\n",
            "        clean_stop(&mut rig, tenure).unwrap();\n",
            "        let disk = rig.driver().unwrap();\n",
            "        let held = disk.attach_facts().map(|facts| facts.block_write);\n",
            "        rig.stop_driver(disk).unwrap();\n",
            "        assert_eq!(held, Some(BlockWrite::Sealed));\n",
            "        assert!(state::read(scratch.path(), state::OWNER).unwrap().is_some());\n",
            "        let store = scratch.path().join(crate::soak::STORE_DIR);\n",
            "        private(&store);\n",
            "        put(&store.join(\"watermark\"), b\"x\").unwrap();\n",
            "        let prefix = shape().layout().unwrap().units as usize * crate::storage::IO_UNIT;\n",
            "        let marked = prefix + 4 * crate::storage::IO_UNIT;\n",
            "        rig.media.borrow_mut()[..marked].fill(0xA5);\n",
            "        let payload = rig.media.borrow()[prefix..].to_vec();\n",
            "\n",
            "        zero(&mut rig, scratch.path(), &shape()).unwrap();\n",
            "        assert!(rig.media.borrow()[..prefix].iter().all(|&byte| byte == 0));\n",
            "        assert!(rig.media.borrow()[prefix..] == payload[..]);\n",
            "        assert_eq!(state::read(scratch.path(), state::OWNER).unwrap(), None);\n",
            "        assert!(!store.exists());\n",
            "        assert!(!scratch.path().join(\"soak-store.removed\").exists());\n",
            "        let storages = Storages::default();\n",
            "        let (record, tenure) = opened(&mut rig, scratch.path(), &storages);\n",
            "        assert_eq!(\n",
            "            (record.open, record.owner_file, record.fallback),\n",
            "            (Opened::Cold, false, false)\n",
            "        );\n",
            "        assert!(rig.media.borrow()[..prefix].iter().any(|&byte| byte != 0));\n",
            "        stop(&mut rig, tenure).unwrap();\n",
            "    }\n",
            "}\n",
        ),
        "",
    ),
    (
        FORWARD,
        "/// `Capped`'s `Disk` impl in `cell/cap.rs` invokes `forward_single_reach!`.\n",
        "",
    ),
    (FORWARD, FORWARD_HEAD, FORWARD_START),
    (FORWARD, LIST_HEAD, LIST_START),
    (DRY, DRY_HEAD, DRY_START),
    (FORWARD, "\n#[cfg(test)]\nmod forward_tests;\n", ""),
    (
        REFUSAL,
        concat!(
            "    ($($case:item)*) => {\n",
            "        $(\n",
            "            #[cfg(debug_assertions)]\n",
            "            $case\n",
            "        )*\n",
            "    };\n",
        ),
        "    ($($case:item)*) => {};\n",
    ),
    (
        ADAPTER,
        concat!(
            "    if nvme.kind != DeviceKind::Ebs {\n",
            "        return Err(\"the mappings file records a device of another kind\".to_owned());\n",
            "    }\n",
            "    if serial_of(&nvme.volume).as_deref() != Some(nvme.serial.as_str()) {\n",
            "        return Err(\"the mappings file records a serial of another volume ID\".to_owned());\n",
            "    }\n",
            "    let recorded = Recorded(nvme.clone(), mappings.clone());\n",
        ),
        concat!(
            "    let serial = serial_of(&nvme.volume).ok_or(\"the mappings file records no volume ID\")?;\n",
            "    let recorded = Recorded {\n",
            "        nvme: nvme.clone(),\n",
            "        serial,\n",
            "        whole: mappings.clone(),\n",
            "    };\n",
        ),
    ),
    (
        ADAPTER,
        "pub(crate) fn prepare_state_dir(state: &Path, owner: u32) -> io::Result<()> {\n",
        concat!(
            "fn owner_ruled(owner: u32) -> bool {\n",
            "    let overflow = fs::read_to_string(\"/proc/sys/kernel/overflowuid\").ok();\n",
            "    super::measure::owner_apart(owner, overflow.as_deref())\n",
            "}\n",
            "\n",
            "pub(crate) fn prepare_state_dir(state: &Path, owner: u32) -> io::Result<()> {\n",
            "    if !owner_ruled(owner) {\n",
            "        return Err(io::ErrorKind::PermissionDenied.into());\n",
            "    }\n",
        ),
    ),
    (
        ADAPTER,
        concat!(
            "/// `recorded_serial` returns `Ok(None)` for a missing mappings record of `state`, and `Err` for a record whose stored boot ID fails `boot_id` or whose stored instance ID fails `instance_id`.\n",
            "/// It returns `Ok(Some(serial))` for a format 4 record that `standing` admits or a valid format 3 record, and `Err` for every other record.\n",
        ),
        concat!(
            "/// `recorded_serial` returns `Ok(None)` for a missing mappings record of `state`. For a format 3 record it checks the\n",
            "/// stored boot ID with `boot_id` and the stored instance ID with `instance_id` before `standing`, and returns\n",
            "/// `Ok(Some(serial))` when both pass and `standing` admits the record. It returns `Err` for every other record.\n",
        ),
    ),
    (
        ADAPTER,
        concat!(
            "\n",
            "/// `exercised` returns `Err` if the stored boot ID fails `boot_id` or the stored instance ID fails `instance_id`. When both IDs pass, `exercised` returns the serial of a format 4 record that `volume_alone` admits. An `ebs` or `hdd` record holds the serial of its volume ID. For any cache name, an `nvme` record holds its stated serial in the form `bind::is_serial` accepts.\n",
            "fn exercised(mappings: &Mappings) -> Result<String, String> {\n",
            "    if !boot_id(&mappings.boot) {\n",
            "        return Err(\"the mappings record: a stored boot ID that is empty or malformed\".to_owned());\n",
            "    }\n",
            "    if !instance_id(&mappings.instance) {\n",
            "        return Err(format!(\"the mappings record: {UNFORMED_INSTANCE}\"));\n",
            "    }\n",
            "    let nvme = volume_alone(mappings)?;\n",
            "    let (held, rule) = match nvme.kind {\n",
            "        DeviceKind::Ebs | DeviceKind::Hdd => (\n",
            "            serial_of(&nvme.volume).as_deref() == Some(nvme.serial.as_str()),\n",
            "            \"a serial of another volume ID\",\n",
            "        ),\n",
            "        DeviceKind::Nvme => (\n",
            "            bind::is_serial(&nvme.serial),\n",
            "            \"a serial outside a stated serial's form\",\n",
            "        ),\n",
            "    };\n",
            "    match held {\n",
            "        true => Ok(nvme.serial.clone()),\n",
            "        false => Err(format!(\"the mappings file records {rule}\")),\n",
            "    }\n",
            "}\n",
            "\n",
            "/// `exercise_serial` is the read ahead of the exercise's `fill` and `check`. It returns `Ok(None)` for a missing mappings record of `state` and `Ok(Some(serial))` for a format 4 record that `exercised` admits or a valid format 3 record. It returns `Err` for every other record.\n",
            "pub(crate) fn exercise_serial(state: &Path) -> Result<Option<String>, String> {\n",
            "    mappings_serial(state, exercised)\n",
            "}\n",
            "\n",
            "pub(crate) fn attached_volume(state: &Path) -> Result<Option<String>, String> {\n",
            "    let volume = Cell::new(None);\n",
            "    let read = mappings_serial(state, |mappings| {\n",
            "        let serial = exercised(mappings)?;\n",
            "        let nvme = volume_alone(mappings)?;\n",
            "        let reach = bind::identity_reach(nvme.kind, nvme.pci);\n",
            "        let attached = reach == crate::failover::records::Reach::Attached;\n",
            "        volume.set(attached.then(|| nvme.volume.clone()));\n",
            "        Ok(serial)\n",
            "    })?;\n",
            "    read.ok_or(\"the mappings record: none stands\")?;\n",
            "    Ok(volume.into_inner())\n",
            "}\n",
        ),
        concat!(
            "\n",
            "/// `exercise_serial` is the read ahead of the exercise's `fill` and `check`. The start form's record holds no kind, so the read is `recorded_serial`.\n",
            "pub(crate) fn exercise_serial(state: &Path) -> Result<Option<String>, String> {\n",
            "    recorded_serial(state)\n",
            "}\n",
            "\n",
            "/// `attached_volume` returns `Ok(None)` for every mappings record that `recorded_serial` accepts.\n",
            "///\n",
            "/// # Errors\n",
            "///\n",
            "/// `attached_volume` returns `Err` for a missing mappings record and for a record that `recorded_serial` refuses.\n",
            "pub(crate) fn attached_volume(state: &Path) -> Result<Option<String>, String> {\n",
            "    recorded_serial(state)?.ok_or(\"the mappings record: none stands\")?;\n",
            "    Ok(None)\n",
            "}\n",
        ),
    ),
    (
        ADAPTER,
        concat!(
            "    Mappings::decoded(text.as_bytes().to_vec()).map(|(record, _)| record)\n",
            "}\n",
            "\n",
            "fn parsed(text: &str) -> Result<Mappings, MappingsError> {\n",
            "    Mappings::parsed(text)\n",
            "}\n",
            "\n",
            "const EBS_PCI: &str = \"1d0f:8061\";\n",
            "const NO_VOLUME_ID: &str = \"no-volume-id\";\n",
            "\n",
            "/// A format 3 record states no kind, serial or PCI pair for its volume, and the format 4 reader requires all three.\n",
            "/// `format_4_of` supplies the kind `ebs`, `EBS_PCI` and the serial of the volume ID, so that reader decides whether\n",
            "/// a format 3 record reads whole. A volume line of another form takes the serial `NO_VOLUME_ID`, which `standing`\n",
            "/// refuses.\n",
            "fn format_4_of(text: &str) -> Option<String> {\n",
            "    let format = text.lines().find(|line| *line == \"format=3\")?;\n",
            "    let version = format.as_ptr().addr() - text.as_ptr().addr() + \"format=\".len();\n",
            "    let mut restated = String::new();\n",
            "    if text.lines().any(|line| line.starts_with(\"nvme.\")) {\n",
            "        let volume = (text.lines()).find_map(|line| line.strip_prefix(\"nvme.volume=\"));\n",
            "        let serial = volume.and_then(serial_of);\n",
            "        let serial = serial.as_deref().unwrap_or(NO_VOLUME_ID);\n",
            "        restated = format!(\"nvme.kind=ebs\\nnvme.serial={serial}\\nnvme.pci={EBS_PCI}\\n\");\n",
            "    }\n",
            "    // The conversion preserves the original line endings, including a bare final CR and trailing blank lines.\n",
            "    restated.push_str(&text[..version]);\n",
            "    restated.push('4');\n",
            "    restated.push_str(&text[version + 1..]);\n",
            "    Some(restated)\n",
            "}\n",
            "\n",
            "fn restated(text: &str) -> Result<Option<Mappings>, String> {\n",
            "    Ok(format_4_of(text).and_then(|text| parsed(&text).ok()))\n",
        ),
        concat!(
            "    parsed(text)\n",
            "}\n",
            "\n",
            "/// `parsed` reads `text` with the start commit's `Mappings::read`, which takes a path, since that commit's parser of\n",
            "/// a text is private to its module. It writes `text` to an anonymous memory file and hands over that file's\n",
            "/// `/proc/self/fd` path. A failure of the memory file or of the write is `MappingsError::Io`.\n",
            "fn parsed(text: &str) -> Result<Mappings, MappingsError> {\n",
            "    use std::io::Write;\n",
            "    let mut image = super::tools::anonymous(libc::MFD_CLOEXEC).map_err(MappingsError::Io)?;\n",
            "    (image.write_all(text.as_bytes())).map_err(MappingsError::Io)?;\n",
            "    Mappings::read(Path::new(&format!(\"/proc/self/fd/{}\", image.as_raw_fd())))\n",
            "}\n",
            "\n",
            "const STATED: [&str; 3] = [\"nvme.kind=\", \"nvme.serial=\", \"nvme.pci=\"];\n",
            "\n",
            "/// A format 5 record holds one `MARKS` line for each device it records: `nvme.mark` for its volume and `eni.mark`\n",
            "/// for its ENI.\n",
            "const MARKS: [&str; 2] = [\"nvme.mark=\", \"eni.mark=\"];\n",
            "\n",
            "/// `stated_whole` returns true where the three values that a format 4 record states for its volume are well formed.\n",
            "/// `kind` is `ebs`, `nvme` or `hdd`. `serial` is 1 to 20 printable ASCII bytes with no space and no `=`, or `vol`\n",
            "/// and hexadecimal digits of any count. `pci` is two numbers of four lowercase hexadecimal digits joined by `:`.\n",
            "fn stated_whole(kind: &str, serial: &str, pci: &str) -> bool {\n",
            "    let hex = |part: &str| {\n",
            "        part.len() == 4 && (part.bytes()).all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))\n",
            "    };\n",
            "    let printable = |byte: u8| (b'!'..=b'~').contains(&byte) && byte != b'=';\n",
            "    let stated = (1..=20).contains(&serial.len()) && serial.bytes().all(printable);\n",
            "    matches!(kind, \"ebs\" | \"nvme\" | \"hdd\")\n",
            "        && (stated || serial_of(serial).as_deref() == Some(serial))\n",
            "        && (pci.split_once(':')).is_some_and(|(vendor, device)| hex(vendor) && hex(device))\n",
            "}\n",
            "\n",
            "/// `format_3_of` rewrites the format 4 record `text` into format 3, the one format that the start commit reads:\n",
            "/// `format=4` becomes `format=3`, the `STATED` lines go with their line endings, and every other byte stays. Beside\n",
            "/// the rewritten text it returns the volume's stated kind and serial, or `None` for a record of no volume.\n",
            "///\n",
            "/// It returns `None` for the whole where no line reads `format=4`, where a `STATED` line stands twice, where a\n",
            "/// volume lacks one of the three, where a record of no volume holds one, and where `stated_whole` returns false.\n",
            "fn format_3_of(text: &str) -> Option<(String, Option<(&str, &str)>)> {\n",
            "    let at = |line: &str| line.as_ptr().addr() - text.as_ptr().addr();\n",
            "    let format = (text.lines()).find(|line| matches!(*line, \"format=4\" | \"format=5\"))?;\n",
            "    let version = at(format) + \"format=\".len();\n",
            "    let mut stated: [Option<&str>; 3] = [None; 3];\n",
            "    let mut marks: [Option<&str>; 2] = [None; 2];\n",
            "    let mut recorded = [false; 2];\n",
            "    for line in text.lines() {\n",
            "        let field = STATED.iter().position(|key| line.starts_with(key));\n",
            "        let device = MARKS.iter().position(|key| line.starts_with(key));\n",
            "        match (field, device) {\n",
            "            (Some(field), _) if stated[field].replace(line).is_some() => return None,\n",
            "            (_, Some(device)) if marks[device].replace(line).is_some() => return None,\n",
            "            (None, None) => {\n",
            "                recorded[0] |= line.starts_with(\"nvme.\");\n",
            "                recorded[1] |= line.starts_with(\"eni.\");\n",
            "            }\n",
            "            _ => {}\n",
            "        }\n",
            "    }\n",
            "    let volume = recorded[0];\n",
            "    for (device, line) in marks.iter().enumerate() {\n",
            "        let owed = format == \"format=5\" && recorded[device];\n",
            "        let mark = line.map(|line| &line[MARKS[device].len()..]);\n",
            "        let whole = |mark: &str| {\n",
            "            mark.parse::<u64>()\n",
            "                .is_ok_and(|read| read.to_string() == mark)\n",
            "        };\n",
            "        let held = match mark {\n",
            "            Some(mark) => owed && whole(mark),\n",
            "            None => !owed,\n",
            "        };\n",
            "        if !held {\n",
            "            return None;\n",
            "        }\n",
            "    }\n",
            "    let value = |field: usize| stated[field].map(|line| &line[STATED[field].len()..]);\n",
            "    let fields = match (value(0), value(1), value(2)) {\n",
            "        (Some(kind), Some(serial), Some(pci)) if volume && stated_whole(kind, serial, pci) => {\n",
            "            Some((kind, serial))\n",
            "        }\n",
            "        (None, None, None) if !volume => None,\n",
            "        _ => return None,\n",
            "    };\n",
            "    let mut cuts = vec![(version, version + 1, \"3\")];\n",
            "    for line in stated.into_iter().chain(marks).flatten() {\n",
            "        let end = at(line) + line.len();\n",
            "        let ending = match &text[end..] {\n",
            "            rest if rest.starts_with(\"\\r\\n\") => 2,\n",
            "            rest if rest.starts_with('\\n') => 1,\n",
            "            _ => 0,\n",
            "        };\n",
            "        cuts.push((at(line), end + ending, \"\"));\n",
            "    }\n",
            "    cuts.sort_unstable();\n",
            "    let mut restated = String::with_capacity(text.len());\n",
            "    let mut from = 0;\n",
            "    for (start, end, with) in cuts {\n",
            "        restated.push_str(&text[from..start]);\n",
            "        restated.push_str(with);\n",
            "        from = end;\n",
            "    }\n",
            "    restated.push_str(&text[from..]);\n",
            "    Some((restated, fields))\n",
            "}\n",
            "\n",
            "/// `restated` reads the format 4 record `text` through `format_3_of` and holds the stated kind and serial to the\n",
            "/// volume that `parsed` returns. It returns `Ok(None)` where `format_3_of` rewrites nothing and where the rewritten\n",
            "/// text does not parse.\n",
            "///\n",
            "/// # Errors\n",
            "///\n",
            "/// `restated` returns the refusal of `volume_alone`, and one of its own where the stated kind is not `ebs` or the\n",
            "/// stated serial is not the one that the record's volume ID gives.\n",
            "fn restated(text: &str) -> Result<Option<Mappings>, String> {\n",
            "    let Some((restated, stated)) = format_3_of(text) else {\n",
            "        return Ok(None);\n",
            "    };\n",
            "    let Ok(mappings) = parsed(&restated) else {\n",
            "        return Ok(None);\n",
            "    };\n",
            "    let nvme = volume_alone(&mappings)?;\n",
            "    if let Some((kind, serial)) = stated {\n",
            "        if kind != \"ebs\" {\n",
            "            return Err(\"the mappings file records a device of another kind\".to_owned());\n",
            "        }\n",
            "        if serial_of(&nvme.volume).as_deref() != Some(serial) {\n",
            "            return Err(\"the mappings file records a serial of another volume ID\".to_owned());\n",
            "        }\n",
            "    }\n",
            "    Ok(Some(mappings))\n",
        ),
    ),
    (
        ADAPTER,
        concat!(
            "pub(crate) fn staging_refused(error: &io::Error) -> bool {\n",
            "    bind::Unconfirmed::of(error) == Some(bind::Unconfirmed::Staging)\n",
            "}\n",
            "\n",
            "pub(crate) fn staged_record(name: &[u8]) -> Option<&[u8]> {\n",
            "    bind::staged_record(name)\n",
            "}\n",
            "\n",
            "pub(crate) fn swept(name: &[u8]) -> bool {\n",
            "    bind::swept",
            "_name(name)\n",
            "}\n",
            "\n",
            "pub(crate) fn install_refused(error: &io::Error) -> bool {\n",
            "    bind::Unconfirmed::of(error) == Some(bind::Unconfirmed::Installed)\n",
            "}\n",
            "\n",
            "pub(crate) fn installed_unsynced(error: &io::Error) -> bool {\n",
            "    bind::Unsynced::of(error)\n",
            "}\n",
            "\n",
            "pub(crate) fn records_refused(panic: &(dyn std::any::Any + Send)) -> bool {\n",
            "    panic.is::<crate::",
            "soak::RecordsRefused>()\n",
            "}\n",
            "\n",
            "/// `written` writes `bytes` to `path` through the record writer and returns the written file beside the writer's\n",
            "/// answer behind its rename, so the file is handed back also where that answer is an error. An outer error\n",
            "/// precedes a completed rename and hands no file back.\n",
            "pub(crate) fn written(path: &Path, bytes: &[u8]) -> io::Result<(File, io::Result<()>)> {\n",
            "    let mut told = |line: String| super::said::said(format_args!(\"{line}\"));\n",
            "    Mappings::write_kept_answered(path, bytes, &mut told)\n",
            "}\n",
            "\n",
            "pub(crate) fn held_state(lock: &OwnerLock) -> PathBuf {\n",
            "    lock.0.directory().anchored()\n",
            "}\n",
            "\n",
            "pub(crate) fn state_held(lock: Option<&OwnerLock>, state: &Path) -> Result<(), String> {\n",
            "    let Some(lock) = lock else {\n",
            "        return Ok(());\n",
            "    };\n",
            "    let named = fs::symlink_metadata(state).and_then(|named| lock.0.directory().is(&named));\n",
            "    match named {\n",
            "        Ok(true) => Ok(()),\n",
            "        Ok(false) => {\n",
            "            Err(\"the state directory's path names another directory than the locked one\".to_owned())\n",
            "        }\n",
            "        Err(error) => Err(format!(\"the state directory: {:?}\", error.kind())),\n",
            "    }\n",
            "}\n",
            "\n",
            "pub(crate) fn removed(dir: &Path, name: &str) -> io::Result<()> {\n",
            "    Mappings::remove_in(&bind::HeldDirectory::open(dir)?, name.as_ref())\n",
            "}\n",
            "\n",
            "fn record_discarded(lock: &OwnerLock) -> io::Result<()> {\n",
            "    Mappings::discard_in(lock.0.directory(), DISCARD.as_ref())\n",
            "}\n",
            "\n",
            "pub(crate) fn state_admitted(lock: &OwnerLock) -> Result<(), String> {\n",
            "    (lock.0.check_authority_directory())\n",
            "        .map(drop)\n",
            "        .map_err(|error| format!(\"{error:?}\"))\n",
            "}\n",
            "\n",
            "#[cfg(test)]\n",
            "pub(crate) fn scratch_base(base: PathBuf) -> PathBuf {\n",
            "    bind::fixture::disk_base(base)\n",
            "}\n",
            "\n",
            "#[cfg(test)]\n",
            "pub(crate) type Roots = bind::authority_tests::Roots;\n",
            "\n",
            "#[cfg(test)]\n",
            "pub(crate) fn volatile_at(root: PathBuf) -> Roots {\n",
            "    Roots::named(vec![root])\n",
            "}\n",
            "\n",
            "#[cfg(test)]\n",
            "pub(crate) type Typed = bind::authority_tests::Typed;\n",
            "\n",
            "#[cfg(test)]\n",
            "pub(crate) fn typed_as(dir: &Path, answer: Result<libc::c_long, i32>) -> Typed {\n",
            "    Typed::new(dir, answer)\n",
            "}\n",
        ),
        concat!(
            "pub(crate) fn staging_refused(_error: &io::Error) -> bool {\n",
            "    false\n",
            "}\n",
            "\n",
            "pub(crate) fn staged_record(name: &[u8]) -> Option<&[u8]> {\n",
            "    name.strip_suffix(b\".tmp\")\n",
            "}\n",
            "\n",
            "pub(crate) fn swept(_name: &[u8]) -> bool {\n",
            "    false\n",
            "}\n",
            "\n",
            "pub(crate) fn install_refused(_error: &io::Error) -> bool {\n",
            "    false\n",
            "}\n",
            "\n",
            "pub(crate) fn installed_unsynced(_error: &io::Error) -> bool {\n",
            "    false\n",
            "}\n",
            "\n",
            "pub(crate) fn records_refused(_panic: &(dyn std::any::Any + Send)) -> bool {\n",
            "    false\n",
            "}\n",
            "\n",
            "/// `stepped` runs `call` as the step `at` of [`written`]. A test build first reads the record writer's script of\n",
            "/// the calling thread, as the start commit's writer does at each of its own steps: the script's observer runs,\n",
            "/// the step is recorded as reached with the outcome scripted for this occurrence, and a scripted errno fails\n",
            "/// the step ahead of `call`. A short outcome panics at every step.\n",
            "fn stepped<T>(\n",
            "    _at: bind::record_step::RecordStep,\n",
            "    call: impl FnOnce() -> io::Result<T>,\n",
            ") -> io::Result<T> {\n",
            "    #[cfg(test)]\n",
            "    {\n",
            "        let scripted = SCRIPT.with(|script| {\n",
            "            let mut script = script.borrow_mut();\n",
            "            let script = script.as_mut()?;\n",
            "            (script.observe)(_at);\n",
            "            let next = script.outcomes.iter().position(|(step, _)| *step == _at);\n",
            "            let outcome = next.map(|next| script.outcomes.remove(next).1);\n",
            "            script.reached.push((_at, outcome));\n",
            "            outcome\n",
            "        });\n",
            "        match scripted {\n",
            "            Some(Scripted::Errno(errno)) => return Err(io::Error::from_raw_os_error(errno)),\n",
            "            Some(Scripted::Short(_)) => panic!(\"a short outcome is scripted at {_at:?}\"),\n",
            "            Some(Scripted::Pass) | None => {}\n",
            "        }\n",
            "    }\n",
            "    call()\n",
            "}\n",
            "\n",
            "/// `Staged` passes each write of the staging file through the step `Write`, so a write of no byte reaches no\n",
            "/// step, as under the start commit's writer.\n",
            "struct Staged<'f>(&'f File);\n",
            "\n",
            "impl io::Write for Staged<'_> {\n",
            "    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {\n",
            "        let mut file = self.0;\n",
            "        stepped(bind::record_step::RecordStep::Write, || {\n",
            "            io::Write::write(&mut file, bytes)\n",
            "        })\n",
            "    }\n",
            "\n",
            "    fn flush(&mut self) -> io::Result<()> {\n",
            "        Ok(())\n",
            "    }\n",
            "}\n",
            "\n",
            "/// `written` writes `bytes` to `path` through the harness's own writer and returns the written file beside the\n",
            "/// result of the directory's open and sync behind the rename, so the file is handed back also where that\n",
            "/// result is an error. An outer error precedes a completed rename and hands no file back.\n",
            "///\n",
            "/// The writer takes the steps of the start commit's `Mappings::write_kept` in that writer's order and with its\n",
            "/// mode, but for its unlink and its cleanup. It reaches that writer's first step, `TemporaryUnlink`, for the\n",
            "/// script's count of a publication's steps alone and unlinks nothing there, so a file of another writer that\n",
            "/// stands at the staging name ahead of the write is not removed. It creates the staging file at `path` with\n",
            "/// `.tmp` behind it exclusively: an entry that stands at the staging name refuses the write with\n",
            "/// `AlreadyExists` and stays, a file that an ended write left there included. It writes the bytes, syncs the\n",
            "/// file, renames it over `path`, and opens and syncs the directory. Behind a failed write, file sync or rename\n",
            "/// it unlinks the staging name where one look, with no link followed, reads the device and inode of the file\n",
            "/// this call created; the look and the unlink are two calls, and an entry that takes the staging name between\n",
            "/// them is unlinked. Behind the rename it unlinks nothing and takes no look at `path`.\n",
            "pub(crate) fn written(path: &Path, bytes: &[u8]) -> io::Result<(File, io::Result<()>)> {\n",
            "    use bind::record_step::RecordStep;\n",
            "    let mut staging = path.as_os_str().to_owned();\n",
            "    staging.push(\".tmp\");\n",
            "    let staging = PathBuf::from(staging);\n",
            "    let _ = stepped(RecordStep::TemporaryUnlink, || Ok(()));\n",
            "    let file = stepped(RecordStep::Create, || {\n",
            "        OpenOptions::new()\n",
            "            .write(true)\n",
            "            .create_new(true)\n",
            "            .mode(0o600)\n",
            "            .custom_flags(libc::O_NOFOLLOW)\n",
            "            .open(&staging)\n",
            "    })?;\n",
            "    let renamed = io::Write::write_all(&mut Staged(&file), bytes)\n",
            "        .and_then(|()| stepped(RecordStep::FileSync, || file.sync_all()))\n",
            "        .and_then(|()| stepped(RecordStep::Rename, || fs::rename(&staging, path)));\n",
            "    if let Err(error) = renamed {\n",
            "        let own = fs::symlink_metadata(&staging).and_then(|entry| Ok((entry, file.metadata()?)));\n",
            "        if own.is_ok_and(|(entry, own)| (entry.dev(), entry.ino()) == (own.dev(), own.ino())) {\n",
            "            let _ = fs::remove_file(&staging);\n",
            "        }\n",
            "        return Err(error);\n",
            "    }\n",
            "    Ok((file, Mappings::sync_directory_of(path)))\n",
            "}\n",
            "\n",
            "pub(crate) fn held_state(lock: &OwnerLock) -> PathBuf {\n",
            "    lock.0.state_dir().to_owned()\n",
            "}\n",
            "\n",
            "pub(crate) fn state_held(_lock: Option<&OwnerLock>, _state: &Path) -> Result<(), String> {\n",
            "    Ok(())\n",
            "}\n",
            "\n",
            "pub(crate) fn removed(dir: &Path, name: &str) -> io::Result<()> {\n",
            "    let path = dir.join(name);\n",
            "    match Mappings::discard(&path) {\n",
            "        Err(error) if error.kind() == io::ErrorKind::NotFound => Mappings::sync_directory_of(&path),\n",
            "        done => done,\n",
            "    }\n",
            "}\n",
            "\n",
            "fn record_discarded(lock: &OwnerLock) -> io::Result<()> {\n",
            "    Mappings::discard(&lock.0.state_dir().join(DISCARD))\n",
            "}\n",
            "\n",
            "pub(crate) fn state_admitted(lock: &OwnerLock) -> Result<(), String> {\n",
            "    let owner = (lock.0.check_authority_directory()).map_err(|error| format!(\"{error:?}\"))?;\n",
            "    match state_type(lock.0.state_dir()) {\n",
            "        Ok(kind) if owner_ruled(owner) && !matches!(kind, libc::TMPFS_MAGIC | RAMFS_MAGIC) => {\n",
            "            Ok(())\n",
            "        }\n",
            "        Ok(_) | Err(_) => Err(\"StateDirectory\".to_owned()),\n",
            "    }\n",
            "}\n",
            "\n",
            "/// The kernel defines `RAMFS_MAGIC` in `include/uapi/linux/magic.h`.\n",
            "const RAMFS_MAGIC: libc::c_long = 0x8584_58f6;\n",
            "\n",
            "fn state_type(dir: &Path) -> io::Result<libc::c_long> {\n",
            "    let flags = libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW;\n",
            "    let held = OpenOptions::new()\n",
            "        .read(true)\n",
            "        .custom_flags(flags)\n",
            "        .open(dir)?;\n",
            "    #[cfg(test)]\n",
            "    if let Some((at, answer)) = TYPED.get() {\n",
            "        let meta = held.metadata()?;\n",
            "        if at == (meta.dev(), meta.ino()) {\n",
            "            return answer.map_err(io::Error::from_raw_os_error);\n",
            "        }\n",
            "    }\n",
            "    let mut found = std::mem::MaybeUninit::<libc::statfs>::zeroed();\n",
            "    // SAFETY: `held` keeps its descriptor open across the call, and `found` is writable for one `statfs` record.\n",
            "    if unsafe { libc::fstatfs(held.as_raw_fd(), found.as_mut_ptr()) } != 0 {\n",
            "        return Err(io::Error::last_os_error());\n",
            "    }\n",
            "    // SAFETY: `statfs` holds integers alone, so the zeroed record is initialized whatever the call wrote.\n",
            "    Ok(unsafe { found.assume_init() }.f_type)\n",
            "}\n",
            "\n",
            "#[cfg(test)]\n",
            "type Answer = ((u64, u64), Result<libc::c_long, i32>);\n",
            "\n",
            "#[cfg(test)]\n",
            "thread_local! {\n",
            "    static TYPED: Cell<Option<Answer>> = const { Cell::new(None) };\n",
            "}\n",
            "\n",
            "#[cfg(test)]\n",
            "pub(crate) fn scratch_base(base: PathBuf) -> PathBuf {\n",
            "    base\n",
            "}\n",
            "\n",
            "#[cfg(test)]\n",
            "pub(crate) struct Roots(());\n",
            "\n",
            "#[cfg(test)]\n",
            "pub(crate) fn volatile_at(_root: PathBuf) -> Roots {\n",
            "    Roots(())\n",
            "}\n",
            "\n",
            "#[cfg(test)]\n",
            "pub(crate) struct Typed(());\n",
            "\n",
            "#[cfg(test)]\n",
            "impl Drop for Typed {\n",
            "    fn drop(&mut self) {\n",
            "        TYPED.set(None);\n",
            "    }\n",
            "}\n",
            "\n",
            "#[cfg(test)]\n",
            "pub(crate) fn typed_as(dir: &Path, answer: Result<libc::c_long, i32>) -> Typed {\n",
            "    let meta = fs::metadata(dir).unwrap();\n",
            "    TYPED.set(Some(((meta.dev(), meta.ino()), answer)));\n",
            "    Typed(())\n",
            "}\n",
        ),
    ),
    (
        ADAPTER,
        "/// The measure command's kinds accept a stated serial or a volume ID as a device serial.\npub(crate) fn serial_admitted(serial: &str) -> bool {\n    bind::is_serial(serial) || bind::is_volume_id(serial)\n",
        "/// `serial_admitted` is the volume ID rule: the start form's measure command has the EBS kind alone.\npub(crate) fn serial_admitted(serial: &str) -> bool {\n    bind::is_volume_id(serial)\n",
    ),
    (
        ADAPTER,
        "pub(crate) fn private_state_dir(state: &Path, owner: u32) -> Result<(), PathBuf> {\n",
        concat!(
            "pub(crate) fn private_state_dir(state: &Path, owner: u32) -> Result<(), PathBuf> {\n",
            "    if !owner_ruled(owner) {\n",
            "        return Err(state.to_owned());\n",
            "    }\n",
        ),
    ),
    (
        ADAPTER,
        "        let saved = self.record.0.original_override.as_deref().unwrap_or(\"\\n\");\n",
        concat!(
            "        let saved = self\n",
            "            .record\n",
            "            .nvme\n",
            "            .original_override\n",
            "            .as_deref()\n",
            "            .unwrap_or(\"\\n\");\n",
        ),
    ),
    (
        ADAPTER,
        concat!(
            "    fn start_listing<'k>(\n",
            "        &'k self,\n",
            "        program: &str,\n",
            "        args: &[&str],\n",
            "        stdout: Option<usize>,\n",
            "    ) -> io::Result<Box<dyn Started + 'k>> {\n",
            "        self.kernel.start_listing(program, args, stdout)\n",
            "    }\n",
            "\n",
            "    fn start_settled_listing<'k>(\n",
            "        &'k self,\n",
            "        program: &str,\n",
            "        args: &[&str],\n",
            "        census: Option<Box<Census<'k>>>,\n",
            "    ) -> io::Result<Box<dyn Started + 'k>> {\n",
            "        self.kernel.start_settled_listing(program, args, census)\n",
            "    }\n",
            "\n",
        ),
        "",
    ),
    (
        ADAPTER,
        concat!(
            "\n",
            "    fn open_device(&self, node: &Path, claim: bool) -> io::Result<File> {\n",
            "        self.kernel.open_device(node, claim)\n",
            "    }\n",
            "\n",
            "    fn device_geometry(&self, device: &File) -> io::Result<(u32, u64)> {\n",
            "        self.kernel.device_geometry(device)\n",
            "    }\n",
            "\n",
            "    fn block_size(&self, device: &File) -> io::Result<u32> {\n",
            "        self.kernel.block_size(device)\n",
            "    }\n",
            "\n",
            "    fn set_block_size(&self, device: &File, size: u32) -> io::Result<()> {\n",
            "        self.kernel.set_block_size(device, size)\n",
            "    }\n",
            "\n",
            "    fn sync_device(&self, device: &File) -> io::Result<()> {\n",
            "        self.kernel.sync_device(device)\n",
            "    }\n",
        ),
        "",
    ),
    (
        ADAPTER,
        "        device: Some(DeviceRequest::stated(None, serial, None)),\n",
        "        volume: Some(serial),\n",
    ),
    (
        ADAPTER,
        concat!(
            "    let named = DeviceRequest {\n",
            "        kind: DeviceKind::Ebs,\n",
            "        volume: serial,\n",
            "        serial: None,\n",
            "    };\n",
            "    request.device == Some(named) && request.eni.is_none() && request.others.is_empty()\n",
        ),
        "    request.volume == Some(serial) && request.eni.is_none() && request.others.is_empty()\n",
    ),
    (
        ADAPTER,
        "            Ok(mappings) => Ok(mappings.nvme.clone().map(|nvme| Recorded(nvme, mappings))),\n",
        concat!(
            "            Ok(mappings) => Ok((mappings.nvme.clone()).and_then(|nvme| {\n",
            "                serial_of(&nvme.volume).map(|serial| Recorded {\n",
            "                    nvme,\n",
            "                    serial,\n",
            "                    whole: mappings,\n",
            "                })\n",
            "            })),\n",
        ),
    ),
    (
        ADAPTER,
        "        &self.0.serial\n",
        "        &self.serial\n",
    ),
    (ADAPTER, "        &self.0.bdf\n", "        &self.nvme.bdf\n"),
    (ADAPTER, "        self.0.nsid\n", "        self.nvme.nsid\n"),
    (
        ADAPTER,
        "        self.0.capacity\n",
        "        self.nvme.capacity\n",
    ),
    (ADAPTER, "        &self.1\n", "        &self.whole\n"),
    (
        ADAPTER,
        concat!(
            "        self.0.nsid == expected.0.nsid\n",
            "            && self.0.sector_size == expected.0.sector_size\n",
            "            && self.0.capacity == expected.0.capacity\n",
        ),
        concat!(
            "        self.0.nsid == expected.nvme.nsid\n",
            "            && self.0.sector_size == expected.nvme.sector_size\n",
            "            && self.0.capacity == expected.nvme.capacity\n",
        ),
    ),
    (
        ADAPTER,
        concat!(
            "pub(crate) fn eio_on(dir: &Path) -> Scripted {\n",
            "    let meta = fs::metadata(dir).unwrap();\n",
            "    Scripted::ErrnoOn {\n",
            "        errno: libc::EIO,\n",
            "        device: meta.dev(),\n",
            "        inode: meta.ino(),\n",
            "    }\n",
        ),
        concat!(
            "pub(crate) fn eio_on(_dir: &Path) -> Scripted {\n",
            "    Scripted::Errno(libc::EIO)\n",
        ),
    ),
    (
        ADAPTER,
        concat!(
            "        let records = bind::fixture::mountinfo(table, \"/\");\n",
            "        let task = self.0.proc.join(\"thread-self\");\n",
            "        fs::create_dir_all(&task).unwrap();\n",
            "        fs::write(task.join(\"mountinfo\"), records).unwrap();\n",
        ),
        concat!(
            "        fs::write(self.0.proc.join(\"self/",
            "mounts\"), table).unwrap();\n",
        ),
    ),
    (
        ADAPTER,
        "            nvme.serial = serial.to_owned();\n",
        "",
    ),
    (
        ADAPTER,
        concat!(
            "        let mut other = self.0.clone();\n",
            "        other.nvme.as_mut()?.kind = DeviceKind::Nvme;\n",
            "        Some(Self(other))\n",
        ),
        "        None\n",
    ),
    (
        ADAPTER,
        concat!(
            "        let mut other = self.0.clone();\n",
            "        other.nvme.as_mut()?.kind = DeviceKind::Hdd;\n",
            "        Some(Self(other))\n",
        ),
        "        None\n",
    ),
    (
        ADAPTER,
        concat!(
            "        let mut other = self.0.clone();\n",
            "        other.nvme.as_mut()?.serial = serial.to_owned();\n",
            "        Some(Self(other))\n",
        ),
        concat!("        let _ = serial;\n", "        None\n"),
    ),
    (
        ADAPTER,
        "        format!(\"the mappings record of format 3: {key}={value}\")\n",
        concat!(
            "        let _ = value;\n",
            "        match key {\n",
            "            \"nvme.original_driver\" => {\n",
            "                \"the mappings file records another original driver than nvme\".to_owned()\n",
            "            }\n",
            "            _ => format!(\"the mappings record: Format({key:?})\"),\n",
            "        }\n",
        ),
    ),
    (
        ADAPTER,
        concat!("        let _ = text;\n", "        None\n"),
        "        Some(format_3_of(text).map(|(converted, _)| converted))\n",
    ),
    (
        ADAPTER,
        "        let added = [\"nvme.kind=\", \"nvme.serial=\", \"nvme.pci=\"];\n",
        "",
    ),
    (
        ADAPTER,
        concat!(
            "        assert!(version.ends_with(\"=4\"), \"{version}\");\n",
            "        let lines: Vec<&str> = (fields.lines())\n",
            "            .filter(|line| !added.iter().any(|key| line.starts_with(key)))\n",
            "            .collect();\n",
            "        let version = version.replace(\"=4\", \"=3\");\n",
            "        fs::write(&path, format!(\"{version}\\n{}\\n\", lines.join(\"\\n\"))).unwrap();\n",
        ),
        concat!(
            "        assert!(version.ends_with(\"=3\"), \"{version}\");\n",
            "        let version = version.replace(\"=3\", \"=4\");\n",
            "        let serial = (self.0.nvme.as_ref()).and_then(|nvme| serial_of(&nvme.volume));\n",
            "        let added = serial.map_or_else(String::new, |serial| {\n",
            "            format!(\"nvme.kind=ebs\\nnvme.serial={serial}\\nnvme.pci=1d0f:8061\\n\")\n",
            "        });\n",
            "        let at = fields.find(\"eni.\").unwrap_or(fields.len());\n",
            "        let (nvme, eni) = fields.split_at(at);\n",
            "        fs::write(&path, format!(\"{version}\\n{nvme}{added}{eni}\")).unwrap();\n",
        ),
    ),
    (
        ADAPTER,
        "    moved.0.bdf = bdf.to_owned();\n",
        "    moved.nvme.bdf = bdf.to_owned();\n",
    ),
    (
        ADAPTER,
        "    let held = &recorded.0;\n",
        "    let held = &recorded.nvme;\n",
    ),
    (
        ADAPTER,
        concat!(
            "        kind: held.kind,\n",
            "        serial: held.serial.clone(),\n",
            "        pci: held.pci,\n",
        ),
        "",
    ),
    (
        ATTACH,
        concat!(
            "pub(crate) fn detached(disk: SpdkDisk<'_>, undone: &crate::native::Unregistered) -> bool {\n",
            "    disk.detach(undone).is_ok()\n",
        ),
        concat!(
            "pub(crate) fn detached(mut disk: SpdkDisk<'_>, undone: &crate::native::Unregistered) -> bool {\n",
            "    disk.detach(undone)\n",
        ),
    ),
    (
        INSTALL,
        concat!("    crate::", "seccomp", "::install(filter, 0);\n"),
        INSTALL_START,
    ),
    (
        FIXTURE,
        concat!(
            "    crate::storage::test_volume",
            "_on(cpus, payload, units, slots)\n",
        ),
        FIXTURE_START,
    ),
    (
        PEAK,
        concat!("    Some(volume.recovery_report().warm_reads", "_peak)\n",),
        concat!("    let _ = volume;\n", "    None\n"),
    ),
    (
        DEVICE,
        concat!("pub(crate) struct DeviceDir(bind::Held", "Directory);\n"),
        "pub(crate) struct DeviceDir(File);\n",
    ),
    (
        DEVICE,
        concat!(
            "        let parent = bind::Held",
            "Directory::containing(dir);\n",
            "        match parent.and_then(|(parent, name)| parent.subdirectory(name)) {\n",
        ),
        concat!(
            "        let name = dir.file_name();\n",
            "        if !name.is_some_and(|name| dir.as_os_str().as_bytes().ends_with(name.as_bytes())) {\n",
            "            return Err(io::ErrorKind::InvalidInput.into());\n",
            "        }\n",
            "        let flags = libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW;\n",
            "        match (OpenOptions::new().read(true).custom_flags(flags)).open(dir) {\n",
        ),
    ),
    (
        DEVICE,
        "        self.0.anchored()\n",
        "        descriptor_path(&self.0)\n",
    ),
    (
        FORMAT_ID,
        "pub(crate) const FORMAT_IDS: bool = true;\n",
        "pub(crate) const FORMAT_IDS: bool = false;\n",
    ),
    (
        FORMAT_ID,
        concat!(
            "    (volume.format",
            "_id()).map(|format| u128::from_be_bytes(format.bytes()))\n",
        ),
        concat!("    let _ = volume;\n", "    None\n"),
    ),
    (
        PATCHES,
        concat!(
            "pub(crate) fn patch_sets() -> (Option<&'static str>, &'static str) {\n",
            "    (spdk_sys::INSTALL",
            "_PATCHES, spdk_sys::COMMIT",
            "_PATCHES)\n",
        ),
        concat!(
            "/// `start-form` labels both the install and commit patch sets.\n",
            "pub(crate) fn patch_sets() -> (Option<&'static str>, &'static str) {\n",
            "    (Some(\"start-form\"), \"start-form\")\n",
        ),
    ),
    (
        BUDGET,
        concat!(
            "pub(crate) fn attach_budget(kind: &str) -> usize {\n",
            "    match kind {\n",
            "        \"nvme\" | \"hdd\" => 1 << 30,\n",
            "        _ => super::owner::ENGINE_BUDGET,\n",
            "    }\n",
        ),
        concat!(
            "pub(crate) fn attach_budget(_kind: &str) -> usize {\n",
            "    super::owner::ENGINE_BUDGET\n",
        ),
    ),
    (
        CLOCKED,
        concat!(
            "pub(crate) const CLOCK_READ_ATTEMPTS: u32 = 4;\n",
            "pub(crate) const CLOCK_BRACKET_NS: u64 = 1_000_000;\n",
            "pub(crate) const CLOCK_WORDS: &str = \"segment or scripted\";\n",
            "\n",
            "pub(crate) fn clock_segment(word: Option<&str>) -> Option<bool> {\n",
            "    match word {\n",
            "        None | Some(\"segment\") => Some(true),\n",
            "        Some(\"scripted\") => Some(false),\n",
            "        Some(_) => None,\n",
            "    }\n",
            "}\n",
            "\n",
            "pub(crate) fn segment_at(\n",
            "    segment: &Path,\n",
            "    marker: &Path,\n",
            "    stopped: &dyn Fn() -> bool,\n",
            ") -> Result<crate::storage::SegmentV2, String> {\n",
            "    let opened = crate::storage::SegmentV2::open_waiting(\n",
            "        segment,\n",
            "        marker,\n",
            "        CLOCK.scale,\n",
            "        CLOCK_READ_ATTEMPTS,\n",
            "        CLOCK_BRACKET_NS,\n",
            "        crate::storage::portable::START_WAIT,\n",
            "        stopped,\n",
            "        CLOCK.max_uncertainty_ns,\n",
            "    );\n",
            "    opened.map_err(|error| format!(\"the shipped clock provider: {error:?}\"))\n",
            "}\n",
            "\n",
            "pub(crate) fn segment(\n",
            "    stopped: &dyn Fn() -> bool,\n",
            ") -> Result<Box<dyn crate::storage::PhysicalClock>, String> {\n",
            "    use crate::storage::portable::{DEFAULT_MARKER, DEFAULT_SEGMENT};\n",
            "    let (segment, marker) = (Path::new(DEFAULT_SEGMENT), Path::new(DEFAULT_MARKER));\n",
            "    Ok(Box::new(segment_at(segment, marker, stopped)?))\n",
            "}\n",
            "\n",
            "pub(crate) fn clock_said(report: &crate::storage::ClockReport) -> Result<(), String> {\n",
            "    use crate::storage::portable::Absent;\n",
            "    let absent = [\n",
            "        Absent::Untrusted,\n",
            "        Absent::WidthExceeded,\n",
            "        Absent::EarliestZero,\n",
            "        Absent::MonotonicUnavailable,\n",
            "        Absent::LiveDeadlinePassed,\n",
            "        Absent::Overflow,\n",
            "    ];\n",
            "    let counted = absent\n",
            "        .into_iter()\n",
            "        .find(|&cause| report.absent.of(cause) != 0);\n",
            "    match (report.trust, counted) {\n",
            "        (None, _) => Err(\"unread\".to_owned()),\n",
            "        (Some(crate::storage::Trust::Untrusted(cause)), _) => Err(format!(\"{cause:?}\")),\n",
            "        (Some(crate::storage::Trust::Trusted), Some(cause)) => Err(format!(\"absent {cause:?}\")),\n",
            "        (Some(crate::storage::Trust::Trusted), None) => Ok(()),\n",
            "    }\n",
            "}\n",
            "\n",
            "pub(crate) fn warm_clock<D: crate::storage::Disk>(\n",
            "    volume: &crate::storage::Volume<'_, '_, TestPlatform, D>,\n",
            ") -> Option<String> {\n",
            "    let (cause, reason) = {\n",
            "        let warm = &volume.recovery_report().warm;\n",
            "        (warm.cause, warm.reason)\n",
            "    };\n",
            "    if cause != Some(crate::storage::LoadCause::Clock) {\n",
            "        return None;\n",
            "    }\n",
            "    if let Some(crate::storage::Trust::Untrusted(cause)) = volume.report().clock.trust {\n",
            "        return Some(format!(\"{cause:?}\"));\n",
            "    }\n",
            "    reason.map(|reason| format!(\"warm load {reason:?}\"))\n",
            "}\n",
            "\n",
            "pub(crate) fn label(records: Option<&Records>) -> &'static str {\n",
            "    use crate::failover::records::LabelState;\n",
            "    let Some(records) = records else {\n",
            "        return \"shared\";\n",
            "    };\n",
            "    match records.enrolled().and_then(|read| read.value().label) {\n",
            "        None => \"unlabeled\",\n",
            "        Some(label) if label.state == LabelState::Committed => \"committed\",\n",
            "        Some(_) => \"pending\",\n",
            "    }\n",
            "}\n",
            "\n",
            "pub(crate) fn members_of(shape: &crate::storage::AttachShape) -> serde_json::Value {\n",
            "    serde_json::json!({\n",
            "        \"read_ops\": shape.read_ops,\n",
            "        \"read_commands\": shape.read_commands,\n",
            "        \"read_ahead\": shape.read_ahead,\n",
            "        \"buffer_bytes\": shape.buffer_bytes,\n",
            "        \"table_depth\": shape.table_depth,\n",
            "        \"metadata_commands\": shape.metadata_commands,\n",
            "        \"write_join\": shape.write_join,\n",
            "    })\n",
            "}\n",
            "\n",
            "/// The grant of the host's plan for the rates stated of a run's volume, beside the reservation limits the run's owner serves under. A rated run derives the bounds of its attach from the two: the command table and its shares, the read-ahead, the storage poll, the buffers and the open writes. A run that states no rate derives them from the plan of no rate.\n",
            "#[derive(Debug, Clone, Copy, PartialEq)]\n",
            "pub(crate) struct Rated {\n",
            "    pub(crate) host: crate::storage::HostGrant,\n",
            "    pub(crate) limits: ReservationLimits,\n",
            "}\n",
            "\n",
            "/// The two variables a refusal of the volume's rates names.\n",
            "pub(crate) const RATES: &str = \"KESTRIKE_CELL_VOLUME_IOPS, KESTRIKE_CELL_VOLUME_BYTES_PER_SEC\";\n",
            "\n",
            "/// The grant of the plan of an owner's start on the kind `kind` whose volume states `rates`, the operations and the bytes of a second, under `limits`. `None` where no rate is stated. [`Plan::starting`](crate::host::plan::Plan::starting) decides: a rate that an owner's start refuses is refused here in the plan's words, and a rate it plans is taken.\n",
            "///\n",
            "/// # Errors\n",
            "///\n",
            "/// Each error starts with [`RATES`]: a kind the product plans no start for, then the plan's refusal.\n",
            "pub(crate) fn granted(\n",
            "    kind: &str,\n",
            "    rates: Option<(u64, u64)>,\n",
            "    limits: ReservationLimits,\n",
            ") -> Result<Option<Rated>, String> {\n",
            "    granted_by(kind, rates, limits, crate::host::plan::Plan::starting)\n",
            "}\n",
            "\n",
            "/// The text of a composed workload file less its member `composition` and the attach budget that the member states, where `var` sends the run to the product's owner over the workload's tape.\n",
            "///\n",
            "/// # Errors\n",
            "///\n",
            "/// The member's refusal by its key, and a share above 0: that run plays no invalidation and no replace.\n",
            "pub(crate) fn composed(\n",
            "    var: &dyn Fn(&str) -> Option<std::ffi::OsString>,\n",
            "    bytes: &[u8],\n",
            ") -> Result<Option<String>, String> {\n",
            "    match super::counted::plays(var) {\n",
            "        true => super::composition::played(bytes),\n",
            "        false => Ok(None),\n",
            "    }\n",
            "}\n",
            "\n",
            "/// [`granted`] with `start` as the constructor that decides on the rates.\n",
            "///\n",
            "/// # Errors\n",
            "///\n",
            "/// Those of [`granted`].\n",
            "pub(crate) fn granted_by(\n",
            "    kind: &str,\n",
            "    rates: Option<(u64, u64)>,\n",
            "    limits: ReservationLimits,\n",
            "    start: crate::host::plan::sizing::Planner,\n",
            ") -> Result<Option<Rated>, String> {\n",
            "    let Some((operations, bytes)) = rates else {\n",
            "        return Ok(None);\n",
            "    };\n",
            "    let refused = |why: String| format!(\"{RATES}: {why}\");\n",
            "    let kind = DeviceKind::parse(kind)\n",
            "        .ok_or_else(|| refused(format!(\"the product plans no start for the kind {kind}\")))?;\n",
            "    let rates = (Some(operations), Some(bytes));\n",
            "    let plan = plan_of(kind, rates, Some(limits), start);\n",
            "    let host = plan.map_err(|plan| refused(plan.to_string()))?.grant();\n",
            "    Ok(Some(Rated { host, limits }))\n",
            "}\n",
            "\n",
            "/// The plan a run over a device of `kind` derives the bounds of its attach from: the plan of the rates `rated` holds, under its limits, or the plan of no rate. [`Plan::of`](crate::host::plan::Plan::of) makes it, which plans the table of a rate that [`granted`] admitted.\n",
            "///\n",
            "/// # Errors\n",
            "///\n",
            "/// The plan's refusal, in its words.\n",
            "fn planned(kind: DeviceKind, rated: Option<&Rated>) -> Result<crate::host::plan::Plan, String> {\n",
            "    let (rates, limits) = match rated {\n",
            "        Some(rated) => (\n",
            "            (rated.host.operations, rated.host.bytes),\n",
            "            Some(rated.limits),\n",
            "        ),\n",
            "        None => ((None, None), None),\n",
            "    };\n",
            "    let plan = plan_of(kind, rates, limits, crate::host::plan::Plan::of);\n",
            "    plan.map_err(|refused| refused.to_string())\n",
            "}\n",
            "\n",
            "/// The plan that `plan` makes of a start over a device of `kind` whose volume states `rates`, under `limits` where they are given and under the plan's own where they are not.\n",
            "fn plan_of(\n",
            "    kind: DeviceKind,\n",
            "    rates: (Option<u64>, Option<u64>),\n",
            "    limits: Option<ReservationLimits>,\n",
            "    plan: crate::host::plan::sizing::Planner,\n",
            ") -> Result<crate::host::plan::Plan, crate::host::plan::Refused> {\n",
            "    let row = bind::identities().find(|&(listed, _, _)| listed == kind);\n",
            "    let mapped = NvmeBinding {\n",
            "        volume: String::new(),\n",
            "        bdf: String::new(),\n",
            "        nsid: 1,\n",
            "        sector_size: 512,\n",
            "        capacity: 0,\n",
            "        original_driver: String::new(),\n",
            "        original_override: None,\n",
            "        kind,\n",
            "        serial: String::new(),\n",
            "        pci: row.map_or((0, 0), |(_, _, pci)| pci),\n",
            "    };\n",
            "    crate::host::plan::sizing::rated(&mapped, rates, limits, plan)\n",
            "}\n",
            "\n",
            "/// The plan of a start over a device of `kind` whose volume states no rate.\n",
            "fn unrated(kind: DeviceKind) -> crate::host::plan::Plan {\n",
            "    planned(kind, None).expect(\"each kind plans with no rate stated\")\n",
            "}\n",
            "\n",
            "/// # Errors\n",
            "///\n",
            "/// The refusal of [`planned`]. A kind plans with no rate stated.\n",
            "pub(crate) fn shape_of(\n",
            "    kind: DeviceKind,\n",
            "    rated: Option<&Rated>,\n",
            ") -> Result<crate::storage::AttachShape, String> {\n",
            "    Ok(planned(kind, rated)?.shaped().shape)\n",
            "}\n",
            "\n",
            "/// The memory node of `processor`, where the host states one.\n",
            "pub(crate) fn node_of(processor: u32) -> Option<u32> {\n",
            "    bind::node_of(&bind::Host::system(), processor)\n",
            "}\n",
            "\n",
            "/// The platform of a storage on the memory node `node`: its mappings lie on the node they are bound to. A run\n",
            "/// whose processor names no node takes a heap that binds nothing.\n",
            "pub(crate) fn platform_on(node: Option<u32>) -> TestPlatform {\n",
            "    node.map_or_else(|| TestPlatform::heap(4096), |_| TestPlatform::linux())\n",
            "}\n",
            "\n",
            "/// The storage poll of the host's plan for a volume of `kind`.\n",
            "///\n",
            "/// # Errors\n",
            "///\n",
            "/// The refusal of [`planned`].\n",
            "pub(crate) fn tick(\n",
            "    kind: &str,\n",
            "    rated: Option<&Rated>,\n",
            ") -> Result<crate::storage::TickConfig, String> {\n",
            "    let Some(kind) = DeviceKind::parse(kind) else {\n",
            "        return Ok(super::super::TICK);\n",
            "    };\n",
            "    Ok(planned(kind, rated)?.tick())\n",
            "}\n",
            "\n",
            "/// The read and write buffers of the host's plan for a volume of `kind`.\n",
            "///\n",
            "/// # Errors\n",
            "///\n",
            "/// The refusal of [`planned`].\n",
            "pub(crate) fn buffers(kind: &str, rated: Option<&Rated>) -> Result<Option<(u32, u32)>, String> {\n",
            "    let Some(kind) = DeviceKind::parse(kind) else {\n",
            "        return Ok(None);\n",
            "    };\n",
            "    let shaped = planned(kind, rated)?.shaped();\n",
            "    Ok(Some((shaped.read_buffers, shaped.write_buffers)))\n",
            "}\n",
            "\n",
            "pub(crate) fn read_buffer(kind: &str, rated: Option<&Rated>) -> Result<Option<u32>, String> {\n",
            "    let Some(kind) = DeviceKind::parse(kind) else {\n",
            "        return Ok(None);\n",
            "    };\n",
            "    Ok(Some(planned(kind, rated)?.shaped().read_buffer_bytes))\n",
            "}\n",
            "\n",
            "/// # Errors\n",
            "///\n",
            "/// The refusal of [`planned`].\n",
            "pub(crate) fn puts(kind: &str, rated: Option<&Rated>) -> Result<Option<u32>, String> {\n",
            "    let Some(kind) = DeviceKind::parse(kind) else {\n",
            "        return Ok(None);\n",
            "    };\n",
            "    Ok(Some(planned(kind, rated)?.shaped().puts))\n",
            "}\n",
            "\n",
            "/// `keeps` reports whether the plan configures kept tails, regardless of the place count.\n",
            "pub(crate) fn keeps(kind: &str, rated: Option<&Rated>) -> Result<bool, String> {\n",
            "    let Some(kind) = DeviceKind::parse(kind) else {\n",
            "        return Ok(false);\n",
            "    };\n",
            "    Ok(planned(kind, rated)?.kept_tails().is_some())\n",
            "}\n",
            "\n",
            "/// # Errors\n",
            "///\n",
            "/// The refusal of [`planned`].\n",
            "pub(crate) fn gets(kind: &str, rated: Option<&Rated>) -> Result<Option<u32>, String> {\n",
            "    let Some(kind) = DeviceKind::parse(kind) else {\n",
            "        return Ok(None);\n",
            "    };\n",
            "    Ok(Some(planned(kind, rated)?.shaped().gets))\n",
            "}\n",
            "\n",
            "/// The bytes a second of a capture pass of the host's plan for a volume of `kind`.\n",
            "pub(crate) fn paced(kind: &str) -> u64 {\n",
            "    use crate::storage::AttachShape;\n",
            "    let paced = |kind| AttachShape::pass_share(kind).0;\n",
            "    DeviceKind::parse(kind).map_or(AttachShape::SHARED_PASS.0, paced)\n",
            "}\n",
            "\n",
            "pub(crate) fn region(kind: &str) -> u64 {\n",
            "    use crate::storage::AttachShape;\n",
            "    let kind = DeviceKind::parse(kind).unwrap_or(AttachShape::UNMAPPED);\n",
            "    AttachShape::least_region(kind)\n",
            "}\n",
            "\n",
            "/// The parts the host's plan lays the payload of a volume of `kind` in.\n",
            "pub(crate) fn parts(kind: &str) -> u32 {\n",
            "    DeviceKind::parse(kind).map_or(1, crate::storage::AttachShape::payload_parts)\n",
            "}\n",
            "\n",
            "/// Whether one host alone reaches the devices of `kind`, as each row of the identity table for the kind states.\n",
            "fn alone(kind: DeviceKind) -> bool {\n",
            "    use crate::failover::records::Reach;\n",
            "    let mut rows = bind::identities().filter(|&(row, ..)| row == kind);\n",
            "    rows.all(|(kind, _, pci)| bind::identity_reach(kind, pci) != Reach::Shared)\n",
            "}\n",
            "\n",
            "/// One turn of the host's plan for a volume of `kind`: the datagrams it receives, and the bytes it copies into the storage, which the plan sets to that batch and one fragment more.\n",
            "pub(crate) fn arrival_turn(kind: &str) -> Option<(u32, usize)> {\n",
            "    let batch = unrated(DeviceKind::parse(kind)?).dataplane().batch;\n",
            "    let fragment = crate::net::FRAGMENT_LEN as usize;\n",
            "    let copy_bytes = batch.checked_add(1)?.checked_mul(fragment)?;\n",
            "    Some((u32::try_from(batch).ok()?, copy_bytes))\n",
            "}\n",
            "\n",
            "pub(crate) fn body_checks(kind: &str) -> Option<(u32, bool)> {\n",
            "    let plan = unrated(DeviceKind::parse(kind)?);\n",
            "    Some((plan.body_checks(), plan.body_check_shortfall().is_some()))\n",
            "}\n",
            "\n",
            "pub(crate) fn share(kind: &str) -> Option<crate::storage::HostShare> {\n",
            "    DeviceKind::parse(kind).map(|kind| crate::host::plan::sizing::share(&unrated(kind)))\n",
            "}\n",
            "\n",
            "#[cfg(test)]\n",
            "pub(crate) fn stored_share(kind: &str) -> Option<crate::storage::HostShare> {\n",
            "    let plan = unrated(DeviceKind::parse(kind)?);\n",
            "    let storage = plan.storage(TestPlatform::heap(4096)).ok()?;\n",
            "    Some(storage.recovery.io)\n",
            "}\n",
            "\n",
            "/// # Errors\n",
            "///\n",
            "/// The refusal of [`planned`].\n",
            "pub(crate) fn selected(\n",
            "    kind: &str,\n",
            "    rated: Option<&Rated>,\n",
            ") -> Result<Option<serde_json::Value>, String> {\n",
            "    let Some(kind) = DeviceKind::parse(kind) else {\n",
            "        return Ok(None);\n",
            "    };\n",
            "    Ok(Some(members_of(&shape_of(kind, rated)?)))\n",
            "}\n",
            "\n",
            "/// The turn of the owner that the host plans over a volume of one kind.\n",
            "#[cfg(test)]\n",
            "#[derive(Debug, Clone, Copy, PartialEq, Eq)]\n",
            "pub(crate) struct OwnerTurn {\n",
            "    /// The work of one maintenance call, in multiples of the storage's least.\n",
            "    pub(crate) maintain: u32,\n",
            "    /// The microseconds the maintenance stage rests behind a call that found no more work.\n",
            "    pub(crate) rest_us: u64,\n",
            "    pub(crate) puts: u32,\n",
            "    pub(crate) small_puts: u32,\n",
            "    pub(crate) run_waiters: u32,\n",
            "    pub(crate) run_wait_us: u64,\n",
            "    pub(crate) requests: u32,\n",
            "    pub(crate) kind: DeviceKind,\n",
            "}\n",
            "\n",
            "/// The turn of the host's plan for a volume of `kind`, or `None` for a kind the plan holds no row of.\n",
            "#[cfg(test)]\n",
            "pub(crate) fn owner_turn(kind: &str) -> Option<OwnerTurn> {\n",
            "    let plan = unrated(DeviceKind::parse(kind)?);\n",
            "    let put = plan.owner.put;\n",
            "    Some(OwnerTurn {\n",
            "        maintain: plan.shaped().maintain,\n",
            "        rest_us: crate::net::MAINTAIN_REST_US,\n",
            "        puts: put.puts,\n",
            "        small_puts: put.small_puts,\n",
            "        run_waiters: put.run_waiters,\n",
            "        run_wait_us: put.run_wait_us,\n",
            "        requests: plan.owner.request_slots,\n",
            "        kind: DeviceKind::parse(kind)?,\n",
            "    })\n",
            "}\n",
            "\n",
            "/// The turn of the plan of `rated`'s rates for a volume of `kind`, or of no rate.\n",
            "#[cfg(test)]\n",
            "pub(crate) fn owner_turn_rated(\n",
            "    kind: &str,\n",
            "    rated: Option<&Rated>,\n",
            ") -> Result<Option<OwnerTurn>, String> {\n",
            "    let Some(parsed) = DeviceKind::parse(kind) else {\n",
            "        return Ok(None);\n",
            "    };\n",
            "    let plan = planned(parsed, rated)?;\n",
            "    let put = plan.owner.put;\n",
            "    Ok(Some(OwnerTurn {\n",
            "        maintain: plan.shaped().maintain,\n",
            "        rest_us: crate::net::MAINTAIN_REST_US,\n",
            "        puts: put.puts,\n",
            "        small_puts: put.small_puts,\n",
            "        run_waiters: put.run_waiters,\n",
            "        run_wait_us: put.run_wait_us,\n",
            "        requests: plan.owner.request_slots,\n",
            "        kind: parsed,\n",
            "    }))\n",
            "}\n",
            "\n",
            "/// A fill's claim of its run that keeps the attempt where the storage hands it back, as the owner's claim does.\n",
            "pub(crate) fn claim<'s, 'a>(\n",
            "    attempt: crate::storage::FillAttempt<'s, TestPlatform>,\n",
            "    admitted: crate::storage::Admitted,\n",
            "    (metadata, body): (Option<usize>, Option<usize>),\n",
            "    tries: usize,\n",
            "    budget: &mut crate::storage::WorkBudget,\n",
            ") -> Result<\n",
            "    crate::storage::WritableFill<'s, 'a, TestPlatform>,\n",
            "    (\n",
            "        crate::storage::FillReserveError,\n",
            "        Option<crate::storage::FillAttempt<'s, TestPlatform>>,\n",
            "    ),\n",
            "> {\n",
            "    attempt.reserve_or_keep(admitted, metadata, body, tries, budget)\n",
            "}\n",
            "\n",
            "/// Whether the pool's run bound proves that no free run holds the units of `admitted`.\n",
            "#[cfg(test)]\n",
            "pub(crate) fn proves_no_run(\n",
            "    storage: &Storage<TestPlatform>,\n",
            "    admitted: &crate::storage::Admitted,\n",
            ") -> bool {\n",
            "    storage.proves_no_run(admitted.units())\n",
            "}\n",
            "\n",
            "/// The work the plan's owner funds one maintenance call over `storage` with.\n",
            "#[cfg(test)]\n",
            "pub(crate) fn maintain_work(storage: &Storage<TestPlatform>, multiple: u32) -> usize {\n",
            "    crate::host::plan::maintain_work(storage, multiple)\n",
            "}\n",
            "\n",
            "/// `config` with the watermarks the host's plan gives an owner of `puts` PUTs and `requests` request slots over\n",
            "/// `keys` keys, validated, and those watermarks' members as a record states them.\n",
            "#[cfg(test)]\n",
            "pub(crate) fn plan_marked(\n",
            "    config: crate::storage::StorageConfig,\n",
            "    keys: usize,\n",
            "    marked: (u32, (u32, u32)),\n",
            "    kind: DeviceKind,\n",
            ") -> Result<\n",
            "    (\n",
            "        crate::storage::ValidatedConfig,\n",
            "        serde_json::Value,\n",
            "        crate::storage::Rest,\n",
            "    ),\n",
            "    String,\n",
            "> {\n",
            "    use crate::storage::{AttachShape, Rest};\n",
            "    let share = (\n",
            "        AttachShape::free_slot_share(kind),\n",
            "        AttachShape::suffix_gathered(kind),\n",
            "    );\n",
            "    let bare = config\n",
            "        .validate()\n",
            "        .map_err(|error| format!(\"storage config: {error:?}\"))?;\n",
            "    let units = bare.geometry().payload_units();\n",
            "    let rest = AttachShape::rest(kind, units, bare.volume().slot_count);\n",
            "    let rested = crate::host::plan::watermarked(config, (keys, 0), marked, share, rest);\n",
            "    let (rest, (_, config)) = match rested {\n",
            "        Ok(rested) => (rest, rested),\n",
            "        Err(_) => {\n",
            "            let bare = crate::host::plan::watermarked(config, (keys, 0), marked, share, Rest::NONE);\n",
            "            (Rest::NONE, bare?)\n",
            "        }\n",
            "    };\n",
            "    let stated = config.volume().maintenance.map(|marks| {\n",
            "        serde_json::json!({\n",
            "            \"low_units\": marks.low_units,\n",
            "            \"min_free_slots\": marks.min_free_slots,\n",
            "            \"retired_units\": marks.retired_units,\n",
            "            \"apart_units\": marks.apart_units,\n",
            "            \"read_units\": marks.read_units,\n",
            "            \"spare_rights\": marks.spare_rights,\n",
            "        })\n",
            "    });\n",
            "    Ok((config, serde_json::json!(stated), rest))\n",
            "}\n",
            "\n",
            "/// The events one poll of the owner over `volume` may push.\n",
            "pub(crate) fn events<D: crate::storage::Disk>(\n",
            "    volume: &crate::storage::Volume<'_, '_, TestPlatform, D>,\n",
            ") -> usize {\n",
            "    crate::net::tick_events(&volume.read_shape())\n",
            "}\n",
            "\n",
            "/// What an owner runs a volume under, as [`product`] derives it from the host's plan for the attached device. The\n",
            "/// volume gives its own by `run_bounds`.\n",
            "pub(crate) use crate::storage::RunBounds as Bounds;\n",
            "\n",
            "/// `None` for a driver that states no kind, for one the plan's shape cannot lower to and for a kind whose plan under `rated` is refused.\n",
            "pub(crate) fn product<D: crate::storage::Disk>(\n",
            "    volume: &mut crate::storage::Volume<'_, '_, TestPlatform, D>,\n",
            "    rated: Option<&Rated>,\n",
            ") -> Option<Bounds> {\n",
            "    use crate::storage::{AttachShape, DriverGrant, ReadShape};\n",
            "    let reads = volume.read_shape();\n",
            "    let table = volume.table_mut();\n",
            "    let kind = table.attach_facts()?.kind;\n",
            "    let limits = table.reservation_limits();\n",
            "    let plan = planned(kind, rated).ok()?;\n",
            "    let driver = DriverGrant::of(table.geometry(), limits);\n",
            "    let asked = DriverGrant {\n",
            "        queue: DriverGrant::expected(kind, None).queue,\n",
            "        ..driver\n",
            "    };\n",
            "    let derived = |driver| {\n",
            "        AttachShape::derive(Some(kind), driver, super::owner::CHUNK_LEN, &plan.grant()).ok()\n",
            "    };\n",
            "    let asked = derived(&asked)?;\n",
            "    let shaped = match driver.queue < u32::from(asked.shape.table_depth) {\n",
            "        true => derived(&driver)?,\n",
            "        false => asked,\n",
            "    };\n",
            "    let (shape, tick) = (\n",
            "        shaped.shape,\n",
            "        crate::host::plan::lowered_tick(plan.tick(), &shaped),\n",
            "    );\n",
            "    Some(Bounds {\n",
            "        queue_pairs: plan.spdk().queue_pairs,\n",
            "        table_depth: u32::from(shape.table_depth),\n",
            "        read_ops: shape.read_ops,\n",
            "        read_commands: shape.read_commands,\n",
            "        read_ahead: shape.read_ahead,\n",
            "        metadata_commands: shape.metadata_commands,\n",
            "        write_commands: shaped.write_commands,\n",
            "        open_writes: shaped.open_writes,\n",
            "        write_join: shape.write_join,\n",
            "        buffer_bytes: shape.buffer_bytes,\n",
            "        read_buffers: shaped.read_buffers,\n",
            "        write_buffers: shaped.write_buffers,\n",
            "        maintenance_buffers: shaped.maintenance_buffers(),\n",
            "        submit_burst: tick.submit_burst,\n",
            "        terminal_burst: tick.terminal_burst,\n",
            "        validate_bytes: tick.validate_bytes,\n",
            "        events: crate::net::tick_events(&ReadShape {\n",
            "            read_ops: shape.read_ops,\n",
            "            ..reads\n",
            "        }),\n",
            "    })\n",
            "}\n",
            "\n",
            "/// Holds `volume` to the open writes of the host's plan, as the serving start does behind its attach.\n",
            "pub(crate) fn bounded<D: crate::storage::Disk>(\n",
            "    volume: &mut crate::storage::Volume<'_, '_, TestPlatform, D>,\n",
            "    rated: Option<&Rated>,\n",
            ") {\n",
            "    if let Some(product) = product(volume, rated) {\n",
            "        volume.bound_open_writes(product.open_writes);\n",
            "    }\n",
            "}\n",
            "\n",
            "/// Holds `volume` to the open writes of the plan of `rated`'s rates where the attach's rig bounded it. A rig whose shape is the host's plan bounds its volume by the plan of no rate, and an attach leaves the bound unset on every other volume, which then keeps none.\n",
            "pub(crate) fn rebounded<D: crate::storage::Disk>(\n",
            "    volume: &mut crate::storage::Volume<'_, '_, TestPlatform, D>,\n",
            "    rated: &Rated,\n",
            ") {\n",
            "    let open_writes = volume.run_bounds().open_writes;\n",
            "    if open_writes != u32::MAX {\n",
            "        bounded(volume, Some(rated));\n",
            "    }\n",
            "}\n",
            "\n",
            "/// The two objects a run's record states: the bounds the owner over `volume` ran under and the product's own.\n",
            "pub(crate) fn compared<D: crate::storage::Disk>(\n",
            "    volume: &mut crate::storage::Volume<'_, '_, TestPlatform, D>,\n",
            "    rated: Option<&Rated>,\n",
            ") -> Option<(serde_json::Value, serde_json::Value)> {\n",
            "    let (ran, product) = (volume.run_bounds(), product(volume, rated)?);\n",
            "    Some((serde_json::json!(ran), serde_json::json!(product)))\n",
            "}\n",
            "\n",
            "pub(crate) fn shape_admitted<D: crate::storage::Disk>(\n",
            "    storage: &Storage<TestPlatform>,\n",
            "    arena: &crate::storage::BufferArena<TestPlatform>,\n",
            "    disk: &D,\n",
            "    depth: u16,\n",
            "    rated: Option<&Rated>,\n",
            ") -> Option<bool> {\n",
            "    use crate::storage::device::ShapeHeld;\n",
            "    use crate::storage::{AttachShape, HostGrant};\n",
            "    let facts = disk.attach_facts();\n",
            "    let kind = facts.map(|facts| facts.kind);\n",
            "    let planned = || kind.map_or(HostGrant::UNSTATED, HostGrant::planned);\n",
            "    let host = rated.map_or_else(planned, |rated| rated.host);\n",
            "    let driver = (disk.geometry(), disk.reservation_limits());\n",
            "    let held = ShapeHeld::of(storage, arena);\n",
            "    let shaped = AttachShape::admit_derived(&held, driver, kind, depth, &host);\n",
            "    let paired = match super::device::granted(facts) {\n",
            "        Some((requested, queue)) => queue.pairs >= requested,\n",
            "        None => kind.is_none_or(|kind| AttachShape::queue_pairs(kind) == 1),\n",
            "    };\n",
            "    Some(paired && shaped.is_ok_and(|shaped| shaped.shape.table_depth == depth))\n",
        ),
        concat!(
            "pub(crate) const CLOCK_WORDS: &str = \"scripted\";\n",
            "\n",
            "pub(crate) fn clock_segment(word: Option<&str>) -> Option<bool> {\n",
            "    match word {\n",
            "        None | Some(\"scripted\") => Some(false),\n",
            "        Some(_) => None,\n",
            "    }\n",
            "}\n",
            "\n",
            "pub(crate) fn segment(\n",
            "    _stopped: &dyn Fn() -> bool,\n",
            ") -> Result<Box<dyn crate::storage::PhysicalClock>, String> {\n",
            "    Err(\"the start form opens no shipped clock provider\".to_owned())\n",
            "}\n",
            "\n",
            "pub(crate) fn clock_said(_report: &crate::storage::ClockReport) -> Result<(), String> {\n",
            "    Err(\"unread\".to_owned())\n",
            "}\n",
            "\n",
            "pub(crate) fn warm_clock<D: crate::storage::Disk>(\n",
            "    _volume: &crate::storage::Volume<'_, '_, TestPlatform, D>,\n",
            ") -> Option<String> {\n",
            "    None\n",
            "}\n",
            "\n",
            "pub(crate) fn label(_records: Option<&Records>) -> &'static str {\n",
            "    \"shared\"\n",
            "}\n",
            "\n",
            "pub(crate) fn arrival_turn(_kind: &str) -> Option<(u32, usize)> {\n",
            "    None\n",
            "}\n",
            "\n",
            "pub(crate) fn body_checks(_kind: &str) -> Option<(u32, bool)> {\n",
            "    None\n",
            "}\n",
            "\n",
            "/// A type with no value: the start commit's crate plans no start, so no start-form run states a rate.\n",
            "pub(crate) enum Rated {}\n",
            "\n",
            "pub(crate) const RATES: &str = \"KESTRIKE_CELL_VOLUME_IOPS, KESTRIKE_CELL_VOLUME_BYTES_PER_SEC\";\n",
            "\n",
            "pub(crate) fn granted(\n",
            "    _kind: &str,\n",
            "    rates: Option<(u64, u64)>,\n",
            "    _limits: ReservationLimits,\n",
            ") -> Result<Option<Rated>, String> {\n",
            "    match rates {\n",
            "        None => Ok(None),\n",
            "        Some(_) => Err(format!(\n",
            "            \"{RATES}: the start commit's crate plans no start from a rate\"\n",
            "        )),\n",
            "    }\n",
            "}\n",
            "\n",
            "pub(crate) fn composed(\n",
            "    _var: &dyn Fn(&str) -> Option<std::ffi::OsString>,\n",
            "    _bytes: &[u8],\n",
            ") -> Result<Option<String>, String> {\n",
            "    Ok(None)\n",
            "}\n",
            "\n",
            "pub(crate) fn selected(\n",
            "    _kind: &str,\n",
            "    _rated: Option<&Rated>,\n",
            ") -> Result<Option<serde_json::Value>, String> {\n",
            "    Ok(None)\n",
            "}\n",
            "\n",
            "pub(crate) fn node_of(_processor: u32) -> Option<u32> {\n",
            "    None\n",
            "}\n",
            "\n",
            "pub(crate) fn platform_on(_node: Option<u32>) -> TestPlatform {\n",
            "    TestPlatform::heap(4096)\n",
            "}\n",
            "\n",
            "#[cfg(test)]\n",
            "#[derive(Debug, Clone, Copy, PartialEq, Eq)]\n",
            "pub(crate) struct OwnerTurn {\n",
            "    pub(crate) maintain: u32,\n",
            "    pub(crate) rest_us: u64,\n",
            "    pub(crate) puts: u32,\n",
            "    pub(crate) small_puts: u32,\n",
            "    pub(crate) run_waiters: u32,\n",
            "    pub(crate) run_wait_us: u64,\n",
            "    pub(crate) requests: u32,\n",
            "    pub(crate) kind: Unkinded,\n",
            "}\n",
            "\n",
            "#[cfg(test)]\n",
            "pub(crate) fn owner_turn(_kind: &str) -> Option<OwnerTurn> {\n",
            "    None\n",
            "}\n",
            "\n",
            "#[cfg(test)]\n",
            "pub(crate) fn owner_turn_rated(\n",
            "    _kind: &str,\n",
            "    _rated: Option<&Rated>,\n",
            ") -> Result<Option<OwnerTurn>, String> {\n",
            "    Ok(None)\n",
            "}\n",
            "\n",
            "pub(crate) fn claim<'s, 'a>(\n",
            "    attempt: crate::storage::FillAttempt<'s, TestPlatform>,\n",
            "    admitted: crate::storage::Admitted,\n",
            "    (metadata, body): (Option<usize>, Option<usize>),\n",
            "    tries: usize,\n",
            "    budget: &mut crate::storage::WorkBudget,\n",
            ") -> Result<\n",
            "    crate::storage::WritableFill<'s, 'a, TestPlatform>,\n",
            "    (\n",
            "        crate::storage::FillReserveError,\n",
            "        Option<crate::storage::FillAttempt<'s, TestPlatform>>,\n",
            "    ),\n",
            "> {\n",
            "    let reserved = attempt.reserve_storage(admitted, metadata, body, tries, budget);\n",
            "    reserved.map_err(|error| (error, None))\n",
            "}\n",
            "\n",
            "#[cfg(test)]\n",
            "pub(crate) fn proves_no_run(\n",
            "    _storage: &Storage<TestPlatform>,\n",
            "    _admitted: &crate::storage::Admitted,\n",
            ") -> bool {\n",
            "    false\n",
            "}\n",
            "\n",
            "#[cfg(test)]\n",
            "pub(crate) fn maintain_work(_storage: &Storage<TestPlatform>, _multiple: u32) -> usize {\n",
            "    0\n",
            "}\n",
            "\n",
            "#[cfg(test)]\n",
            "pub(crate) fn plan_marked(\n",
            "    _config: crate::storage::StorageConfig,\n",
            "    _keys: usize,\n",
            "    _marked: (u32, (u32, u32)),\n",
            "    _kind: Unkinded,\n",
            ") -> Result<(crate::storage::ValidatedConfig, serde_json::Value, Rest), String> {\n",
            "    Err(\"this build plans no owner\".to_owned())\n",
            "}\n",
            "\n",
            "pub(crate) fn tick(\n",
            "    _kind: &str,\n",
            "    _rated: Option<&Rated>,\n",
            ") -> Result<crate::storage::TickConfig, String> {\n",
            "    Ok(super::super::TICK)\n",
            "}\n",
            "\n",
            "pub(crate) fn buffers(_kind: &str, _rated: Option<&Rated>) -> Result<Option<(u32, u32)>, String> {\n",
            "    Ok(None)\n",
            "}\n",
            "\n",
            "pub(crate) fn read_buffer(_kind: &str, _rated: Option<&Rated>) -> Result<Option<u32>, String> {\n",
            "    Ok(None)\n",
            "}\n",
            "\n",
            "pub(crate) fn puts(_kind: &str, _rated: Option<&Rated>) -> Result<Option<u32>, String> {\n",
            "    Ok(None)\n",
            "}\n",
            "\n",
            "pub(crate) fn gets(_kind: &str, _rated: Option<&Rated>) -> Result<Option<u32>, String> {\n",
            "    Ok(None)\n",
            "}\n",
            "\n",
            "pub(crate) fn paced(_kind: &str) -> u64 {\n",
            "    0\n",
            "}\n",
            "\n",
            "pub(crate) fn region(_kind: &str) -> u64 {\n",
            "    0\n",
            "}\n",
            "\n",
            "pub(crate) fn parts(_kind: &str) -> u32 {\n",
            "    1\n",
            "}\n",
            "\n",
            "pub(crate) fn share(_kind: &str) -> Option<crate::storage::HostShare> {\n",
            "    None\n",
            "}\n",
            "\n",
            "pub(crate) fn keeps(_kind: &str, _rated: Option<&Rated>) -> Result<bool, String> {\n",
            "    Ok(false)\n",
            "}\n",
            "\n",
            "pub(crate) fn events<D: crate::storage::Disk>(\n",
            "    _volume: &crate::storage::Volume<'_, '_, TestPlatform, D>,\n",
            ") -> usize {\n",
            "    16\n",
            "}\n",
            "\n",
            "pub(crate) fn bounded<D: crate::storage::Disk>(\n",
            "    _volume: &mut crate::storage::Volume<'_, '_, TestPlatform, D>,\n",
            "    _rated: Option<&Rated>,\n",
            ") {\n",
            "}\n",
            "\n",
            "pub(crate) fn rebounded<D: crate::storage::Disk>(\n",
            "    _volume: &mut crate::storage::Volume<'_, '_, TestPlatform, D>,\n",
            "    _rated: &Rated,\n",
            ") {\n",
            "}\n",
            "\n",
            "pub(crate) fn compared<D: crate::storage::Disk>(\n",
            "    _volume: &mut crate::storage::Volume<'_, '_, TestPlatform, D>,\n",
            "    _rated: Option<&Rated>,\n",
            ") -> Option<(serde_json::Value, serde_json::Value)> {\n",
            "    None\n",
            "}\n",
            "\n",
            "pub(crate) fn shape_admitted<D: crate::storage::Disk>(\n",
            "    _storage: &Storage<TestPlatform>,\n",
            "    _arena: &crate::storage::BufferArena<TestPlatform>,\n",
            "    _disk: &D,\n",
            "    _depth: u16,\n",
            "    _rated: Option<&Rated>,\n",
            ") -> Option<bool> {\n",
            "    None\n",
        ),
    ),
    (
        RETURNED,
        concat!(
            "pub(crate) const WAITS: &str = \"Recovery::Waits\";\n",
            "\n",
            "pub(crate) fn ended_code(ended: crate::failover::report::Ended) -> String {\n",
            "    format!(\"Exit::{ended:?}\")\n",
            "}\n",
            "\n",
            "struct Written<'c, C>(&'c C);\n",
            "\n",
            "impl<C: crate::storage::Cod",
            "ed> std::fmt::Display for Written<'_, C> {\n",
            "    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {\n",
            "        self.0.write_code(f)\n",
            "    }\n",
            "}\n",
            "\n",
            "pub(crate) fn retire_code(check: &impl crate::storage::Cod",
            "ed) -> String {\n",
            "    let text = Written(check).to_string();\n",
            "    let name = text.split(' ').next().unwrap_or_default();\n",
            "    let retire = ended_code(crate::failover::report::Ended::Retire);\n",
            "    format!(\"{retire} {name}\")\n",
            "}\n",
            "\n",
            "pub(crate) fn gated_returned(code: &str) -> bool {\n",
            "    use crate::failover::evidence::NotSole;\n",
            "    use crate::failover::report::Ended;\n",
            "    use crate::failover::restart::Check;\n",
            "    use crate::storage::{MetadataOutcome, Open",
            "Reason};\n",
            "    let holding = Check::NotHolding(NotSole::ForeignHolder);\n",
            "    let stale = Open",
            "Reason::Metadata(MetadataOutcome::StaleSession);\n",
            "    code == WAITS\n",
            "        || code == ended_code(Ended::Retired)\n",
            "        || code == retire_code(&holding)\n",
            "        || code == stale.to_string()\n",
            "}\n",
        ),
        concat!(
            "pub(crate) fn gated_returned(_code: &str) -> bool {\n",
            "    false\n",
            "}\n",
        ),
    ),
    (
        SOAK,
        concat!(
            "#[cfg(test)]\n",
            "pub(crate) use crate::failover::records::Reach;\n",
            "use crate::",
            "soak::{CLOSED_READS, SoakFailure, Step};\n",
            "pub(crate) use crate::",
            "soak::{Draw, Records, Tenancy, begin_replay, draw, format, window_open};\n",
            "\n",
            "/// `read_step` runs the soak's read step and counts in `closed` the consecutive due reads that found the record\n",
            "/// window closed. A renewing read resets the count, and a read that is not due leaves it.\n",
            "///\n",
            "/// # Errors\n",
            "///\n",
            "/// The soak's read step's errors, and [`SoakFailure::Unrenewed`] at `CLOSED_READS` consecutive closed reads, the\n",
            "/// bound at which the soak ends a run whose window stays closed.\n",
            "pub(crate) fn read_step<P: crate::storage::Platform, D: crate::storage::Disk>(\n",
            "    volume: &mut crate::storage::Volume<'_, '_, P, D>,\n",
            "    records: &mut Records,\n",
            "    closed: &mut u32,\n",
            ") -> Result<(), SoakFailure> {\n",
            "    let store = match crate::",
            "soak::read_step(volume, records)? {\n",
            "        Step::Idle => return Ok(()),\n",
            "        Step::Renewed => {\n",
            "            *closed = 0;\n",
            "            return Ok(());\n",
            "        }\n",
            "        Step::Closed { store } => store,\n",
            "    };\n",
            "    *closed = closed.saturating_add(1);\n",
            "    let reads = *closed;\n",
            "    match reads >= CLOSED_READS {\n",
            "        true => Err(SoakFailure::Unrenewed { reads, store }),\n",
            "        false => Ok(()),\n",
            "    }\n",
            "}\n",
        ),
        SOAK_START,
    ),
    (
        SOAK,
        concat!(
            "    ($($tokens:tt)*) => {\n",
            "        $($tokens)*\n",
            "    };\n",
        ),
        "    ($($tokens:tt)*) => {};\n",
    ),
    (
        HELD,
        concat!(
            "    let said = format!(\"owner serving until {:?} or SIGTERM\", Duration::MAX);\n",
            "    (crate::net::serving::Serving::installed(), Some(said))\n",
        ),
        "    (crate::net::serving::Serving::start(Duration::MAX), None)\n",
    ),
    (
        HELD,
        "mod held_log;\npub(crate) use held_log::HeldLog;\n",
        concat!(
            "pub(crate) enum HeldLog {}\n",
            "\n",
            "impl HeldLog {\n",
            "    pub(crate) unsafe fn begin() -> Option<Self> {\n",
            "        None\n",
            "    }\n",
            "\n",
            "    pub(crate) unsafe fn begin_at(_latched: bool) -> Option<Self> {\n",
            "        None\n",
            "    }\n",
            "\n",
            "    pub(crate) fn aside() {}\n",
            "}\n",
        ),
    ),
    (
        BOUNDED,
        concat!(
            "mod bounded;\n",
            "pub(crate) use bounded::{bounded_limits, draw_bounded, serving_member, window_ended};\n",
        ),
        concat!(
            "/// The start form's measure command draws the fixture authority, whose clock stays at 0 inside a window of `u64::MAX` microseconds, under the fixture's limits. `window_ended` and `serving_member` return `None`.\n",
            "pub(crate) use draw as draw_bounded;\n",
            "\n",
            "pub(crate) fn bounded_limits() -> ReservationLimits {\n",
            "    ReservationLimits::new(2, 2, 10, 10)\n",
            "        .expect(\"two registrants, two commands and deadlines above zero\")\n",
            "}\n",
            "\n",
            "pub(crate) fn window_ended<P: crate::storage::Platform, D: crate::storage::Disk>(\n",
            "    _volume: &mut crate::storage::Volume<'_, '_, P, D>,\n",
            ") -> Option<&'static str> {\n",
            "    None\n",
            "}\n",
            "\n",
            "pub(crate) fn serving_member() -> Option<serde_json::Value> {\n",
            "    None\n",
            "}\n",
        ),
    ),
    (
        HELD,
        concat!("mod journal;\n", "pub(crate) use journal::Journal;\n",),
        concat!(
            "pub(crate) enum Journal {}\n",
            "\n",
            "impl Journal {\n",
            "    pub(crate) fn opened<'a, R: super::owner::CellRig<'a>>(\n",
            "        _rig: &mut R,\n",
            "        _volume: &mut crate::storage::warm_cycle::RigVolume<'_, 'a, R::Disk>,\n",
            "        _plan: super::journal::Planned,\n",
            "        _hooks: (super::journal::Clock<'_>, super::journal::Admit<'_>),\n",
            "    ) -> Result<Self, super::owner::Cut> {\n",
            "        Err(super::owner::Cut::new(\"journal: the start form opens none\"))\n",
            "    }\n",
            "\n",
            "    pub(crate) fn stopped<'a, R: super::owner::CellRig<'a>>(\n",
            "        &mut self,\n",
            "        _rig: &mut R,\n",
            "        _volume: &mut crate::storage::warm_cycle::RigVolume<'_, 'a, R::Disk>,\n",
            "        _hooks: (super::journal::Clock<'_>, super::journal::Admit<'_>),\n",
            "    ) -> Result<Option<super::journal::Ended>, super::owner::Cut> {\n",
            "        match *self {}\n",
            "    }\n",
            "\n",
            "    pub(crate) fn certify(\n",
            "        &mut self,\n",
            "        _storage: &Storage<TestPlatform>,\n",
            "    ) -> Result<(), super::owner::Cut> {\n",
            "        match *self {}\n",
            "    }\n",
            "\n",
            "    pub(crate) fn refused(&mut self, _storage: &Storage<TestPlatform>) -> super::journal::Refused {\n",
            "        match *self {}\n",
            "    }\n",
            "\n",
            "    pub(crate) fn counts(&self) -> super::journal::Counts {\n",
            "        match *self {}\n",
            "    }\n",
            "\n",
            "    pub(crate) fn acked(&mut self, _records: u64, _bytes: u64) {\n",
            "        match *self {}\n",
            "    }\n",
            "\n",
            "    pub(crate) fn staged(&mut self, _bytes: u64) {\n",
            "        match *self {}\n",
            "    }\n",
            "\n",
            "    pub(crate) fn record(&self) -> &crate::failover::records::ShardRecord {\n",
            "        match *self {}\n",
            "    }\n",
            "\n",
            "    pub(crate) fn stored(&self) -> super::journal::Stored {\n",
            "        match *self {}\n",
            "    }\n",
            "\n",
            "    pub(crate) fn covered(\n",
            "        &mut self,\n",
            "        _key: &[u8; 32],\n",
            "        _versions: (u64, u64),\n",
            "    ) -> Result<bool, super::owner::Cut> {\n",
            "        match *self {}\n",
            "    }\n",
            "\n",
            "    pub(crate) fn beside<D: crate::storage::Disk>(\n",
            "        &mut self,\n",
            "        _volume: &mut crate::storage::warm_cycle::RigVolume<'_, '_, D>,\n",
            "        _starts: bool,\n",
            "    ) -> Result<(), super::owner::Cut> {\n",
            "        match *self {}\n",
            "    }\n",
            "\n",
            "    pub(crate) fn pace(&self) -> (u64, u32) {\n",
            "        match *self {}\n",
            "    }\n",
            "\n",
            "    pub(crate) fn lends<D: crate::storage::Disk>(\n",
            "        &self,\n",
            "        _volume: &mut crate::storage::warm_cycle::RigVolume<'_, '_, D>,\n",
            "    ) {\n",
            "        match *self {}\n",
            "    }\n",
            "\n",
            "    pub(crate) fn laid(_keys: u64, _most: u64) -> Option<(u64, u64)> {\n",
            "        None\n",
            "    }\n",
            "\n",
            "    pub(crate) fn regions() -> std::ops::RangeInclusive<u64> {\n",
            "        1..=0\n",
            "    }\n",
            "\n",
            "    pub(crate) fn share(\n",
            "        _recovery: &crate::storage::RecoveryLimits,\n",
            "        _sized: (usize, usize),\n",
            "        _paced: (u32, u64),\n",
            "    ) -> Result<Option<crate::storage::HostShare>, String> {\n",
            "        Err(\"journal: the start form opens none\".to_owned())\n",
            "    }\n",
            "\n",
            "    pub(crate) fn planned(\n",
            "        _layout: crate::failover::records::Layout,\n",
            "        _storage: &Storage<TestPlatform>,\n",
            "        _facts: Option<&crate::storage::AttachFacts>,\n",
            "    ) -> Option<super::journal::Planned> {\n",
            "        None\n",
            "    }\n",
            "\n",
            "    pub(crate) fn members(_storage: &Storage<TestPlatform>) -> usize {\n",
            "        0\n",
            "    }\n",
            "\n",
            "    pub(crate) fn drained<'a, R: super::owner::CellRig<'a>>(\n",
            "        &mut self,\n",
            "        _rig: &mut R,\n",
            "        _volume: &mut crate::storage::warm_cycle::RigVolume<'_, 'a, R::Disk>,\n",
            "        _admit: super::journal::Admit<'_>,\n",
            "    ) -> Result<(), super::owner::Cut> {\n",
            "        match *self {}\n",
            "    }\n",
            "\n",
            "    pub(crate) fn begun<'a, R: super::owner::CellRig<'a>>(\n",
            "        _rig: &mut R,\n",
            "        _volume: &mut crate::storage::warm_cycle::RigVolume<'_, 'a, R::Disk>,\n",
            "        _laid: (\n",
            "            crate::failover::records::Layout,\n",
            "            Option<&super::journal::Stored>,\n",
            "        ),\n",
            "        _admit: super::journal::Admit<'_>,\n",
            "    ) -> Result<Self, super::owner::Cut> {\n",
            "        Err(super::owner::Cut::new(\"journal: the start form opens none\"))\n",
            "    }\n",
            "\n",
            "    pub(crate) fn last<'a, R: super::owner::CellRig<'a>>(\n",
            "        &mut self,\n",
            "        _rig: &mut R,\n",
            "        _volume: &mut crate::storage::warm_cycle::RigVolume<'_, 'a, R::Disk>,\n",
            "        _admit: super::journal::Admit<'_>,\n",
            "    ) -> Result<crate::storage::warm_cycle::Captured, super::owner::Cut> {\n",
            "        match *self {}\n",
            "    }\n",
            "\n",
            "    pub(crate) fn blocks(&self, _storage: &Storage<TestPlatform>) -> Option<u64> {\n",
            "        match *self {}\n",
            "    }\n",
            "\n",
            "    pub(crate) fn region(&self) -> u64 {\n",
            "        match *self {}\n",
            "    }\n",
            "}\n",
        ),
    ),
    (
        LACKED,
        concat!(
            "pub(crate) use super::arrival::{Arrival, Buffers, over as arrival_over};\n",
            "pub(crate) use crate::storage::KeptBytes;\n",
            "#[cfg(test)]\n",
            "pub(crate) use crate::storage::Rest;\n",
            "\n",
            "/// The pass that `tended` of `cell/ops.rs` gives the log's stage: the consecutive turns that may skip the stage and the microseconds since it last ran, as the product's owner holds them for its maintenance stage.\n",
            "pub(crate) const LOG_PASS: (u32, u64) = (\n",
            "    crate::net::MAINTAIN_PASS_TURNS,\n",
            "    crate::net::MAINTAIN_PASS_US,\n",
            ");\n",
            "\n",
            "/// The kind of a turn that a case writes by hand: the one the attach shape takes where a mapping states none.\n",
            "#[cfg(test)]\n",
            "pub(crate) const UNMAPPED: DeviceKind = crate::storage::AttachShape::UNMAPPED;\n",
            "\n",
            "/// Whether a publication's refusal is the suffix log's, whatever shortage the log states.\n",
            "pub(crate) fn history_refused(error: &crate::storage::FillPublishError) -> bool {\n",
            "    matches!(error, crate::storage::FillPublishError::History(_))\n",
            "}\n",
            "\n",
            "/// Sets the bytes of a kept tail on the volume's config, as a shape's plan in `cell/owner.rs` states them where the host's plan keeps tails for the kind.\n",
            "pub(crate) fn kept_tail(volume: &mut crate::storage::VolumeConfig, bytes: KeptBytes) {\n",
            "    volume.kept_bytes = bytes;\n",
            "}\n",
            "\n",
            "/// The part of the test process's shared memory that a large case takes ahead of all it builds, by the host plan's cases.\n",
            "#[cfg(test)]\n",
            "pub(crate) fn holding_mib(mib: u32) -> crate::host::plan::tests::SharedMemory {\n",
            "    crate::host::plan::tests::holding_mib(mib)\n",
            "}\n",
            "\n",
            "/// The lends that the volume's write commands checked, as its report counts them.\n",
            "pub(crate) fn lends_checked<D: crate::storage::Disk>(\n",
            "    volume: &crate::storage::warm_cycle::RigVolume<'_, '_, D>,\n",
            ") -> u64 {\n",
            "    volume.counters().lends_checked\n",
            "}\n",
            "\n",
            "/// The storage's invalidation of `key` that spares a resident whose version `spares` answers true for.\n",
            "pub(crate) fn invalidated(\n",
            "    storage: &Storage<TestPlatform>,\n",
            "    key: &[u8; 32],\n",
            "    spares: impl Fn(crate::storage::CacheVersion) -> bool,\n",
            "    tries: usize,\n",
            "    budget: &mut crate::storage::WorkBudget,\n",
            ") -> Result<crate::storage::Invalidation, crate::storage::InvalidateError> {\n",
            "    storage.invalidate_sparing(key, spares, tries, budget)\n",
            "}\n",
            "\n",
            "/// Seats the calling thread on `set` under the local memory policy, as `CpuSet::seat_current` answers it.\n",
            "pub(crate) fn seated(set: &crate::storage::CpuSet) -> io::Result<Option<io::Error>> {\n",
            "    set.seat_current()\n",
            "}\n",
            "\n",
            "/// A cold tenure's volume lends ahead of its certified end, which starts at 0.\n",
            "pub(crate) fn cold_lent<P: crate::storage::Platform, D: crate::storage::Disk>(\n",
            "    volume: &mut crate::storage::Volume<'_, '_, P, D>,\n",
            ") {\n",
            "    volume.lend_ahead(true);\n",
            "    volume.certify_to(0);\n",
            "}\n",
            "\n",
            "/// Writes the key pair that the storage's capture states into a clean stop's cut, where it states one.\n",
            "pub(crate) fn cut_keyed(\n",
            "    storage: &Storage<TestPlatform>,\n",
            "    cut: &mut crate::storage::checkpoint::Cut,\n",
            ") {\n",
            "    if let Some(pair) = storage.capture_key_pair() {\n",
            "        cut.key(pair);\n",
            "    }\n",
            "}\n",
            "\n",
            "/// Has the storage's platform unmap at its drop the ranges that its kernel backing still maps, for a storage that an input check builds for a figure.\n",
            "pub(crate) fn returning(storage: &Storage<TestPlatform>) {\n",
            "    storage.platform.returning();\n",
            "}\n",
            "\n",
            "/// [`returning`] for the platform of an arena that an input check builds for a figure.\n",
            "pub(crate) fn arena_returning(arena: &crate::storage::BufferArena<TestPlatform>) {\n",
            "    arena.platform().returning();\n",
            "}\n",
            "\n",
            "/// Rests the storage's marks by `rest` until its certified end, as `Storage::rest_until_certified` answers it.\n",
            "#[cfg(test)]\n",
            "pub(crate) fn rested(\n",
            "    storage: &Storage<TestPlatform>,\n",
            "    rest: Rest,\n",
            ") -> Result<(), impl std::fmt::Debug> {\n",
            "    storage.rest_until_certified(rest)\n",
            "}\n",
            "\n",
            "/// Whether a maintenance report's domain is short of a mark, by the storage's own rule.\n",
            "#[cfg(test)]\n",
            "pub(crate) fn domain_short(domain: &crate::storage::DomainReport) -> bool {\n",
            "    domain.short()\n",
            "}\n",
            "\n",
            "/// The slots that fills hold, which a maintenance report's domain counts apart from its free slots.\n",
            "#[cfg(test)]\n",
            "pub(crate) fn filling_slots(domain: &crate::storage::DomainReport) -> usize {\n",
            "    domain.filling_slots\n",
            "}\n",
        ),
        concat!(
            "/// The arrival of a fill's body in fragments as the start form names it: a type with no value. The start commit's crate holds no body checker, no lending fill and no edged hold, and the start form's input check refuses the word `fragments`, so no pool holds an arrival and no method here is reached.\n",
            "pub(crate) enum Arrival {}\n",
            "\n",
            "impl Arrival {\n",
            "    pub(crate) fn cut(&self, _len: usize) -> Option<(super::arrival::Parts, usize)> {\n",
            "        match *self {}\n",
            "    }\n",
            "\n",
            "    pub(crate) fn lay<'a>(\n",
            "        &self,\n",
            "        _pool: &super::ops::Pool,\n",
            "        _arena: &'a crate::storage::BufferArena<TestPlatform>,\n",
            "        _recovery: Option<crate::storage::CpuSet>,\n",
            "    ) -> Result<Buffers<'a>, String> {\n",
            "        match *self {}\n",
            "    }\n",
            "\n",
            "    pub(crate) fn offer(\n",
            "        &self,\n",
            "        _pool: &super::ops::Pool,\n",
            "        _id: u64,\n",
            "        _object: (u64, u64, usize),\n",
            "    ) -> Option<usize> {\n",
            "        match *self {}\n",
            "    }\n",
            "\n",
            "    pub(crate) fn begins(&self, _id: u64, _at_us: u64) -> u64 {\n",
            "        match *self {}\n",
            "    }\n",
            "\n",
            "    pub(crate) fn turn(&self, _at_us: u64) {\n",
            "        match *self {}\n",
            "    }\n",
            "\n",
            "    pub(crate) fn receive(&self) {\n",
            "        match *self {}\n",
            "    }\n",
            "\n",
            "    pub(crate) fn hand_over(&self, _buffers: &mut Buffers<'_>) {\n",
            "        match *self {}\n",
            "    }\n",
            "\n",
            "    pub(crate) fn verdicts(&self, _buffers: &mut Buffers<'_>) {\n",
            "        match *self {}\n",
            "    }\n",
            "\n",
            "    pub(crate) fn lend<'s, 'a, D: crate::storage::Disk>(\n",
            "        &self,\n",
            "        _slot: usize,\n",
            "        _buffers: &Buffers<'a>,\n",
            "        _fill: &mut crate::storage::WritableFill<'s, 'a, TestPlatform>,\n",
            "        _volume: &mut crate::storage::warm_cycle::RigVolume<'s, 'a, D>,\n",
            "    ) -> super::arrival::Lent {\n",
            "        match *self {}\n",
            "    }\n",
            "\n",
            "    pub(crate) fn dropped(&self, _slot: usize) {\n",
            "        match *self {}\n",
            "    }\n",
            "\n",
            "    pub(crate) fn ended(&self, _slot: usize) {\n",
            "        match *self {}\n",
            "    }\n",
            "\n",
            "    pub(crate) fn record(&self) -> (serde_json::Value, serde_json::Value) {\n",
            "        match *self {}\n",
            "    }\n",
            "\n",
            "    pub(crate) fn waited(&self, _fills: u64) {\n",
            "        match *self {}\n",
            "    }\n",
            "\n",
            "    pub(crate) fn closed(&self, _phase: &'static str) {\n",
            "        match *self {}\n",
            "    }\n",
            "}\n",
            "\n",
            "/// The buffers of an arrival as the start form names them: a type with no value, which borrows the arena as the head form's does.\n",
            "pub(crate) struct Buffers<'a>(std::convert::Infallible, std::marker::PhantomData<&'a ()>);\n",
            "\n",
            "/// The pool as given where no turn is asked or no pool stands, as the head form answers there, and else an error: the start form lays no fragment.\n",
            "pub(crate) fn arrival_over(\n",
            "    pool: Option<super::ops::Pool>,\n",
            "    _classes: &[super::ops::Class],\n",
            "    _stride: usize,\n",
            "    asked: Option<(super::arrival::Turn, u64)>,\n",
            ") -> Result<Option<super::ops::Pool>, String> {\n",
            "    match (pool.as_ref(), asked) {\n",
            "        (Some(_), Some(_)) => Err(\"arrival: the start form lays no fragment\".to_owned()),\n",
            "        _ => Ok(pool),\n",
            "    }\n",
            "}\n",
            "\n",
            "/// The bytes of a kept tail as the start form names them: a marker with the one value `NONE`, since the start commit's volume keeps no tail and its crate holds no type of those bytes.\n",
            "#[derive(Debug, Clone, Copy, PartialEq, Eq)]\n",
            "pub(crate) struct KeptBytes;\n",
            "\n",
            "impl KeptBytes {\n",
            "    pub(crate) const NONE: Self = Self;\n",
            "}\n",
            "\n",
            "/// The owner's rest until its certified end as the start form names it: a marker with the one value `NONE`, since the start commit's storage rests on no certified end.\n",
            "#[cfg(test)]\n",
            "#[derive(Debug, Clone, Copy, PartialEq, Eq)]\n",
            "pub(crate) struct Rest;\n",
            "\n",
            "#[cfg(test)]\n",
            "impl Rest {\n",
            "    pub(crate) const NONE: Self = Self;\n",
            "}\n",
            "\n",
            "/// The kind of a turn as the start form names it: one value, since the start commit's mappings record states no kind.\n",
            "#[cfg(test)]\n",
            "#[derive(Debug, Clone, Copy, PartialEq, Eq)]\n",
            "pub(crate) struct Unkinded;\n",
            "\n",
            "/// No pass: the start commit's owner holds no bound of turns or of time under which a turn skips its maintenance stage, so `tended` of `cell/ops.rs`, which skips the log's stage only while its count of skipped turns is below the first number and the time since the stage last ran is below the second, runs the stage in each turn that read a time.\n",
            "pub(crate) const LOG_PASS: (u32, u64) = (0, 0);\n",
            "\n",
            "/// The one kind of a turn that a case writes by hand.\n",
            "#[cfg(test)]\n",
            "pub(crate) const UNMAPPED: Unkinded = Unkinded;\n",
            "\n",
            "/// Whether a publication's refusal is the suffix log's: the start commit's variant carries no shortage.\n",
            "pub(crate) fn history_refused(error: &crate::storage::FillPublishError) -> bool {\n",
            "    matches!(error, crate::storage::FillPublishError::History)\n",
            "}\n",
            "\n",
            "/// Nothing: the start commit's `VolumeConfig` holds no bytes of a kept tail, and the start form's `keeps` answers false, so no plan states them.\n",
            "pub(crate) fn kept_tail(_volume: &mut crate::storage::VolumeConfig, _bytes: KeptBytes) {}\n",
            "\n",
            "/// Nothing held: the cases of the start commit share no bound of their process's memory, so a case of the start tree takes no part of one.\n",
            "#[cfg(test)]\n",
            "pub(crate) fn holding_mib(_mib: u32) {}\n",
            "\n",
            "/// No lend, for every volume: the start commit's volume lends no fill and its report counts no lend.\n",
            "pub(crate) fn lends_checked<D: crate::storage::Disk>(\n",
            "    _volume: &crate::storage::warm_cycle::RigVolume<'_, '_, D>,\n",
            ") -> u64 {\n",
            "    0\n",
            "}\n",
            "\n",
            "/// The start commit's `Storage::invalidate` of `key`, which spares no resident and so asks `_spares` nothing.\n",
            "pub(crate) fn invalidated(\n",
            "    storage: &Storage<TestPlatform>,\n",
            "    key: &[u8; 32],\n",
            "    _spares: impl Fn(crate::storage::CacheVersion) -> bool,\n",
            "    tries: usize,\n",
            "    budget: &mut crate::storage::WorkBudget,\n",
            ") -> Result<crate::storage::Invalidation, crate::storage::InvalidateError> {\n",
            "    storage.invalidate(key, tries, budget)\n",
            "}\n",
            "\n",
            "/// No seat and no error: the start commit's `CpuSet` seats no thread under a memory policy, so the thread keeps the policy it has.\n",
            "pub(crate) fn seated(_set: &crate::storage::CpuSet) -> io::Result<Option<io::Error>> {\n",
            "    Ok(None)\n",
            "}\n",
            "\n",
            "/// Nothing: the start commit's volume lends no fill ahead of a certified end and holds no such end.\n",
            "pub(crate) fn cold_lent<P: crate::storage::Platform, D: crate::storage::Disk>(\n",
            "    _volume: &mut crate::storage::Volume<'_, '_, P, D>,\n",
            ") {\n",
            "}\n",
            "\n",
            "/// Nothing: the start commit's capture states no key pair, and its cut holds none.\n",
            "pub(crate) fn cut_keyed(\n",
            "    _storage: &Storage<TestPlatform>,\n",
            "    _cut: &mut crate::storage::checkpoint::Cut,\n",
            ") {\n",
            "}\n",
            "\n",
            "/// Nothing: the start commit's test platform holds no such word, so a storage that an input check builds for a figure keeps its ranges mapped as that platform's drop leaves them.\n",
            "pub(crate) fn returning(_storage: &Storage<TestPlatform>) {}\n",
            "\n",
            "/// Nothing, as [`returning`]: the start commit's arena names no platform.\n",
            "pub(crate) fn arena_returning(_arena: &crate::storage::BufferArena<TestPlatform>) {}\n",
            "\n",
            "/// `Ok`: the start commit's storage rests on no certified end, and the start form's `Rest` holds the one value `NONE`.\n",
            "#[cfg(test)]\n",
            "pub(crate) fn rested(\n",
            "    _storage: &Storage<TestPlatform>,\n",
            "    _rest: Rest,\n",
            ") -> Result<(), std::convert::Infallible> {\n",
            "    Ok(())\n",
            "}\n",
            "\n",
            "/// Whether a maintenance report's domain is short of a mark, by the rule of the start commit's `DomainReport::short`, which that crate keeps private: a domain with a member whose placeable units less its escrow, with the units in flight, stand below its low mark, or whose free slots with those in flight stand below its slot mark.\n",
            "#[cfg(test)]\n",
            "pub(crate) fn domain_short(domain: &crate::storage::DomainReport) -> bool {\n",
            "    let units = domain.placeable_units.saturating_sub(domain.escrow_units) + domain.in_flight_units;\n",
            "    let slots = domain.free_slots + domain.in_flight;\n",
            "    domain.members > 0 && (units < domain.low_units || slots < domain.min_free_slots)\n",
            "}\n",
            "\n",
            "/// 0: the start commit's report counts no slot of a fill apart.\n",
            "#[cfg(test)]\n",
            "pub(crate) fn filling_slots(_domain: &crate::storage::DomainReport) -> usize {\n",
            "    0\n",
            "}\n",
        ),
    ),
    (
        RECORD,
        concat!(
            "    use std::num::{NonZeroU16, NonZeroU32};\n",
            "\n",
            "    use crate::failover::records::{Ancestry, Host, Reach, ShardRecord, VolumeId};\n",
            "    use crate::net::ownership::{Shard, ShardGeneration};\n",
            "    ShardRecord {\n",
            "        shard: Shard::new(7).expect(\"nonzero shard\"),\n",
            "        generation: ShardGeneration::new(3).expect(\"a generation above zero\"),\n",
            "        active: VolumeId::new(\"vol-0a\").expect(\"a volume ID\"),\n",
            "        owner: Host::new(PLANNED_OWNER).expect(\"nonzero host\"),\n",
            "        attempts: 0,\n",
            "        spare: Some((\n",
            "            VolumeId::new(\"vol-0b\").expect(\"a volume ID\"),\n",
            "            Host::new(PLANNED_OWNER + 1).expect(\"nonzero host\"),\n",
            "        )),\n",
            "        checkpoint: None,\n",
            "        cut: 0,\n",
            "        pages: NonZeroU16::new(2).expect(\"nonzero pages\"),\n",
            "        page_cap: NonZeroU32::new(4096).expect(\"a nonzero page cap\"),\n",
            "        namespace: crate::storage::store::sim::NAMESPACE,\n",
            "        ancestry: Ancestry::default(),\n",
            "        standby: None,\n",
            "        reach: Reach::Shared,\n",
            "        label: None,\n",
            "        binding: None,\n",
            "    }\n",
            "}\n",
            "\n",
            "const PLANNED_OWNER: u64 = 11;\n",
            "\n",
            "/// The acknowledged bump activates a session at `generation` with attempt number `attempts + 1`.\n",
            "pub(crate) fn session_at(generation: u64, attempts: u32) -> crate::storage::recovery::Session {\n",
            "    use crate::failover::records::ShardRecord;\n",
            "    use crate::net::ownership::ShardGeneration;\n",
            "    use crate::storage::recovery::Session;\n",
            "    use crate::storage::store::sim::{MemLog, Shared};\n",
            "    use crate::storage::store::{Client, Key};\n",
            "    let store = Shared::new();\n",
            "    let record = ShardRecord {\n",
            "        generation: ShardGeneration::new(generation).expect(\"a generation above zero\"),\n",
            "        attempts,\n",
            "        ..planned_record()\n",
            "    };\n",
            "    let shard = record.shard;\n",
            "    let created = Client::open(store.clone(), MemLog::default())\n",
            "        .map(|mut client| client.create_shard(record));\n",
            "    assert!(\n",
            "        matches!(created, Ok(Ok(_))),\n",
            "        \"the simulated store takes the record\"\n",
            "    );\n",
            "    let mut client =\n",
            "        Client::open(store, MemLog::default()).expect(\"a client over the simulated store\");\n",
            "    let read = (client.read::<ShardRecord>(Key::Shard(shard))).expect(\"the record reads\");\n",
            "    let bumped = client.bump(&read).expect(\"the bump is acknowledged\");\n",
            "    Session::activate(bumped).expect(\"the bump activates a session\")\n",
            "}\n",
        ),
        concat!(
            "    crate::storage::store_tests::record()\n",
            "}\n",
            "\n",
            "pub(crate) use crate::storage::recovery::session_at;\n",
        ),
    ),
    (
        QUEUE,
        concat!(
            "/// The config the bind step is asked at a table of `depth`: the one [`asked_of`] gives for the queue pairs of the recorded NVMe entry's kind, or for no pairs where the lock reads no entry. If `mappings()` returns an error, `asked` uses `CONFIG.queue_pairs`.\n",
            "pub(crate) fn asked(depth: u16, lock: &OwnerLock) -> SpdkConfig {\n",
            "    use crate::storage::AttachShape;\n",
            "    let entry = (lock.0.mappings().ok()).and_then(|mappings| mappings.nvme);\n",
            "    let pairs = entry.map(|entry| AttachShape::queue_pairs(entry.kind));\n",
            "    super::device::asked_of(depth, pairs)\n",
            "}\n",
        ),
        concat!(
            "/// The config the bind step is asked at a table of `depth`, the one [`asked_of`] gives for no pairs: the start commit's config holds a queue depth and two timeouts alone, so the start form reads no record through the lock.\n",
            "pub(crate) fn asked(depth: u16, _lock: &OwnerLock) -> SpdkConfig {\n",
            "    super::device::asked_of(depth, None)\n",
            "}\n",
        ),
    ),
    (
        QUEUE,
        concat!(
            "/// The queue pairs that the row of the attach facts' kind asks, beside the queue the controller granted. `None` where `facts` is `None` or states no grant.\n",
            "pub(crate) fn queue_granted(\n",
            "    facts: Option<&AttachFacts>,\n",
            ") -> Option<(u32, crate::storage::QueueGrant)> {\n",
            "    use crate::storage::AttachShape;\n",
            "    let facts = facts?;\n",
            "    Some((\n",
            "        AttachShape::queue_pairs(facts.kind),\n",
            "        facts.identify.queue()?,\n",
            "    ))\n",
            "}\n",
        ),
        concat!(
            "/// The queue grant as the start form names it, for the `part` that `cell/device.rs` reads off a grant. The start commit's identify data states no grant, and no value of this type can be made: its second member is of a type that has no value.\n",
            "#[derive(Clone, Copy)]\n",
            "pub(crate) struct Ungranted {\n",
            "    pub(crate) part: u32,\n",
            "    _never: std::convert::Infallible,\n",
            "}\n",
            "\n",
            "/// No grant, for all facts: the start commit's attach facts state no kind and its identify data no queue grant.\n",
            "pub(crate) fn queue_granted(_facts: Option<&AttachFacts>) -> Option<(u32, Ungranted)> {\n",
            "    None\n",
            "}\n",
        ),
    ),
    (
        QUEUE,
        concat!(
            "/// Writes the member `queue` of `io`, the pairs asked beside the grant's pairs, entries and commands, and answers whether the grant holds fewer pairs than asked. With no grant the member reads null and the answer is `true`.\n",
            "pub(crate) fn queue_noted(\n",
            "    mut io: serde_json::Value,\n",
            "    granted: Option<(u32, crate::storage::QueueGrant)>,\n",
            ") -> (serde_json::Value, bool) {\n",
            "    let Some((requested, queue)) = granted else {\n",
            "        io[\"queue\"] = serde_json::Value::Null;\n",
            "        return (io, true);\n",
            "    };\n",
            "    io[\"queue\"] = serde_json::json!({\n",
            "        \"pairs_requested\": requested,\n",
            "        \"pairs\": queue.pairs,\n",
            "        \"entries\": queue.entries,\n",
            "        \"commands\": queue.commands,\n",
            "    });\n",
            "    (io, queue.pairs < requested)\n",
            "}\n",
        ),
        concat!(
            "/// Writes the member `queue` of `io` as null and answers `false`: the start commit states no grant, so no attach falls short of one.\n",
            "pub(crate) fn queue_noted(\n",
            "    mut io: serde_json::Value,\n",
            "    _granted: Option<(u32, Ungranted)>,\n",
            ") -> (serde_json::Value, bool) {\n",
            "    io[\"queue\"] = serde_json::Value::Null;\n",
            "    (io, false)\n",
            "}\n",
        ),
    ),
    (
        PROGRAM,
        concat!(
            "/// Locks the program's pages through the platform of `arena`. A refused lock is said in one line and refuses nothing.\n",
            "pub(crate) fn lock_program(arena: &crate::storage::BufferArena<TestPlatform>) {\n",
            "    use crate::storage::Platform;\n",
            "    if let Err(unlocked) = arena.platform().lock_program() {\n",
            "        let line = format_args!(\"cell: the program's pages stay unlocked: {unlocked}\");\n",
            "        super::said::said(line);\n",
            "    }\n",
            "}\n",
        ),
        concat!(
            "/// Locks nothing and says nothing: the start commit's platform holds no lock of the program's pages.\n",
            "pub(crate) fn lock_program(_arena: &crate::storage::BufferArena<TestPlatform>) {}\n",
        ),
    ),
    (
        ONCE_FREE,
        concat!(
            "#[cfg(test)]\n",
            "pub(super) use super::super::io2::tenure_tests::{acquired_once_free, lifecycle_once_free};\n",
        ),
        concat!(
            "/// [`OwnerLock::acquire`] on `held`, under the retry of [`once_free`].\n",
            "#[cfg(test)]\n",
            "pub(super) fn acquired_once_free(held: &Path) -> io::Result<OwnerLock> {\n",
            "    once_free(|| OwnerLock::acquire(held))\n",
            "}\n",
            "\n",
            "/// The lifecycle lock of `dir`, under the retry of [`once_free`].\n",
            "#[cfg(test)]\n",
            "pub(super) fn lifecycle_once_free(dir: &Path) -> io::Result<File> {\n",
            "    once_free(|| super::commands::lifecycle(dir))\n",
            "}\n",
            "\n",
            "/// `once_free` calls `ask` at least once and returns its answer, unless that answer is `WouldBlock` and less than ten seconds have passed since the first call: it then sleeps 1 ms and asks again. The bound waits out a child process that another case of this test process started and that keeps its inherited copy of a released lock's descriptor until its `exec`.\n",
            "#[cfg(test)]\n",
            "fn once_free<T>(mut ask: impl FnMut() -> io::Result<T>) -> io::Result<T> {\n",
            "    let first = Instant::now();\n",
            "    loop {\n",
            "        let answer = ask();\n",
            "        let busy = (answer.as_ref()).is_err_and(|error| error.kind() == io::ErrorKind::WouldBlock);\n",
            "        if !busy || first.elapsed() >= Duration::from_secs(10) {\n",
            "            return answer;\n",
            "        }\n",
            "        std::thread::sleep(Duration::from_millis(1));\n",
            "    }\n",
            "}\n",
        ),
    ),
    (
        FRAMES,
        concat!(
            "/// The words by which a start refuses `host` for its DMA posture ahead of its environment, by the crate's own admission; `None` where it admits the posture. `early` is the caller's allowance of a start with no IOMMU, which the policy takes. A refusal reads `registration: Frames:` and each road the rule of held frames does not show closed where `early` is set and the reading holds such roads, and `registration: Mode:` and the posture, its roads left out, in every other case.\n",
            "pub(crate) fn posture_refused(host: &Host, early: bool) -> Option<String> {\n",
            "    use crate::native::{DmaObserved, DmaPolicy};\n",
            "    let observed = DmaObserved::read(&host.0);\n",
            "    let policy = DmaPolicy {\n",
            "        allow_no_iommu: early,\n",
            "    };\n",
            "    if DmaObserved::admitted(observed, policy) {\n",
            "        return None;\n",
            "    }\n",
            "    let posture = DmaObserved {\n",
            "        movable: None,\n",
            "        ..observed\n",
            "    };\n",
            "    Some(match observed.movable.filter(|_| early) {\n",
            "        Some(roads) => format!(\"registration: Frames: {roads}\"),\n",
            "        None => format!(\"registration: Mode: {posture:?}\"),\n",
            "    })\n",
            "}\n",
            "\n",
            "/// [`posture_refused`] under the allowance. The crate's reader takes no root of the descriptor alias from the cell, so `_alias` changes no answer.\n",
            "#[cfg(test)]\n",
            "pub(crate) fn posture_through(host: &Host, _alias: &Path) -> Option<String> {\n",
            "    posture_refused(host, true)\n",
            "}\n",
        ),
        concat!(
            "/// The start form's own read of the two roads by which a kernel moves a huge page by itself, since the start commit's crate reads neither: the words by which a start refuses `host`, which open `registration: Frames:` and name each road the read does not show closed. Under `early`, the caller's allowance of a start with no IOMMU, it leaves the roads unread only where a guest IOMMU reads present, which rules out a physical address for a device. Under every other reading of the guest IOMMU, one that did not read among them, it reads both, whatever VFIO's mode reads: the start commit's registration reads that mode again and holds no check of the roads, so a mode that read off here and reads on there would hand a device a page's physical address with no road read. With no guest IOMMU and the mode off, that registration admits no posture, so the read refuses no start that could succeed. A contiguous memory area is closed where `CmaTotal` of `meminfo` reads 0, or where the text holds no line of the areas and one `Hugepagesize` line; either field is a count of kibibytes whose bytes fit a `u64`. Soft offlining is closed where `vm.enable_soft_offline` reads 0, or where the kernel has neither that switch nor `vm.memory_failure_recovery`. A file or a value of the roads that does not read shows no closed road. Each name is looked up in the directory held ahead of it, through that directory's descriptor and with no link followed, so only a name that the held directory does not hold is the kernel's own absence: `sys`, `vm` and each file below the root of `proc`. A regular file is pinned, its type is read on the pin, and it is read through the pin's path under the descriptor alias, with no wait, where it stands on the mount of its root; a pin that does not open again is an error and no absence. `memory_failure_recovery` is never opened: its entry is judged by the metadata that the held `vm` gives for its name. A road opened behind the read is not seen. It reads nothing where `early` is clear and refuses nothing there: the start commit's registration refuses a posture it does not admit at its own mode step, behind the environment's start.\n",
            "pub(crate) fn posture_refused(host: &Host, early: bool) -> Option<String> {\n",
            "    if !early {\n",
            "        return None;\n",
            "    }\n",
            "    roads_refused(host, Path::new(state::ALIAS))\n",
            "}\n",
            "\n",
            "/// [`posture_refused`] under the allowance, with `alias` in the place of the root under which a thread opens a descriptor it holds again: a case hands it a root that does not stand.\n",
            "#[cfg(test)]\n",
            "pub(crate) fn posture_through(host: &Host, alias: &Path) -> Option<String> {\n",
            "    roads_refused(host, alias)\n",
            "}\n",
            "\n",
            "fn roads_refused(host: &Host, alias: &Path) -> Option<String> {\n",
            "    if host.0.guest_iommu() == Some(true) {\n",
            "        return None;\n",
            "    }\n",
            "    let roads = [\n",
            "        contiguous_road(&host.0.proc, alias),\n",
            "        offline_road(&host.0.proc, alias),\n",
            "    ];\n",
            "    let roads: Vec<String> = roads.into_iter().flatten().collect();\n",
            "    let opening = \"registration: Frames: no IOMMU pins a huge page here, and the kernel may move one that a device addresses\";\n",
            "    (!roads.is_empty()).then(|| format!(\"{opening}: {}\", roads.join(\"; and \")))\n",
            "}\n",
            "\n",
            "/// The most bytes a read of the roads takes of one file.\n",
            "const FRAME_BYTES: usize = 1 << 16;\n",
            "\n",
            "/// The entry at `name` in the directory `held`, opened through that directory's descriptor with `flags` and no link followed at the name. `Ok(None)` where the directory holds no such name, which `openat` reports as `ENOENT` for a held directory that stands: the kernel's own absence. Every other failure is an error.\n",
            "fn frame_entry(held: &File, name: &str, flags: libc::c_int) -> io::Result<Option<File>> {\n",
            "    use std::os::fd::FromRawFd;\n",
            "    let name = std::ffi::CString::new(name)?;\n",
            "    let flags = flags | libc::O_NOFOLLOW | libc::O_CLOEXEC;\n",
            "    // SAFETY: `held` keeps its descriptor open across the call, and `name` is a NUL-terminated string that lives through it.\n",
            "    let opened = unsafe { libc::openat(held.as_raw_fd(), name.as_ptr(), flags) };\n",
            "    if opened >= 0 {\n",
            "        // SAFETY: `openat` returned a descriptor that no other value owns.\n",
            "        return Ok(Some(unsafe { File::from_raw_fd(opened) }));\n",
            "    }\n",
            "    let error = io::Error::last_os_error();\n",
            "    match error.raw_os_error() {\n",
            "        Some(libc::ENOENT) => Ok(None),\n",
            "        _ => Err(error),\n",
            "    }\n",
            "}\n",
            "\n",
            "/// The directory that `names` lead to below `root`, held by its descriptor. `root` is opened as a directory with no link followed, and each name is then looked up in the directory held ahead of it ([`frame_entry`]) and must stand on the mount of `root` (`held_on` of `cell/measure.rs`). `Ok(None)` where a name is absent from the directory held ahead of it. A link at a name, an entry of another type and a directory of another mount are errors.\n",
            "fn frame_directory(root: &Path, own: libc::c_long, names: &[&str]) -> io::Result<Option<File>> {\n",
            "    let mut held = super::measure::held_directory(root, own, root)?;\n",
            "    for name in names {\n",
            "        let Some(next) = frame_entry(&held, name, libc::O_RDONLY | libc::O_DIRECTORY)? else {\n",
            "            return Ok(None);\n",
            "        };\n",
            "        held = super::measure::held_on(root, own, next)?;\n",
            "    }\n",
            "    Ok(Some(held))\n",
            "}\n",
            "\n",
            "/// The text of the regular file at `name` in the directory `held` under `root`: `Ok(None)` where the directory holds no such name, and an error for a link, an entry of another type, a pin that does not open again under `alias`, an entry on another mount than the root's, and a text above [`FRAME_BYTES`] bytes or outside UTF-8. The steps behind the lookup are the checked reader's: `reopened` of `cell/state.rs` and `base` and `shown_on` of `cell/measure.rs`.\n",
            "fn frame_text(\n",
            "    (root, own): (&Path, libc::c_long),\n",
            "    held: &File,\n",
            "    name: &str,\n",
            "    alias: &Path,\n",
            ") -> io::Result<Option<String>> {\n",
            "    let Some(pinned) = frame_entry(held, name, libc::O_PATH)? else {\n",
            "        return Ok(None);\n",
            "    };\n",
            "    let file = state::reopened(pinned, name, alias)?;\n",
            "    if !file.metadata()?.is_file() {\n",
            "        return Err(io::Error::other(\"the entry is no regular file\"));\n",
            "    }\n",
            "    let Some((_root, base)) = super::measure::base(root, own) else {\n",
            "        return Err(io::Error::other(\"the root shows no mount\"));\n",
            "    };\n",
            "    let bytes = super::measure::shown_on(base, file, FRAME_BYTES, |_| true)?;\n",
            "    match String::from_utf8(bytes) {\n",
            "        Ok(text) => Ok(Some(text)),\n",
            "        Err(_) => Err(io::ErrorKind::InvalidData.into()),\n",
            "    }\n",
            "}\n",
            "\n",
            "/// The road of a contiguous memory area as the text of `meminfo` under `proc` shows it, in the refusal's words: `None` where it reads closed.\n",
            "fn contiguous_road(proc: &Path, alias: &Path) -> Option<String> {\n",
            "    let unread = \"CmaTotal of /proc/meminfo gives no reading, and a start needs it at 0\";\n",
            "    let own = libc::PROC_SUPER_MAGIC;\n",
            "    let meminfo = frame_directory(proc, own, &[])\n",
            "        .and_then(|held| frame_text((proc, own), &held.expect(\"the root\"), \"meminfo\", alias));\n",
            "    let Ok(Some(text)) = meminfo else {\n",
            "        return Some(unread.to_owned());\n",
            "    };\n",
            "    // A field is one line of its name, a colon, spaces, decimal digits and ` kB`: a count of kibibytes whose bytes fit a `u64`.\n",
            "    let kibibytes = |name: &str| {\n",
            "        let mut values =\n",
            "            (text.lines()).filter_map(|line| line.strip_prefix(name)?.strip_prefix(':'));\n",
            "        let (value, None) = (values.next()?, values.next()) else {\n",
            "            return None;\n",
            "        };\n",
            "        let count = value.strip_suffix(\" kB\")?.trim_start_matches(' ');\n",
            "        let digits = !count.is_empty() && count.bytes().all(|digit| digit.is_ascii_digit());\n",
            "        let fits = |count: &u64| digits && count.checked_mul(1024).is_some();\n",
            "        count.parse::<u64>().ok().filter(fits)\n",
            "    };\n",
            "    let total = match text.lines().any(|line| line.starts_with(\"Cma\")) {\n",
            "        true => kibibytes(\"CmaTotal\"),\n",
            "        false => kibibytes(\"Hugepagesize\").map(|_| 0),\n",
            "    };\n",
            "    match total {\n",
            "        Some(0) => None,\n",
            "        Some(total) => Some(format!(\n",
            "            \"CmaTotal: {total} kB: take numa_cma= off the kernel's command line, add cma=0 there and boot the host\"\n",
            "        )),\n",
            "        None => Some(unread.to_owned()),\n",
            "    }\n",
            "}\n",
            "\n",
            "/// Whether the held `vm` holds the entry of the handling of memory failures, by its metadata alone and with no open: `Ok(false)` where `vm` holds no such name, `Ok(true)` for a regular file on the device of `vm`, and an error for anything else.\n",
            "fn handling(vm: &File) -> io::Result<bool> {\n",
            "    let mut found = std::mem::MaybeUninit::<libc::stat>::zeroed();\n",
            "    let name = c\"memory_failure_recovery\";\n",
            "    let flags = libc::AT_SYMLINK_NOFOLLOW;\n",
            "    // SAFETY: `vm` keeps its descriptor open across the call, `name` is a NUL-terminated string, and `found` is writable for one `stat` record.\n",
            "    if unsafe { libc::fstatat(vm.as_raw_fd(), name.as_ptr(), found.as_mut_ptr(), flags) } != 0 {\n",
            "        let error = io::Error::last_os_error();\n",
            "        return match error.raw_os_error() {\n",
            "            Some(libc::ENOENT) => Ok(false),\n",
            "            _ => Err(error),\n",
            "        };\n",
            "    }\n",
            "    // SAFETY: the call returned 0, so it wrote the record.\n",
            "    let found = unsafe { found.assume_init() };\n",
            "    let regular = found.st_mode & libc::S_IFMT == libc::S_IFREG;\n",
            "    match regular && found.st_dev == vm.metadata()?.dev() {\n",
            "        true => Ok(true),\n",
            "        false => Err(io::Error::other(\n",
            "            \"the entry is no file of the held directory\",\n",
            "        )),\n",
            "    }\n",
            "}\n",
            "\n",
            "/// The road of soft offlining as the two entries of `sys/vm` under `proc` show it, in the refusal's words: `None` where it reads closed. `vm` is held ahead of both lookups, and each entry is looked up through its descriptor. The switch is read as the kernel writes it, one digit and at most one line feed; a padded value gives no reading here, where the crate's reader trims white space, so the start form refuses where the head form reads `0`. The entry of the handling is judged by [`handling`]: a regular file on the device of the held `vm` is the handling present, no entry at its name is the handling absent, and anything else is no reading. A regular file mounted over the entry reads as the handling present where it stands on the device of `vm`, since the device number does not tell it from the kernel's own, and as no reading where it stands on another device; both refuse, and only an absent name reads as no handling.\n",
            "fn offline_road(proc: &Path, alias: &Path) -> Option<String> {\n",
            "    let unread = \"vm.enable_soft_offline gives no reading, and a start needs it at 0\";\n",
            "    let own = libc::PROC_SUPER_MAGIC;\n",
            "    let Ok(Some(vm)) = frame_directory(proc, own, &[\"sys\", \"vm\"]) else {\n",
            "        return Some(unread.to_owned());\n",
            "    };\n",
            "    match frame_text((proc, own), &vm, \"enable_soft_offline\", alias) {\n",
            "        Ok(Some(text)) => match text.strip_suffix('\\n').unwrap_or(&text) {\n",
            "            \"0\" => None,\n",
            "            \"1\" => Some(\"vm.enable_soft_offline = 1: set vm.enable_soft_offline=0\".to_owned()),\n",
            "            _ => Some(unread.to_owned()),\n",
            "        },\n",
            "        Ok(None) => match handling(&vm) {\n",
            "            Ok(false) => None,\n",
            "            Ok(true) => Some(\n",
            "                \"a kernel that offlines pages softly and has no vm.enable_soft_offline: boot a kernel that has it and set vm.enable_soft_offline=0\"\n",
            "                    .to_owned(),\n",
            "            ),\n",
            "            Err(_) => Some(unread.to_owned()),\n",
            "        },\n",
            "        Err(_) => Some(unread.to_owned()),\n",
            "    }\n",
            "}\n",
        ),
    ),
    (
        QUEUE,
        concat!(
            "/// The config a bind step is asked at a table of `depth` for `pairs` queue pairs: the queue depth that `queue_depth` of `cell/device.rs` gives, with `pairs`, or the harness's own count of pairs for `None`, and with no report of a slow command registered.\n",
            "pub(crate) fn asked_of(depth: u16, pairs: Option<u32>) -> SpdkConfig {\n",
            "    SpdkConfig {\n",
            "        queue_depth: super::device::queue_depth(depth),\n",
            "        queue_pairs: pairs.unwrap_or(super::super::CONFIG.queue_pairs),\n",
            "        timeout_io_us: None,\n",
            "        ..super::super::CONFIG\n",
            "    }\n",
            "}\n",
        ),
        concat!(
            "/// The config a bind step is asked at a table of `depth`: the queue depth that `queue_depth` of `cell/device.rs` gives and no word of `_pairs`, since the start commit's config holds a queue depth and two timeouts alone.\n",
            "pub(crate) fn asked_of(depth: u16, _pairs: Option<u32>) -> SpdkConfig {\n",
            "    SpdkConfig {\n",
            "        queue_depth: super::device::queue_depth(depth),\n",
            "        ..super::super::CONFIG\n",
            "    }\n",
            "}\n",
        ),
    ),
    (
        RUN,
        concat!(
            "/// The runs of `volume` that wait for a flush.\n",
            "#[inline]\n",
            "pub(crate) fn waiting_runs<D: crate::storage::Disk>(\n",
            "    volume: &crate::storage::Volume<'_, '_, TestPlatform, D>,\n",
            ") -> u32 {\n",
            "    volume.waiting_runs()\n",
            "}\n",
        ),
        concat!(
            "/// No run, for every volume: the start commit's volume joins no writes into runs, so none waits for a flush.\n",
            "#[inline]\n",
            "pub(crate) fn waiting_runs<D: crate::storage::Disk>(\n",
            "    _volume: &crate::storage::Volume<'_, '_, TestPlatform, D>,\n",
            ") -> u32 {\n",
            "    0\n",
            "}\n",
        ),
    ),
    (
        FIT,
        concat!(
            "/// Sets the volume's two switches of joined writes, `best_fit` and `hold_full`. Both act under a nonzero `write_join` alone: the volume's placement leaves address order under `best_fit`, and `hold_full` changes when a flush holds the newest open run.\n",
            "pub(crate) fn fitted(volume: &mut crate::storage::VolumeConfig, best_fit: bool, hold_full: bool) {\n",
            "    (volume.best_fit, volume.hold_full) = (best_fit, hold_full);\n",
            "}\n",
            "\n",
            "/// Sets the parts the volume lays its payload in, which a shape's record states.\n",
            "pub(crate) fn parted(volume: &mut crate::storage::VolumeConfig, parts: u32) {\n",
            "    volume.payload_parts = parts;\n",
            "}\n",
        ),
        concat!(
            "/// Nothing: the start commit's `VolumeConfig` holds neither switch. Both act on joined writes alone, and the start form's plan refuses every join: the start commit's volume places a record at the best fit of its free-run index and holds no run.\n",
            "pub(crate) fn fitted(\n",
            "    _volume: &mut crate::storage::VolumeConfig,\n",
            "    _best_fit: bool,\n",
            "    _hold_full: bool,\n",
            ") {\n",
            "}\n",
            "\n",
            "/// Nothing: the start commit's `VolumeConfig` holds no `payload_parts`. The start form's plan selects no shape and its `parts` answers 1 for every kind, so the one value that could reach this call is the one part the start commit's volume lays its payload in.\n",
            "pub(crate) fn parted(_volume: &mut crate::storage::VolumeConfig, _parts: u32) {}\n",
        ),
    ),
    (
        FIT,
        concat!(
            "/// The two switches that the attach shape's row states for `kind`, `best_fit` then `hold_full`, and neither for a word that names no kind.\n",
            "pub(crate) fn fit(kind: &str) -> (bool, bool) {\n",
            "    let row = crate::storage::AttachShape::named(kind);\n",
            "    row.map_or((false, false), |row| (row.best_fit, row.hold_full))\n",
            "}\n",
            "\n",
            "/// The bytes of a kept tail that the attach shape's row states for `kind`, and `none` for a word that names no kind.\n",
            "pub(crate) fn kept_bytes(kind: &str, none: crate::storage::KeptBytes) -> crate::storage::KeptBytes {\n",
            "    let row = crate::storage::AttachShape::named(kind);\n",
            "    row.map_or(none, |row| row.kept_bytes)\n",
            "}\n",
        ),
        concat!(
            "/// Neither switch, for every kind: the start commit holds no attach shape, so no row states one.\n",
            "pub(crate) fn fit(_kind: &str) -> (bool, bool) {\n",
            "    (false, false)\n",
            "}\n",
            "\n",
            "/// `none` as given, for every kind: the start commit holds no attach shape, so no row states the bytes of a kept tail. It holds no type of those bytes either, so the function takes and returns any type.\n",
            "pub(crate) fn kept_bytes<T>(_kind: &str, none: T) -> T {\n",
            "    none\n",
            "}\n",
        ),
    ),
    (
        KEPT,
        concat!(
            "/// The validated config with the tails the host's plan keeps over `config`, which validated to `validated` and whose engine charge beside `index` is `total`; `validated` itself where the plan keeps none.\n",
            "pub(crate) fn kept(\n",
            "    config: crate::storage::StorageConfig,\n",
            "    validated: crate::storage::ValidatedConfig,\n",
            "    index: &crate::index::ValidatedIndex,\n",
            "    total: usize,\n",
            ") -> crate::storage::ValidatedConfig {\n",
            "    crate::host::plan::keeping(config, validated, index, total).1\n",
            "}\n",
        ),
        concat!(
            "/// `validated` as given: the start commit holds no host plan and its volume keeps no tails.\n",
            "pub(crate) fn kept(\n",
            "    _config: crate::storage::StorageConfig,\n",
            "    validated: crate::storage::ValidatedConfig,\n",
            "    _index: &crate::index::ValidatedIndex,\n",
            "    _total: usize,\n",
            ") -> crate::storage::ValidatedConfig {\n",
            "    validated\n",
            "}\n",
        ),
    ),
];

/// `place` names the line of `text` that holds the byte at `byte`, with the line's text.
fn place(name: &str, text: &str, byte: usize) -> String {
    let before = &text.as_bytes()[..byte.min(text.len())];
    let number = before.iter().filter(|&&byte| byte == b'\n').count() + 1;
    let from = before.iter().rposition(|&byte| byte == b'\n');
    let from = from.map_or(0, |feed| feed + 1);
    let line = text[from..].lines().next().unwrap_or("");
    format!("{name} line {number}: {line}")
}

/// The two forms are one text apart from the listed replacements. Every byte between two replacements is compared directly, so an edit of both forms passes with the list as it is, and an edit of one form fails with the word of the replacement nearest the first byte that differs. Byte-equal files, the start checkout behind the recipe's copy, pass.
#[test]
fn the_two_forms_of_the_binding_file_differ_in_the_listed_replacements_alone() {
    let (head, start) = (include_str!("binding.rs"), include_str!("binding_start.rs"));
    if head == start {
        return;
    }
    let same = |head: &str, start: &str| {
        let pairs = head.bytes().zip(start.bytes());
        pairs.take_while(|(head, start)| head == start).count()
    };
    let differing = |word: &str, in_head: usize, in_start: usize| {
        format!(
            "{word}: the forms differ outside the listed replacements\n{}\n{}",
            place("binding.rs", head, in_head),
            place("binding_start.rs", start, in_start)
        )
    };
    let (mut from_head, mut from_start) = (0, 0);
    let mut last = REPLACEMENTS[0].0;
    for (word, in_head, in_start) in REPLACEMENTS {
        assert!(!in_head.is_empty(), "{word}: {in_start:?}");
        let Some(gap) = head[from_head..].find(in_head) else {
            let behind = place("binding.rs", head, from_head);
            panic!("{word}: no {in_head:?} behind {behind}");
        };
        let rest = &start[from_start..];
        let shared = same(&head[from_head..from_head + gap], rest);
        if shared < gap {
            let nearest = if shared < gap - shared { last } else { word };
            let (in_head, in_start) = (from_head + shared, from_start + shared);
            panic!("{}", differing(nearest, in_head, in_start));
        }
        if !rest[gap..].starts_with(in_start) {
            let at = place("binding_start.rs", start, from_start + gap);
            panic!("{word}: no {in_start:?} at {at}");
        }
        from_head += gap + in_head.len();
        from_start += gap + in_start.len();
        last = word;
    }
    let (tail, rest) = (&head[from_head..], &start[from_start..]);
    let shared = same(tail, rest);
    if tail != rest {
        let (in_head, in_start) = (from_head + shared, from_start + shared);
        panic!("{}", differing(last, in_head, in_start));
    }
}

fn digest_stated(file: &str) -> &'static str {
    let recipe = include_str!("start-commit-recipe.md");
    let suffix = format!("  $tree/{file}");
    let mut digests = (recipe.lines()).filter_map(|line| line.strip_suffix(suffix.as_str()));
    let digest = digests
        .next()
        .unwrap_or_else(|| panic!("no digest of {file}"));
    assert!(digests.next().is_none(), "{file} has two digests");
    digest
}

/// `warmed.patch` adds `Rig::read_failure` and the four functions from `warmed` to `read_arrays` to the start checkout in two addition-only hunks. Each hunk's added lines must match exactly one contiguous block in this tree's `storage/volume/warm_cycle_tests.rs`.
#[test]
fn the_patch_of_warmed_adds_the_lines_of_this_tree_s_method_and_four_functions() {
    let patch = include_str!("warmed.patch");
    let file = include_str!("../../../../volume/warm_cycle_tests.rs");
    let removed = |line: &&str| line.starts_with('-') && !line.starts_with("---");
    assert_eq!(patch.lines().filter(removed).count(), 0);
    let mut hunks: Vec<Vec<&str>> = Vec::new();
    for line in patch.lines() {
        if line.starts_with("@@") {
            hunks.push(Vec::new());
        } else if let (Some(hunk), Some(added)) = (hunks.last_mut(), line.strip_prefix('+')) {
            hunk.push(added);
        }
    }
    let sizes: Vec<usize> = hunks.iter().map(Vec::len).collect();
    assert_eq!(sizes, [4, 71], "{hunks:#?}");
    let starts: [&[&str]; 2] = [
        &["    fn read_failure(&self) -> Option<String> {"],
        &[
            "pub(crate) fn warmed(",
            "pub(crate) fn install_run(",
            "pub(crate) fn install_tick(",
            "pub(crate) fn read_arrays(",
        ],
    ];
    let lines: Vec<&str> = file.lines().collect();
    for (added, starts) in hunks.iter().zip(starts) {
        for start in starts {
            let named = |line: &&&str| line.starts_with(start);
            assert_eq!(added.iter().filter(named).count(), 1, "{start}");
        }
        let runs = (lines.windows(added.len())).filter(|run| *run == added.as_slice());
        assert_eq!(runs.count(), 1, "{added:#?}");
    }
    assert_eq!(
        sha256_of(patch.as_bytes()),
        digest_stated("$cell/warmed.patch")
    );
    let added = &hunks[1];
    let accessor = [
        "pub(crate) fn install_run() -> usize {",
        "    super::INSTALL_RUN",
        "}",
    ];
    let returns = added.windows(accessor.len()).filter(|run| *run == accessor);
    assert_eq!(returns.count(), 1, "{added:#?}");
}

struct Hunk<'p> {
    first: usize,
    old: usize,
    lines: Vec<(char, &'p str)>,
}

fn hunk_number(text: &str) -> Option<(usize, &str)> {
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    let number = text[..digits].parse().ok()?;
    Some((number, &text[digits..]))
}

fn hunk_range<'t>(text: &'t str, closing: &str) -> Option<((usize, usize), &'t str)> {
    let (first, rest) = hunk_number(text)?;
    let (count, rest) = match rest.strip_prefix(',') {
        Some(rest) => hunk_number(rest)?,
        None => (1, rest),
    };
    Some(((first, count), rest.strip_prefix(closing)?))
}

fn hunk_header(line: &str) -> Result<[usize; 4], String> {
    let refused = || format!("{line:?} is no hunk header");
    let ranges = line.strip_prefix("@@ -").ok_or_else(refused)?;
    let ((first, old), ranges) = hunk_range(ranges, " +").ok_or_else(refused)?;
    let ((second, new), _) = hunk_range(ranges, " @@").ok_or_else(refused)?;
    Ok([first, old, second, new])
}

type PatchFile<'p> = (&'p str, Vec<Hunk<'p>>);

fn patch_files(patch: &str) -> Result<Vec<PatchFile<'_>>, String> {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum At {
        Outside,
        Headed,
        Old,
        Named,
        Hunked,
    }
    let mut files: Vec<PatchFile<'_>> = Vec::new();
    let mut at = At::Outside;
    let mut lines = patch.split_inclusive('\n').enumerate();
    while let Some((index, line)) = lines.next() {
        let number = index + 1;
        let text = line
            .strip_suffix('\n')
            .ok_or_else(|| format!("line {number} has no line feed"))?;
        let opens = text.starts_with("diff --git ");
        at = match at {
            At::Outside | At::Hunked if opens => At::Headed,
            At::Headed if text.starts_with("--- ") => At::Old,
            At::Headed if !opens && !text.starts_with("@@ -") => At::Headed,
            At::Old if text.starts_with("+++ b/") => {
                files.push((&text["+++ b/".len()..], Vec::new()));
                At::Named
            }
            At::Named | At::Hunked if text.starts_with("@@ -") => {
                let [first, old, _, new] =
                    hunk_header(text).map_err(|refusal| format!("line {number}: {refusal}"))?;
                let (mut old_left, mut new_left) = (old, new);
                let mut body = Vec::new();
                while old_left > 0 || new_left > 0 {
                    let short = || {
                        format!(
                            "line {number}: the hunk ends {old_left} old and {new_left} new lines short"
                        )
                    };
                    let (index, line) = lines.next().ok_or_else(short)?;
                    let number = index + 1;
                    let text = line
                        .strip_suffix('\n')
                        .ok_or_else(|| format!("line {number} has no line feed"))?;
                    let (sign, text) = match text.chars().next() {
                        None => (' ', ""),
                        Some(sign @ (' ' | '-' | '+')) => (sign, &text[1..]),
                        Some(_) => {
                            return Err(format!("line {number}: {text:?} is no line of a hunk"));
                        }
                    };
                    let (in_old, in_new) = (sign != '+', sign != '-');
                    if (in_old && old_left == 0) || (in_new && new_left == 0) {
                        return Err(format!(
                            "line {number}: {text:?} stands past its hunk's count"
                        ));
                    }
                    old_left -= usize::from(in_old);
                    new_left -= usize::from(in_new);
                    body.push((sign, text));
                }
                let (_, hunks) = files.last_mut().expect("a named file");
                hunks.push(Hunk {
                    first,
                    old,
                    lines: body,
                });
                At::Hunked
            }
            _ => {
                return Err(format!(
                    "line {number}: {text:?} stands outside a file's patch"
                ));
            }
        };
    }
    match at {
        At::Hunked => Ok(files),
        _ => Err("the patch ends ahead of a file's first hunk".to_owned()),
    }
}

fn patched(start: &str, patch: &str, path: &str) -> String {
    let files = patch_files(patch).unwrap_or_else(|refusal| panic!("{path}: {refusal}"));
    let mut named = files.into_iter().filter(|(file, _)| *file == path);
    let (_, hunks) = named
        .next()
        .unwrap_or_else(|| panic!("the patch changes {path}"));
    assert!(named.next().is_none(), "the patch names {path} twice");
    let lines: Vec<&str> = start.split_inclusive('\n').collect();
    let (mut out, mut at) = (String::new(), 0);
    for hunk in hunks {
        let from = match hunk.old {
            0 => Some(hunk.first),
            _ => hunk.first.checked_sub(1),
        };
        let from = from.filter(|from| (at..=lines.len()).contains(from));
        let from = from.unwrap_or_else(|| panic!("{path}: a hunk at line {}", hunk.first));
        out.extend(lines[at..from].iter().copied());
        at = from;
        for (sign, text) in hunk.lines {
            if sign == '+' {
                out.push_str(text);
                out.push('\n');
                continue;
            }
            let held = lines.get(at).and_then(|line| line.strip_suffix('\n'));
            assert_eq!(held, Some(text), "{path}: line {}", at + 1);
            if sign == ' ' {
                out.push_str(lines[at]);
            }
            at += 1;
        }
    }
    out.extend(lines[at..].iter().copied());
    out
}

fn git_takes(dir: &std::path::Path, patch: &str) -> bool {
    let file = dir.join("case.patch");
    std::fs::write(&file, patch).unwrap();
    let told = git_in(dir, &["apply", "--check", "case.patch"]);
    std::fs::remove_file(&file).unwrap();
    told.status.success()
}

#[test]
fn a_hunk_header_is_read_as_git_apply_reads_it() {
    let scratch = Scratch::new();
    let dir = scratch.path().join("tree");
    repository(&dir, &[]);
    written(dir.join("file"), "one\ntwo\nthree\n");
    let whole = " one\n-two\n+2\n three\n";
    let changed = "one\n2\nthree\n";
    let taken: [(&str, &str, [usize; 4], &str); 6] = [
        ("@@ -1,3 +1,3 @@", whole, [1, 3, 1, 3], changed),
        ("@@ -1,3 +1,3 @@ fn f() {", whole, [1, 3, 1, 3], changed),
        (
            "@@ -1,3 +1,3 @@@@ -9,9 +9,9 @@",
            whole,
            [1, 3, 1, 3],
            changed,
        ),
        ("@@ -01,003 +1,3 @@", whole, [1, 3, 1, 3], changed),
        (
            "@@ -3 +3,2 @@",
            " three\n+four\n",
            [3, 1, 3, 2],
            "one\ntwo\nthree\nfour\n",
        ),
        (
            "@@ -2,2 +2 @@",
            " two\n-three\n",
            [2, 2, 2, 1],
            "one\ntwo\n",
        ),
    ];
    let refused = [
        "@@ -1,3 +1,3",
        "@@ -1,3 +1,3@@",
        "@@ -1,3 +1,3  @@",
        "@@ -1 3 +1,3 @@",
        "@@ -1,3,+1,3 @@",
        "@@ -1,3  +1,3 @@",
        "@@ -1,3 1,3 @@",
        "@@ -1,3 -1,3 @@",
        "@@ -,3 +1,3 @@",
        "@@ -1, +1,3 @@",
        "@@ -1,3 +,3 @@",
        "@@ -1,3 +1, @@",
        "@@ -+1,3 +1,3 @@",
        "@@ --1,3 +1,3 @@",
        "@@ -1,x +1,3 @@",
        "@@ -1,3 +1,3x @@",
        "@@ -1.3 +1.3 @@",
        "@@ - 1,3 +1,3 @@",
        "@@ +1,3 -1,3 @@",
        "@@-1,3 +1,3 @@",
        "@ -1,3 +1,3 @@",
    ];
    let patch = |header: &str, body: &str| {
        format!("diff --git a/file b/file\n--- a/file\n+++ b/file\n{header}\n{body}")
    };
    for (header, body, ranges, result) in taken {
        assert_eq!(hunk_header(header), Ok(ranges), "{header}");
        let patch = patch(header, body);
        assert!(git_takes(&dir, &patch), "git apply refuses {header}");
        assert_eq!(
            patched("one\ntwo\nthree\n", &patch, "file"),
            result,
            "{header}"
        );
    }
    for header in refused {
        assert!(hunk_header(header).is_err(), "{header}");
        let patch = patch(header, whole);
        assert!(!git_takes(&dir, &patch), "git apply takes {header}");
        assert!(patch_files(&patch).is_err(), "{header}");
    }
    let miscounted = [
        ("@@ -1,3 +1,3 @@", " one\n-two\n+2\n"),
        ("@@ -1,2 +1,3 @@", whole),
        ("@@ -1,3 +1,2 @@", whole),
        ("@@ -1,3 +1,3 @@", " one\n-two\n+2\n three"),
        ("@@ -1,3 +1,3 @@", " one\n-two\n+2\n=three\n"),
    ];
    for (header, body) in miscounted {
        let patch = patch(header, body);
        assert!(
            !git_takes(&dir, &patch),
            "git apply takes {header} over {body:?}"
        );
        assert!(patch_files(&patch).is_err(), "{header} over {body:?}");
    }
}

#[test]
fn a_patch_of_two_files_gives_each_file_the_hunks_behind_its_own_header() {
    let scratch = Scratch::new();
    let dir = scratch.path().join("tree");
    repository(&dir, &[]);
    let first = "a\nb\n-- note\nc\nd\ne\nf\ng\nh\ni\nj\n";
    let second = "one\ntwo\nthree\n";
    let patch = concat!(
        "diff --git a/src/first.rs b/src/first.rs\n",
        "index 1111111..2222222 100644\n",
        "--- a/src/first.rs\n",
        "+++ b/src/first.rs\n",
        "@@ -2,3 +2,3 @@ a\n",
        " b\n",
        "--- note\n",
        "+++ noted\n",
        " c\n",
        "@@ -10,2 +10,3 @@\n",
        " i\n",
        "+tail\n",
        " j\n",
        "diff --git a/src/second.rs b/src/second.rs\n",
        "index 3333333..4444444 100644\n",
        "--- a/src/second.rs\n",
        "+++ b/src/second.rs\n",
        "@@ -1,3 +1,3 @@\n",
        " one\n",
        "-two\n",
        "+2\n",
        " three\n",
    );
    let files = patch_files(patch).unwrap();
    let hunks: Vec<(&str, usize)> = files
        .iter()
        .map(|(path, hunks)| (*path, hunks.len()))
        .collect();
    assert_eq!(hunks, [("src/first.rs", 2), ("src/second.rs", 1)]);
    let first_patched = "a\nb\n++ noted\nc\nd\ne\nf\ng\nh\ni\ntail\nj\n";
    let second_patched = "one\n2\nthree\n";
    assert_eq!(patched(first, patch, "src/first.rs"), first_patched);
    assert_eq!(patched(second, patch, "src/second.rs"), second_patched);
    written(dir.join("src/first.rs"), first);
    written(dir.join("src/second.rs"), second);
    written(dir.join("case.patch"), patch);
    let applied = git_in(&dir, &["apply", "case.patch"]);
    assert!(applied.status.success(), "{}", git_said(&applied));
    let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap();
    assert_eq!(read("src/first.rs"), first_patched);
    assert_eq!(read("src/second.rs"), second_patched);
    for cut in [
        "diff --git a/src/second.rs b/src/second.rs\n",
        "--- a/src/second.rs\n",
        "+++ b/src/second.rs\n",
        "@@ -1,3 +1,3 @@\n",
        "@@ -1,3 +1,3 @@\n one\n-two\n",
    ] {
        let end = patch.find(cut).unwrap() + cut.len();
        assert!(patch_files(&patch[..end]).is_err(), "{cut:?}");
    }
    assert!(patch_files(&patch[patch.find("--- a/src/first.rs").unwrap()..]).is_err());
}

fn git_command(root: &std::path::Path, words: &[&str]) -> std::process::Command {
    let mut git = std::process::Command::new("git");
    for (name, _) in std::env::vars_os() {
        if name.as_encoded_bytes().starts_with(b"GIT_") {
            git.env_remove(name);
        }
    }
    let own = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let mut safe = std::ffi::OsString::from("safe.directory=");
    safe.push(own);
    let transports = if words.first() == Some(&"clone") {
        "file"
    } else {
        ""
    };
    git.arg("-c")
        .arg(safe)
        .args(["-c", "core.useReplaceRefs=false", "-C"])
        .arg(root)
        .args(words)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_ALLOW_PROTOCOL", transports)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("LC_ALL", "C");
    git
}

fn git_in(root: &std::path::Path, words: &[&str]) -> std::process::Output {
    output_quiet(&mut git_command(root, words)).expect("git starts")
}

fn git_said(ran: &std::process::Output) -> String {
    String::from_utf8_lossy(&ran.stderr).into_owned()
}

fn shallow(root: &std::path::Path) -> bool {
    let told = git_in(root, &["rev-parse", "--is-shallow-repository"]);
    assert!(told.status.success(), "{}", git_said(&told));
    match told.stdout.as_slice() {
        b"true\n" => true,
        b"false\n" => false,
        other => panic!(
            "git reads the clone as {:?}",
            String::from_utf8_lossy(other)
        ),
    }
}

fn repository(dir: &std::path::Path, messages: &[&str]) {
    std::fs::create_dir(dir).expect("the repository's directory");
    let made = |words: &[&str]| {
        let told = git_in(dir, words);
        assert!(told.status.success(), "{words:?}: {}", git_said(&told));
    };
    made(&["init", "--quiet", "--template="]);
    for message in messages {
        made(&[
            "-c",
            "user.name=cell",
            "-c",
            "user.email=cell@example.invalid",
            "commit",
            "--quiet",
            "--allow-empty",
            "-m",
            message,
        ]);
    }
}

fn cloned_at_depth_one(source: &std::path::Path, clone: &std::path::Path) {
    let url = format!("file://{}", source.display());
    let (parent, name) = (clone.parent().unwrap(), clone.file_name().unwrap());
    let words = ["clone", "--quiet", "--template=", "--depth", "1", &url];
    let mut git = git_command(parent, &words);
    git.arg(name);
    let cloned = output_quiet(&mut git).expect("git starts");
    assert!(cloned.status.success(), "{}", git_said(&cloned));
}

fn hooks(repository: &std::path::Path) -> Vec<std::ffi::OsString> {
    match std::fs::read_dir(repository.join(".git/hooks")) {
        Ok(entries) => entries.map(|entry| entry.unwrap().file_name()).collect(),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(error) => panic!("{}: {error}", repository.display()),
    }
}

#[test]
fn a_clone_of_depth_one_reads_as_shallow_and_its_source_as_whole() {
    let scratch = Scratch::new();
    let source = scratch.path().join("source");
    let clone = scratch.path().join("clone");
    repository(&source, &["one", "two"]);
    cloned_at_depth_one(&source, &clone);
    assert!(shallow(&clone));
    assert!(!shallow(&source));
    assert_eq!(hooks(&source), Vec::<std::ffi::OsString>::new());
    assert_eq!(hooks(&clone), Vec::<std::ffi::OsString>::new());
}

/// `start_read` is false only for a shallow clone at `root` that holds no commit `start`.
fn start_read(root: &std::path::Path, start: &str) -> bool {
    let held = git_in(root, &["cat-file", "-e", &format!("{start}^{{commit}}")]);
    held.status.success() || !shallow(root)
}

#[test]
fn the_overlay_case_passes_over_a_shallow_clone_that_lacks_the_start_commit_and_over_no_other() {
    let scratch = Scratch::new();
    let source = scratch.path().join("source");
    let clone = scratch.path().join("clone");
    repository(&source, &["one", "two"]);
    cloned_at_depth_one(&source, &clone);
    let commit = |name: &str| {
        let told = git_in(&source, &["rev-parse", "--verify", "--quiet", name]);
        assert!(told.status.success(), "{name}: {}", git_said(&told));
        String::from_utf8(told.stdout).unwrap().trim().to_owned()
    };
    let (first, second) = (commit("HEAD~1"), commit("HEAD"));
    let absent = "0123456789abcdef0123456789abcdef01234567";
    assert_ne!(first, second);
    assert!(!start_read(&clone, &first));
    assert!(!start_read(&clone, absent));
    assert!(start_read(&clone, &second));
    assert!(start_read(&source, &first));
    assert!(start_read(&source, absent));
    let shown = git_in(&source, &["show", &format!("{absent}:file")]);
    assert!(!shown.status.success());
}

/// `start_held` returns `Ok(true)` where `root` is the top level of a repository that holds the
/// commit `start`, and `Ok(false)` where [`start_read`] returns false for a shallow clone.
fn start_held(root: &std::path::Path, start: &str) -> Result<bool, String> {
    let shown = root.display();
    let top = git_in(root, &["rev-parse", "--show-toplevel"]);
    if !top.status.success() {
        let said = git_said(&top);
        return Err(format!("{shown}: git reads no top level: {said}"));
    }
    let named = top.stdout.strip_suffix(b"\n").unwrap_or(&top.stdout);
    let named = PathBuf::from(std::ffi::OsString::from_vec(named.to_vec()));
    let same = match (std::fs::canonicalize(&named), std::fs::canonicalize(root)) {
        (Ok(named), Ok(root)) => named == root,
        _ => false,
    };
    if !same {
        return Err(format!(
            "{shown} is not the top level of its repository, which is {}",
            named.display()
        ));
    }
    if !start_read(root, start) {
        return Ok(false);
    }
    let held = git_in(root, &["cat-file", "-e", &format!("{start}^{{commit}}")]);
    if held.status.success() {
        return Ok(true);
    }
    let said = git_said(&held);
    Err(format!(
        "the whole clone at {shown} holds no commit {start}: {said}"
    ))
}

fn told(root: &std::path::Path, words: &[&str]) -> String {
    let told = git_in(root, words);
    assert!(told.status.success(), "{words:?}: {}", git_said(&told));
    String::from_utf8(told.stdout)
        .expect("git answers in UTF-8")
        .trim_end()
        .to_owned()
}

#[test]
fn the_start_commit_is_asked_of_the_root_s_own_repository_and_a_whole_clone_holds_it() {
    let scratch = Scratch::new();
    let source = scratch.path().join("source");
    let clone = scratch.path().join("clone");
    repository(&source, &["one", "two"]);
    let first = told(&source, &["rev-parse", "HEAD~1"]);
    let second = told(&source, &["rev-parse", "HEAD"]);
    let tree = told(&source, &["rev-parse", &format!("{second}^{{tree}}")]);
    assert_eq!(start_held(&source, &first), Ok(true));
    assert_eq!(start_held(&source, &second), Ok(true));
    for (absent, why) in [
        (tree.as_str(), "a tree"),
        (&"0123456789".repeat(4), "no object"),
    ] {
        assert!(start_read(&source, absent), "{why}");
        let refused = start_held(&source, absent).expect_err(why);
        assert!(refused.contains("holds no commit"), "{why}: {refused}");
    }
    let nested = source.join("nested");
    std::fs::create_dir(&nested).expect("the nested directory");
    assert!(start_read(&nested, &first));
    let refused = start_held(&nested, &first).expect_err("a directory below the top level");
    assert!(refused.contains("is not the top level"), "{refused}");
    cloned_at_depth_one(&source, &clone);
    assert_eq!(start_held(&clone, &second), Ok(true));
    assert_eq!(start_held(&clone, &first), Ok(false));
}

#[test]
fn the_cell_s_git_reads_fetch_no_missing_object_and_follow_no_replacement() {
    let scratch = Scratch::new();
    let source = scratch.path().join("source");
    repository(&source, &[]);
    let committed = |text: &str, message: &str| {
        std::fs::write(source.join("file"), text).expect("the file");
        told(&source, &["add", "file"]);
        let identity = [
            "-c",
            "user.name=cell",
            "-c",
            "user.email=cell@example.invalid",
        ];
        let commit = ["commit", "--quiet", "-m", message];
        told(&source, &[&identity[..], &commit[..]].concat());
        told(&source, &["rev-parse", "HEAD"])
    };
    let first = committed("held by the source\n", "the commit that holds the file");
    let blob = told(&source, &["rev-parse", &format!("{first}:file")]);
    let second = committed(
        "held by the second commit\n",
        "the commit that replaces the first",
    );
    told(&source, &["config", "uploadpack.allowFilter", "true"]);
    told(
        &source,
        &["config", "uploadpack.allowAnySHA1InWant", "true"],
    );
    let url = format!("file://{}", source.display());
    let partial = ["clone", "--quiet", "--no-checkout", "--filter=blob:none"];
    told(scratch.path(), &[&partial[..], &[&url, "clone"]].concat());
    let clone = scratch.path().join("clone");
    let missing = git_in(&clone, &["cat-file", "-e", &blob]);
    assert!(
        !missing.status.success(),
        "the read fetched the blob from the clone's promisor remote"
    );
    let mut older = git_command(&clone, &["cat-file", "-e", &blob]);
    older.env_remove("GIT_NO_LAZY_FETCH");
    let missing = output_quiet(&mut older).expect("git starts");
    assert!(
        !missing.status.success(),
        "a read with no GIT_NO_LAZY_FETCH fetched the blob over the file transport"
    );
    let mut fetching = git_command(&clone, &["cat-file", "-e", &blob]);
    fetching
        .env_remove("GIT_NO_LAZY_FETCH")
        .env("GIT_ALLOW_PROTOCOL", "file");
    let fetched = output_quiet(&mut fetching).expect("git starts");
    assert!(
        fetched.status.success(),
        "a read with neither fetch guard fetches the blob: {}",
        git_said(&fetched)
    );
    assert!(git_in(&source, &["cat-file", "-e", &blob]).status.success());
    let parent = |commit: &str| told(&source, &["rev-parse", &format!("{commit}^{{tree}}")]);
    let (own, other) = (parent(&first), parent(&second));
    assert_ne!(own, other, "the two commits hold one tree");
    told(&source, &["replace", &first, &second]);
    told(&source, &["config", "core.useReplaceRefs", "true"]);
    assert_eq!(parent(&first), own, "the read followed the replacement");
    let replaced = format!("{first}^{{tree}}");
    let words = ["-c", "core.useReplaceRefs=true", "rev-parse", &replaced];
    let mut unguarded = git_command(&source, &words);
    unguarded.env_remove("GIT_NO_REPLACE_OBJECTS");
    let unguarded = output_quiet(&mut unguarded).expect("git starts");
    assert!(unguarded.status.success(), "{}", git_said(&unguarded));
    assert_eq!(
        String::from_utf8_lossy(&unguarded.stdout).trim_end(),
        other,
        "a read with neither guard follows the replacement"
    );
    let command = git_command(&source, &["status"]);
    let words: Vec<&std::ffi::OsStr> = command.get_args().collect();
    let mut safe = std::ffi::OsString::from("safe.directory=");
    safe.push(std::fs::canonicalize(&source).unwrap());
    assert_eq!(
        words,
        [
            os("-c"),
            safe.as_os_str(),
            os("-c"),
            os("core.useReplaceRefs=false"),
            os("-C"),
            source.as_os_str(),
            os("status"),
        ]
    );
    let set = |command: &std::process::Command, name: &str| {
        let set = command.get_envs().find(|(key, _)| *key == os(name));
        set.and_then(|(_, value)| value.map(std::ffi::OsStr::to_owned))
    };
    for name in ["GIT_NO_LAZY_FETCH", "GIT_NO_REPLACE_OBJECTS"] {
        assert_eq!(set(&command, name).as_deref(), Some(os("1")), "{name}");
    }
    assert_eq!(set(&command, "GIT_ALLOW_PROTOCOL").as_deref(), Some(os("")));
    let cloning = git_command(&source, &["clone", "--quiet", &url, "again"]);
    assert_eq!(
        set(&cloning, "GIT_ALLOW_PROTOCOL").as_deref(),
        Some(os("file"))
    );
}

const SCRUBBED: &str = "storage::device::spdk::hardware_tests::cell::binding_tests::the_overlay_case_s_git_reads_its_own_repository_under_git_variables_that_name_another";

#[test]
fn the_overlay_case_s_git_reads_its_own_repository_under_git_variables_that_name_another() {
    if !crate::exact_child::is_child(SCRUBBED) {
        let scratch = Scratch::new();
        let other = scratch.path().join("other");
        repository(&other, &["other"]);
        let git_dir = other.join(".git");
        let env = [
            ("GIT_DIR", git_dir.as_os_str()),
            ("GIT_WORK_TREE", other.as_os_str()),
            ("GIT_INDEX_FILE", os("/nonexistent/index")),
            ("GIT_CONFIG_COUNT", os("1")),
            ("GIT_CONFIG_KEY_0", os("core.bare")),
            ("GIT_CONFIG_VALUE_0", os("true")),
        ];
        super::tools_tests::told_by_a_child_this_process_reaps(SCRUBBED, &env);
        return;
    }
    crate::exact_child::report(&crate::exact_child::entered(SCRUBBED));
    let named = std::env::var_os("GIT_DIR").expect("premise: the child holds GIT_DIR");
    let other = std::path::Path::new(&named).parent().unwrap().to_path_buf();
    let scratch = Scratch::new();
    let own = scratch.path().join("own");
    repository(&own, &["own"]);
    let read = |root: &std::path::Path, words: &[&str]| {
        let told = git_in(root, words);
        assert!(told.status.success(), "{words:?}: {}", git_said(&told));
        String::from_utf8(told.stdout)
            .unwrap()
            .trim_end()
            .to_owned()
    };
    let top = std::fs::canonicalize(&own).unwrap();
    assert_eq!(
        read(&own, &["rev-parse", "--show-toplevel"]),
        top.to_str().unwrap()
    );
    assert_eq!(read(&own, &["rev-parse", "--is-bare-repository"]), "false");
    assert_eq!(read(&own, &["log", "-1", "--format=%s"]), "own");
    assert_eq!(read(&other, &["log", "-1", "--format=%s"]), "other");
    assert_eq!(read(&other, &["rev-list", "--count", "HEAD"]), "1");
}

#[test]
fn the_overlay_case_s_git_reads_a_repository_that_git_takes_for_another_user_s() {
    let scratch = Scratch::new();
    let own = scratch.path().join("own");
    let elsewhere = scratch.path().join("elsewhere");
    repository(&own, &["own"]);
    std::fs::create_dir(&elsewhere).unwrap();
    let ran = |root: &std::path::Path, words: &[&str]| {
        let mut git = git_command(root, words);
        git.env("GIT_TEST_ASSUME_DIFFERENT_OWNER", "1");
        output_quiet(&mut git).expect("git starts")
    };
    let words = ["rev-parse", "--is-shallow-repository"];
    let read = ran(&own, &words);
    assert!(read.status.success(), "{}", git_said(&read));
    assert_eq!(read.stdout, b"false\n");
    let reached = ["-C", own.to_str().unwrap(), words[0], words[1]];
    let refused = ran(&elsewhere, &reached);
    assert!(!refused.status.success(), "{refused:?}");
    let said = git_said(&refused);
    assert!(said.contains("dubious ownership"), "{said}");
    let plain = git_in(&elsewhere, &reached);
    assert!(plain.status.success(), "{}", git_said(&plain));
}

fn recipe_start() -> &'static str {
    let recipe = include_str!("start-commit-recipe.md");
    (recipe.lines())
        .find_map(|line| line.strip_prefix("start="))
        .expect("the recipe names its start")
}

fn start_files() -> Option<impl Fn(&str) -> String> {
    let start = recipe_start();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    match start_held(&root, start) {
        Ok(true) => {}
        Ok(false) => {
            eprintln!("the shallow clone holds no start commit {start}");
            return None;
        }
        Err(refused) => panic!("{refused}"),
    }
    Some(move |path: &str| {
        let shown = git_in(
            &root,
            &["show", &format!("{start}:crates/kestrike/src/{path}")],
        );
        assert!(
            shown.status.success(),
            "{path} at {start}: {}",
            git_said(&shown)
        );
        String::from_utf8(shown.stdout).expect("the start's file is UTF-8")
    })
}

/// The case returns early in a shallow clone that holds no commit `start`. In every other clone
/// the case attempts to read the start commit's files.
#[test]
fn the_overlaid_pins_are_the_start_files_with_the_patches_and_the_cell_line() {
    let Some(blob) = start_files() else {
        return;
    };
    let cycle = "storage/volume/warm_cycle_tests.rs";
    let cycle_file = patched(
        &blob(cycle),
        include_str!("warmed.patch"),
        &format!("crates/kestrike/src/{cycle}"),
    );
    let warm = "storage/volume/warm.rs";
    let warm_file = patched(
        &blob(warm),
        include_str!("tick.patch"),
        &format!("crates/kestrike/src/{warm}"),
    );
    let parent = blob("storage/device/spdk/hardware_tests.rs");
    assert_eq!(parent.matches("\nmod warm_cycle;\n").count(), 1);
    let parent_file = parent.replace("\nmod warm_cycle;\n", "\nmod cell;\nmod warm_cycle;\n");
    let waited = |file: &str| {
        patched(
            &blob(file),
            include_str!("wait.patch"),
            &format!("crates/kestrike/src/{file}"),
        )
    };
    let (helpers_file, volume_file) = (
        waited("storage/volume/helpers.rs"),
        waited("storage/volume/mod.rs"),
    );
    for (file, text) in [
        ("$volume/warm_cycle_tests.rs", &cycle_file),
        ("$volume/warm.rs", &warm_file),
        ("$volume/helpers.rs", &helpers_file),
        ("$volume/mod.rs", &volume_file),
        ("$parent", &parent_file),
    ] {
        assert_eq!(sha256_of(text.as_bytes()), digest_stated(file), "{file}");
    }
}

/// `wait.patch` opens the start commit's wait of its recovery helpers to the crate and changes no other thing: in `storage/volume/helpers.rs` it takes one line out and puts in the same line with `pub(crate)` in the place of `pub(super)`, and in `storage/volume/mod.rs` it adds the re-exporting line with its `cfg` attribute. Each added line stands in this tree's file of the same name, the two of `mod.rs` as one run, so the name the start tree gets is the one this tree's `polled` clears.
#[test]
fn the_patch_of_the_wait_changes_one_visibility_and_adds_this_tree_s_re_export() {
    let patch = include_str!("wait.patch");
    assert_eq!(
        sha256_of(patch.as_bytes()),
        digest_stated("$cell/wait.patch")
    );
    let files = patch_files(patch).expect("the patch reads");
    let named: Vec<&str> = files.iter().map(|(file, _)| *file).collect();
    let (helpers, volume) = (
        "crates/kestrike/src/storage/volume/helpers.rs",
        "crates/kestrike/src/storage/volume/mod.rs",
    );
    assert_eq!(named, [helpers, volume]);
    let changed = |at: usize, sign: char| -> Vec<&str> {
        let lines = files[at].1.iter().flat_map(|hunk| hunk.lines.iter());
        let signed = lines.filter(|(found, _)| *found == sign);
        signed.map(|(_, text)| *text).collect()
    };
    let private =
        "    pub(super) static WAIT: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };";
    let opened = private.replacen("pub(super)", "pub(crate)", 1);
    assert_eq!(changed(0, '-'), [private]);
    assert_eq!(changed(0, '+'), [opened.as_str()]);
    let held = include_str!("../../../../volume/helpers.rs");
    assert_eq!(held.matches(&format!("\n{opened}\n")).count(), 1);
    assert_eq!(changed(1, '-'), [""; 0]);
    let added = changed(1, '+');
    assert_eq!(added.len(), 2, "{added:?}");
    assert!(added[0].starts_with("#[cfg("), "{added:?}");
    assert_eq!(added[1], "pub(crate) use helpers::WAIT as WAIT_RECOVERY;");
    let run = format!("\n{}\n{}\n", added[0], added[1]);
    let held = include_str!("../../../../volume/mod.rs");
    assert_eq!(held.matches(&run).count(), 1);
}

#[test]
fn the_planned_record_states_each_member_of_the_start_commit_s_store_fixture() {
    let Some(blob) = start_files() else {
        return;
    };
    let fixture = blob("storage/store_tests.rs");
    let planned = super::binding::planned_record();
    let (spare, spare_host) = planned.spare.expect("a spare");
    let named = [
        format!("pub(crate) const OWNER: u64 = {};\n", planned.owner.get()),
        format!("pub(crate) const SPARE: u64 = {};\n", spare_host.get()),
        format!(
            "pub(crate) fn shard() -> Shard {{\n    Shard::new({}).unwrap()\n}}\n",
            planned.shard.get()
        ),
    ];
    for stated in &named {
        assert_eq!(fixture.matches(stated.as_str()).count(), 1, "{stated}");
    }
    let opening = "pub(crate) fn record() -> ShardRecord {\n    ShardRecord {\n";
    assert_eq!(fixture.matches(opening).count(), 1);
    let body = &fixture[fixture.find(opening).expect("the fixture") + opening.len()..];
    let body = &body[..body.find("    }\n}\n").expect("the fixture's end")];
    let members: Vec<&str> = body
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    let stated = [
        "shard: shard(),".to_owned(),
        format!(
            "generation: ShardGeneration::new({}).unwrap(),",
            planned.generation.get()
        ),
        format!(
            "active: VolumeId::new({:?}).unwrap(),",
            planned.active.as_str()
        ),
        "owner: Host::new(OWNER).unwrap(),".to_owned(),
        format!("attempts: {},", planned.attempts),
        format!(
            "spare: Some((VolumeId::new({:?}).unwrap(), Host::new(SPARE).unwrap())),",
            spare.as_str()
        ),
        format!("checkpoint: {:?},", planned.checkpoint),
        format!("cut: {},", planned.cut),
        format!("pages: NonZeroU16::new({}).unwrap(),", planned.pages),
        format!("page_cap: NonZeroU32::new({}).unwrap(),", planned.page_cap),
        "namespace: crate::storage::store::sim::NAMESPACE,".to_owned(),
        "ancestry: Default::default(),".to_owned(),
        format!("standby: {:?},", planned.standby),
    ];
    assert_eq!(members, stated);
    assert_eq!(planned.namespace, crate::storage::store::sim::NAMESPACE);
    assert_eq!(planned.ancestry, Default::default());
    let head_form = include_str!("binding.rs") != include_str!("binding_start.rs");
    let shown = format!("{planned:?}");
    let later = "standby: None, reach: Shared, label: None, binding: None }";
    assert_eq!(shown.ends_with(later), head_form, "{shown}");
    assert_eq!(shown.ends_with("standby: None }"), !head_form, "{shown}");
}

#[test]
fn the_planned_record_and_session_are_the_store_and_recovery_fixtures() {
    assert_eq!(
        super::binding::planned_record(),
        crate::storage::store_tests::record()
    );
    for (generation, attempts) in [(1, 0), (3, 0), (3, 64), (7, 5)] {
        assert_eq!(
            super::binding::session_at(generation, attempts),
            crate::storage::recovery::session_at(generation, attempts),
            "{generation} {attempts}"
        );
    }
}

/// `one_hunk` requires one hunk whose changes follow `#[cfg(test)]` and end with one blank context line. The added lines must form one contiguous block in `file`, directly behind a `#[cfg(test)]` line and ahead of a blank line. Any removed line found in `file` causes `one_hunk` to return `Err`.
fn one_hunk(patch: &str, file: &str) -> Result<(), String> {
    let lines: Vec<&str> = patch.lines().collect();
    let heads: Vec<usize> = (0..lines.len())
        .filter(|&at| lines[at].starts_with("@@ "))
        .collect();
    let [head] = heads.as_slice() else {
        return Err(format!("{} hunks", heads.len()));
    };
    let body = &lines[head + 1..];
    let changed = |line: &&str| line.starts_with('+') || line.starts_with('-');
    let first = body.iter().position(changed).ok_or("no changed line")?;
    let last = body.iter().rposition(changed).ok_or("no changed line")?;
    if first == 0 || body[first - 1] != " #[cfg(test)]" {
        return Err("the changed lines do not follow #[cfg(test)]".to_owned());
    }
    if body[last + 1..] != [" "] || !body[first..=last].iter().all(changed) {
        return Err("the hunk does not end ahead of the next item".to_owned());
    }
    let side = |sign: char| -> Vec<&str> {
        (body[first..=last].iter())
            .filter_map(|line| line.strip_prefix(sign))
            .collect()
    };
    let (added, removed) = (side('+'), side('-'));
    if added.is_empty() {
        return Err("the hunk adds no line".to_owned());
    }
    let file: Vec<&str> = file.lines().collect();
    let runs = (file.windows(added.len())).filter(|run| *run == added.as_slice());
    if runs.count() != 1 {
        return Err("the added lines are not one run of the file".to_owned());
    }
    let guarded = [&["#[cfg(test)]"][..], added.as_slice()].concat();
    if !file.windows(guarded.len()).any(|run| run == guarded) {
        return Err("the added lines do not follow #[cfg(test)] in the file".to_owned());
    }
    let trailed = [added.as_slice(), &[""][..]].concat();
    if !file.windows(trailed.len()).any(|run| run == trailed) {
        return Err("the added lines do not end ahead of a blank line in the file".to_owned());
    }
    match removed.iter().find(|line| file.contains(line)) {
        Some(line) => Err(format!("{line:?} stands in the file")),
        None => Ok(()),
    }
}

/// The test requires `tick.patch` to satisfy `one_hunk` against `storage/volume/warm.rs`.
#[test]
fn the_patch_of_the_tick_holds_one_hunk_under_cfg_test_of_this_tree_s_file() {
    let patch = include_str!("tick.patch");
    let file = include_str!("../../../../volume/warm.rs");
    assert_eq!(one_hunk(patch, file), Ok(()));
    assert_eq!(
        sha256_of(patch.as_bytes()),
        digest_stated("$cell/tick.patch")
    );
    let removed = "pub(super) const INSTALL_RUN: usize = 16;";
    assert_eq!(patch.matches(&format!("\n-{removed}\n")).count(), 1);
    let changed = patch.replacen("b\"shipped\" => 1 << 20,", "b\"shipped\" => 1 << 19,", 1);
    assert_ne!(changed, patch);
    let refusal = "the added lines are not one run of the file";
    assert_eq!(one_hunk(&changed, file), Err(refusal.to_owned()));
    let added: Vec<&str> = (patch.lines())
        .filter(|line| !line.starts_with("+++"))
        .filter_map(|line| line.strip_prefix('+'))
        .collect();
    let run = added.join("\n");
    let twice = format!("{file}\n{run}\n");
    assert_eq!(twice.matches(&run).count(), 2);
    assert_eq!(one_hunk(patch, &twice), Err(refusal.to_owned()));
    let restored = file.replacen("#[cfg(test)]\n", &format!("#[cfg(test)]\n{removed}\n"), 1);
    assert_ne!(restored, file);
    let refusal = format!("{removed:?} stands in the file");
    assert_eq!(one_hunk(patch, &restored), Err(refusal));
    let trailed = file.replacen(&format!("{run}\n\n"), &format!("{run}\n"), 1);
    assert_ne!(trailed, file);
    let refusal = "the added lines do not end ahead of a blank line in the file";
    assert_eq!(one_hunk(patch, &trailed), Err(refusal.to_owned()));
    let opened = "#[cfg(test)]\npub(super) const INSTALL_RUN: usize = match";
    let unguarded = file.replacen(opened, &opened.replacen('\n', "\n#[cfg(any())]\n", 1), 1);
    assert_ne!(unguarded, file);
    let refusal = "the added lines do not follow #[cfg(test)] in the file";
    assert_eq!(one_hunk(patch, &unguarded), Err(refusal.to_owned()));
    let kept = |line: &&str| !line.starts_with('+');
    let removing: Vec<&str> = patch.lines().filter(kept).collect();
    let refusal = "the hunk adds no line";
    assert_eq!(
        one_hunk(&removing.join("\n"), file),
        Err(refusal.to_owned())
    );
}

fn test_tick() -> &'static str {
    let patch = include_str!("tick.patch");
    let removed = "\n-pub(super) const INSTALL_RUN: usize = ";
    let from = patch.find(removed).expect("the removed line") + removed.len();
    &patch[from..from + patch[from..].find(";\n").expect("the removed line's end")]
}

/// `selects` compares five source lines exactly, including indentation. The test definition must select `unset` for an unset variable, select the non-test `INSTALL_RUN` value for the accepted setting, and name the variable and setting in the fallback `panic!`.
fn selects(warm: &str, unset: &str) -> Result<(), String> {
    let after = |from: &str, to: &str| -> Result<&str, String> {
        let at = warm.find(from).ok_or(format!("no {from:?}"))? + from.len();
        let end = warm[at..].find(to).ok_or(format!("no {to:?}"))?;
        Ok(&warm[at..at + end])
    };
    let shipped = after(
        "#[cfg(not(test))]\npub(super) const INSTALL_RUN: usize = ",
        ";\n",
    )?;
    let seam = "#[cfg(test)]\npub(super) const INSTALL_RUN: usize = match option_env!(\"";
    let variable = after(seam, "\") {\n")?;
    let value = after(
        "    Some(value) => match value.as_bytes() {\n        b\"",
        "\" => ",
    )?;
    let body = after(&format!("{seam}{variable}\") {{\n"), "\n};\n")?;
    let code = |line: &&str| !line.trim_start().starts_with("//");
    let arms: Vec<&str> = body.lines().filter(code).collect();
    let expected = [
        format!("    None => {unset},"),
        "    Some(value) => match value.as_bytes() {".to_owned(),
        format!("        b\"{value}\" => {shipped},"),
        format!("        _ => panic!(\"{variable} takes one value, {value}\"),"),
        "    },".to_owned(),
    ];
    if arms == expected {
        Ok(())
    } else {
        Err(format!("the seam's arms read {arms:#?}"))
    }
}

#[test]
fn the_seam_keeps_the_test_tick_unset_selects_the_shipped_definition_s_value_and_refuses_any_other()
{
    let warm = include_str!("../../../../volume/warm.rs");
    assert_eq!(selects(warm, test_tick()), Ok(()));
    for (arm, planted) in [
        ("    None => 16,\n", "    None => 17,\n"),
        ("b\"shipped\" => 1 << 20,\n", "b\"shipped\" => 1 << 19,\n"),
        (
            "        _ => panic!(\"KESTRIKE_MEASURE_INSTALL_RUN takes one value, shipped\"),\n",
            "        _ => 16,\n",
        ),
    ] {
        let changed = warm.replacen(arm, planted, 1);
        assert_ne!(changed, warm, "{arm}");
        let refused = selects(&changed, test_tick()).unwrap_err();
        assert!(refused.starts_with("the seam's arms read"), "{refused}");
    }
}

fn tick_uses(warm: &str) -> Vec<String> {
    let (mut code, mut rest) = (String::new(), warm);
    while let Some(open) = rest.find("/*") {
        code.push_str(&rest[..open]);
        let close = rest[open..]
            .find("*/")
            .map_or(rest.len(), |at| open + at + 2);
        rest = &rest[close..];
    }
    code.push_str(rest);
    let live = |line: &&str| !line.trim_start().starts_with("//");
    let named = |line: &&str| line.contains("INSTALL_RUN");
    (code.lines().filter(live).filter(named))
        .map(|line| line.trim_start().to_owned())
        .collect()
}

#[test]
fn the_warm_load_names_the_install_tick_in_its_two_definitions_and_its_six_uses_alone() {
    let warm = include_str!("../../../../volume/warm.rs");
    // The lines of each tree's own file, by the form the case is built in: this head's nine, and the six of them that the start tree's file holds, which names the tick in no `ORDER_RUN` and in neither closure `run`.
    let head = [
        "pub(super) const INSTALL_RUN: usize = 1 << 20;",
        "pub(super) const INSTALL_RUN: usize = match option_env!(\"KESTRIKE_MEASURE_INSTALL_RUN\") {",
        "_ => panic!(\"KESTRIKE_MEASURE_INSTALL_RUN takes one value, shipped\"),",
        "pub(super) const ORDER_RUN: usize = match INSTALL_RUN {",
        "let run = |at: usize| (entries - at).min(INSTALL_RUN);",
        "let mut left = INSTALL_RUN;",
        "let run = (extents(lane) - marks.marked).min(INSTALL_RUN);",
        ".map(|runs| pending(runs).min(INSTALL_RUN) as u64)",
        "(destination, &pairs[at..pairs.len().min(at + INSTALL_RUN)])",
    ];
    let start = [
        "pub(super) const INSTALL_RUN: usize = 1 << 20;",
        "pub(super) const INSTALL_RUN: usize = match option_env!(\"KESTRIKE_MEASURE_INSTALL_RUN\") {",
        "_ => panic!(\"KESTRIKE_MEASURE_INSTALL_RUN takes one value, shipped\"),",
        "let mut left = INSTALL_RUN;",
        ".map(|runs| pending(runs).min(INSTALL_RUN) as u64)",
        "(destination, &pairs[at..pairs.len().min(at + INSTALL_RUN)])",
    ];
    let named: &[&str] = match include_str!("binding.rs") != include_str!("binding_start.rs") {
        true => &head,
        false => &start,
    };
    assert_eq!(tick_uses(warm), named);
    let literal = warm.replacen("let mut left = INSTALL_RUN;", "let mut left = 16;", 1);
    assert_eq!(tick_uses(&literal).len(), named.len() - 1);
    for struck in [
        "/* let mut left = INSTALL_RUN; */ let mut left = 16;",
        "/*\n    let mut left = INSTALL_RUN;\n    */\n    let mut left = 16;",
    ] {
        let commented = warm.replacen("let mut left = INSTALL_RUN;", struck, 1);
        assert_eq!(tick_uses(&commented).len(), named.len() - 1, "{struck}");
    }
    let fourth = format!("{warm}const SECOND: usize = INSTALL_RUN;\n");
    assert_eq!(tick_uses(&fourth).len(), named.len() + 1);
}

const VARIABLE: &str = "KESTRIKE_MEASURE_INSTALL_RUN";

macro_rules! trees {
    () => {
        "a6887b8829ef52ac6262eb9e3ec8a1675a2bddf3-0a1b2c3d4e5f60718293a4b5c6d7e8f901a2b3c4"
    };
}
const TREES: &str = trees!();
const MEASURE: &str = concat!("measure-", trees!());
const BINDER: &str = concat!("bind-", trees!());
const PAIR: &str = concat!("pair-", trees!(), ".sha256");
const COUNT: &str = concat!("measure-", trees!(), ".units");
const CHECKED_FILE: &str = concat!("measure-", trees!(), ".symbols");
const FOUND: &str = "install_run found ";
macro_rules! tool {
    ($words:literal) => {
        concat!(
            "env -u CARGO_RESOLVER_LOCKFILE_PATH bash \"$root/scripts/tool.sh\" kind-receipt ",
            $words
        )
    };
}
const FILTERS: [&str; 6] = [
    "compared=\"$(LC_ALL=C command grep -v -x -F 'unit-test-attribute v0.1.0 (proc-macro) (crates/unit-test-attribute)' <<<\"$listed\" \\",
    "  | LC_ALL=C command grep -v -x -F 'kept-threads v0.1.0 (crates/kept-threads) child' \\",
    "  | LC_ALL=C command grep -v -x -F 'litrs v1.1.0' \\",
    "  | LC_ALL=C command grep -v -x -F 'proc-macro2 v1.0.107 default,proc-macro,span-locations' \\",
    "  | LC_ALL=C command grep -v -x -F 'quote v1.0.47 proc-macro' \\",
    "  | LC_ALL=C command grep -v -x -F 'syn v2.0.119 clone-impls,default,derive,full,parsing,printing,proc-macro,visit')\"",
];
macro_rules! listed {
    () => {
        r#"test -n "$compared" || { echo "no listing of this tree was taken" >&2; false; }"#
    };
}
macro_rules! compare {
    () => {
        tool!(r#"listing "$kind" | cmp - /dev/fd/3 3<<<"$compared""#)
    };
}
const LISTED: &str = listed!();
const LISTED_IN: &str = concat!("  ", listed!());
const COMPARE: &str = compare!();
const COMPARE_IN: &str = concat!("  ", compare!());
const COPIED_IN: &str = concat!("  (set -C; ", tool!(r#"lock "$kind" > Cargo.lock)"#));
const TREE_LISTED_IN: &str = r#"  compared="$(listing)""#;
const HELD_COPY: &str = tool!(r#"lock "$kind" | cmp Cargo.lock -"#);
const LOCKSUM: &str = concat!("locksum=\"$(", tool!(r#"lock "$kind" | sha256sum)""#));
const LISTSUM: &str = concat!("listsum=\"$(", tool!(r#"listing "$kind" | sha256sum)""#));
const TREESUM: &str = r#"treesum="$(sha256sum Cargo.lock)""#;
const DIGESTED: &str = r#"test "${#locksum}:${#treesum}:${#listsum}" = 67:76:67 || { printf 'no digest was taken of a kept file of %s or of Cargo.lock\n' "$kind" >&2; false; }"#;
const SUMS: &str = r#"sums="${locksum%% *}  $kind/start-form.lock"$'\n'"$treesum"$'\n'"${listsum%% *}  $kind/closure.txt""#;
const DIGESTS: [&str; 5] = [LOCKSUM, LISTSUM, TREESUM, DIGESTED, SUMS];
const SAME_LOCK: &str = r#"test "${locksum%% *}" = "${treesum%% *}" || { printf 'Cargo.lock holds other bytes than the kept lock of %s behind its compare\n' "$kind" >&2; false; }"#;
const CONTINUED: &str = "  --message-format=json-render-diagnostics | bound)\"";
const DEPENDS: [&str; 2] = [
    "depends unit-test-attribute ''",
    "depends kept-threads 'libc v0.2.191,loom v0.7.2'",
];
const IGNORED: &str = "trap '' HUP INT QUIT TERM USR1 USR2 ALRM VTALRM PROF XCPU XFSZ PIPE";
const UNIGNORED: &str = "trap - HUP INT QUIT TERM USR1 USR2 ALRM VTALRM PROF XCPU XFSZ PIPE";
const BUILT: &str = "  cargo test --locked -p kestrike --lib --no-run 2>&1 | built)\"";
const UNITS: &str = "CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1 ";
const RUN_TAIL: &str = "  storage::device::spdk::hardware_tests::cell::";
const MEASURED_TAIL: &str = "  2>&1 | units)\"";
const CLEARED: [&str; 8] = [
    "set -- IFS name exported names start head cell measure volume parent overlay probe root tree kind seeded closure sown noted \\",
    "  listed whole lane held release program measured copy kept pair staged paired earlier summed counted made mated aside filed tallied \\",
    "  digest binder second sums locksum listsum treesum compared counts mask CARGO_TARGET_DIR CARGO_BUILD_BUILD_DIR CARGO_RESOLVER_LOCKFILE_PATH CARGO_TERM_COLOR \\",
    "  CARGO_TERM_QUIET CARGO_TERM_VERBOSE LC_ALL",
    "unset -n \"$@\" GIT_NO_REPLACE_OBJECTS KESTRIKE_MEASURE_INSTALL_RUN CARGO_PROFILE_DEV_OPT_LEVEL \\",
    "  CARGO_PROFILE_DEV_DEBUG CARGO_PROFILE_RELEASE_CODEGEN_UNITS ROOT",
    r#"unset -v "$@""#,
    DECLARED,
];
const DECLARED: &str = r#"test -z "$(declare -p "$@" 2>/dev/null)" || { echo "a calling scope declares a name this block sets" >&2; false; }"#;
const REPLACING: &str = r#"test -z "$(declare -p GIT_NO_REPLACE_OBJECTS 2>/dev/null)" || { echo "a calling scope declares GIT_NO_REPLACE_OBJECTS" >&2; false; }"#;
const AMBIENT: &str = "for name in RUSTFLAGS CARGO_ENCODED_RUSTFLAGS CARGO_BUILD_RUSTFLAGS; do";
const NAMES: &str = r#"exported="$(compgen -e)" || { echo "the environment's names cannot be listed" >&2; false; }"#;
const EXCEPTED: &str = "    CARGO_PROFILE_DEV_OPT_LEVEL | CARGO_PROFILE_DEV_DEBUG";
const PATTERNS: &str = "    CARGO_PROFILE_* | CARGO_TARGET_*_RUSTFLAGS | CARGO_TARGET_*_LINKER | CARGO_TARGET_*_RUNNER | CARGO_INCREMENTAL | CARGO_BUILD_INCREMENTAL | CARGO_BUILD_TARGET)";
const REFUSED: &str = r#"      printf 'the environment sets %s\n' "$name" >&2; false ;;"#;
const SCANNED: &str = r#"done <<<"$exported""#;
const COUNTED: &str = r#"printf '%s  codegen-units=1\n' "${digest%% *}" >&5"#;
const PRINTED: &str = concat!(
    "printf 'trees %s\\n%s  %s\\n%s  %s\\n%s  codegen-units=1\\n' \"${copy##*/measure-}\" \"${digest%% *}\" \"${copy##*/}\" \\",
    "\n",
    r#"  "${second%% *}" "${kept##*/}" "${counts%% *}""#,
);
const COUNTS: &str = concat!(
    "cmp -s -- /dev/fd/5 - <<<\"${counts%% *}  codegen-units=1\" \\",
    "\n",
    r#"  || { printf '%s does not hold the digest of %s and the count 1\n' "$copy.units" "$copy" >&2; false; }"#,
);
const PROBED: &str = concat!(
    "counts=\"$(sha256sum < /dev/fd/7)\" && test \"$counts\" = \"$digest\" \\",
    "\n",
    r#"  || { printf '%s does not hold the bytes of the probed file\n' "$copy" >&2; false; }"#,
);
const INSTALLED: [&str; 2] = [
    r#"owned "$copy" "$made" && owned "$kept" "$mated" && owned "$pair" "$filed" && owned "$copy.units" "$tallied" \"#,
    r#"  || { printf '%s, %s, %s or %s does not hold the file this block staged for it\n' "$copy" "$kept" "$pair" "$copy.units" >&2; false; }"#,
];
const BOUND: &str = r#"test "$(sha256sum < /dev/fd/8)" = "$second" || { printf '%s does not hold the bytes of the copied binder\n' "$kept" >&2; false; }"#;
const PINNED: &str = r#"test ! -e "$copy" || { exec 4< "$copy"; test -f /dev/fd/4; aside="$(stat -L -c %d:%i /dev/fd/4)"; }"#;
const KEEP: &str = r#"test -z "$aside" || { earlier="$(mktemp -u "$kind/measure.XXXXXX")"; ln -T "$copy" "$earlier"; owned "$earlier" "$aside" || { printf '%s does not hold the earlier copy of %s\n' "$earlier" "$copy" >&2; earlier= aside=; false; }; }"#;
const REFUSE: &str = r#"test ! -e "$copy" && test ! -L "$copy" || { printf '%s stands, and this block publishes no copy over it\n' "$copy" >&2; false; }"#;
const RENAMED: &str = r#"renamed=0; env -u CARGO_RESOLVER_LOCKFILE_PATH timeout -k 5 300 bash "$root/scripts/tool.sh" rename-noreplace "$staged" "$copy" || renamed=$?"#;
const CLEARED_LATER: &str =
    "  CARGO_TERM_QUIET CARGO_TERM_VERBOSE LC_ALL symbols vetted sealed placed renamed left";
const CLEANED: &str = "cargo clean --locked --release -p kestrike";
const MEASURED_LATER: [&str; 2] = [
    "measured=\"$({ cargo build -v --locked --release -p kestrike --features measure --bin kestrike-measure \\",
    "  --message-format=json-render-diagnostics 2>&1 1>&3 | units >&2; } 3>&1 | emitted)\"",
];
const CHECKED: [&str; 3] = [
    r#"symbols="$(env -u CARGO_RESOLVER_LOCKFILE_PATH timeout -k 5 300 bash "$root/scripts/tool.sh" measure-symbols /dev/fd/7)" \"#,
    r#"  || { printf '%s\n' "$symbols" >&2; false; }"#,
    r#"test "$symbols" = "${digest%% *}  passed" || { printf 'measure-symbols read %s\n' "$symbols" >&2; false; }"#,
];
const STAGED_NAMES: &str =
    "staged= paired= earlier= summed= counted= made= mated= aside= filed= tallied=";
const STAGED_LATER: &str =
    "staged= paired= summed= counted= vetted= made= mated= filed= tallied= sealed= placed=";
const SYMBOLS: &str = concat!(
    "cmp -s -- /dev/fd/4 - <<<\"${counts%% *}  passed\" \\",
    "\n",
    r#"  || { printf '%s does not hold the digest of %s and the verdict passed\n' "$copy.symbols" "$copy" >&2; false; }"#,
);
const INSTALLED_LATER: &str = concat!(
    r#"owned "$copy" "$made" && owned "$kept" "$mated" && owned "$pair" "$filed" && owned "$copy.units" "$tallied" && owned "$copy.symbols" "$sealed" \"#,
    "\n",
    r#"  || { printf '%s, %s, %s, %s or %s does not hold the file this block staged for it\n' "$copy" "$kept" "$pair" "$copy.units" "$copy.symbols" >&2; false; }"#,
);
const PRINTED_LATER: &str = concat!(
    "printf 'trees %s\\n%s  %s\\n%s  %s\\n%s  codegen-units=1\\n%s  passed\\n' \"${copy##*/measure-}\" \"${digest%% *}\" \"${copy##*/}\" \\",
    "\n",
    r#"  "${second%% *}" "${kept##*/}" "${counts%% *}" "${counts%% *}""#,
);
const PAIRED: [&str; 2] = [
    r#"cmp -s -- /dev/fd/6 - <<<"${digest%% *}  ${copy##*/}"$'\n'"${second%% *}  ${kept##*/}" \"#,
    r#"  || { printf '%s does not hold the digests of %s and %s\n' "$pair" "$copy" "$kept" >&2; false; }"#,
];
const SOWN: &str = r#"  trap 'owned "$seeded" "$sown" || seeded=; owned "$closure" "$noted" || closure=; rm -f -- ${seeded:+"$seeded"} ${closure:+"$closure"}' EXIT"#;
const UNSEEDED: &str = r#"    if owned "$kind/start-form.lock" "$sown"; test "$?" = 1 && owned "$kind/closure.txt" "$noted"; then rm -f -- "$kind/closure.txt"; fi"#;
const STANDING: &str = r#"  test ! -e "$kind.seed" && test ! -L "$kind.seed" || { printf '%s stands, the receipt of an earlier seeding\n' "$kind.seed" >&2; false; }"#;
macro_rules! hold {
    () => {
        tool!("check \"$kind\"")
    };
}
const HOLD_IN: &str = concat!("  ", hold!());
const SEEDING: &str = r#"  env -u CARGO_RESOLVER_LOCKFILE_PATH bash "$root/scripts/tool.sh" kind-receipt seed "$kind" "$head" "${whole%% *}" "${listed%% *}""#;
const LAUNCHER: &str = concat!(
    "#!/bin/bash\n",
    "printf '%s\\0' \"$#\" \"$@\" \"${CARGO_RESOLVER_LOCKFILE_PATH+a lock file path}\" >> \"$0.calls\"\n",
    "if test \"$1\" = rename-noreplace; then\n",
    "  if test -e \"$0.arrives\"; then cat -- \"$0.arrives\" > \"$3\"; fi\n",
    "  if test -e \"$0.linked\"; then ln -- \"$2\" \"$3\"; fi\n",
    "  if test -e \"$0.unsupported\"; then echo \"rename-noreplace: $2 to $3: Invalid argument\" >&2; exit 2; fi\n",
    "  if test -e \"$3\" || test -L \"$3\"; then echo \"rename-noreplace: an entry stands at $3\" >&2; exit 1; fi\n",
    "  mv -T -- \"$2\" \"$3\" || exit 2\n",
    "  if test -e \"$0.replaces\"; then cat -- \"$0.replaces\" > \"$2\"; fi\n",
    "  exit 0\nfi\n",
    "if test -e \"$0.refuses\" && test \"$(cat \"$0.refuses\")\" = \"$2\"; then\n",
    "  echo \"kind-receipt: the row's refusal\" >&2\n  exit 1\nfi\n",
    "case \"$2\" in lock) cat -- \"$3/start-form.lock\" ;; listing) cat -- \"$3/closure.txt\" ;; esac\n",
);
const RESOLVING: &str = "  cargo metadata --format-version 1 > /dev/null";
const LISTING: &str = concat!(
    "CARGO_PROFILE_DEV_OPT_LEVEL=1 CARGO_PROFILE_DEV_DEBUG=line-tables-only \\\n",
    "  cargo test --locked -p kestrike --lib -- storage::device::spdk::hardware_tests::cell:: --ignored --list\n",
);

const PLACED: [&str; 14] = [
    concat!(
        "The start form uses the start commit's source with the cell harness, built at one codegen unit rather than ",
        "its own manifest's default of sixteen, and its measured executable is a release test build. The head form ",
        "also uses one unit, and its measured executable is the binary `kestrike-measure`, a release build of the ",
        "crate outside tests with the feature `measure`.",
    ),
    "Each block is one parenthesized command, which runs in a subshell: paste or run it whole, as a command of its own.",
    concat!(
        "As the condition of an `if`, or ahead of `||` or `&&`, bash ignores the `set -e` inside the parentheses and ",
        "the block runs past a refusal, and bash's manual names a command behind `!` beside them: a block is run in ",
        "none of those places.",
    ),
    concat!(
        "A checkout filter on a source file is outside what the status shows: the status compares a file through ",
        "its filters, so a tree reads clean while that file's bytes differ from its blob's.",
    ),
    concat!(
        "`units` counts a compiler line and an executable line of one fresh run of a pinned, unwrapped Cargo; it ",
        "does not prove their association by itself, and a replaced Cargo, a compiler wrapper or hidden arguments ",
        "stand outside the recipe.",
    ),
    concat!(
        "The check of the lock file's kind followed by its open by name is not free of a race; the lock ",
        "coordinates cooperating readers and publishers on one stable inode and not a writer that replaces the ",
        "name; recorded exclusive administration of the kind's directory and its parents covers it for a credited ",
        "run.",
    ),
    concat!(
        "In the run form that shell is the subshell of the block's parentheses, the child of the `bash` that the ",
        "run form starts, and it alone holds descriptor 9. A `TERM` sent to the subshell's process id interrupts the ",
        "open with the shell's message `Interrupted system call` for the staging name, and the subshell ends by that ",
        "signal without running its `EXIT` trap: each file the block staged ahead of that name stands under its ",
        "staging name in `$kind` beside the FIFO, the end closes descriptor 9 and so releases the kind's lock, the ",
        "run form's `bash` prints `Terminated` and exits with status 143, and the final names stand as they stood. ",
        "A `TERM` sent to the run form's `bash` ends that process alone, and the subshell goes on waiting at the ",
        "open with the kind's lock held.",
    ),
    concat!(
        "Ahead of its removal the trap clears each variable whose staging name, or the earlier copy's fresh ",
        "name, holds another entry than the file whose device and inode the block recorded for it, holds no entry ",
        "or cannot be read, so the trap removes no entry that another party puts at a name the block has vacated, ",
        "by a rename that took effect and then reported a failure included, or at a name whose exclusive create ",
        "was refused.",
    ),
    concat!(
        "Each read of a name that the trap makes has three outcomes: the name holds the file whose device and ",
        "inode the block recorded, it holds another entry or none, or the read failed.",
    ),
    concat!(
        "Where the read of either final name fails, the trap moves nothing and leaves both final names and the ",
        "earlier measure copy under its fresh name as they stand.",
    ),
    concat!(
        "Where the count file's rename returns one, or the pair file's rename fails ahead of its effect, the ",
        "earlier pair file stands, whose check the new copy fails unless its bytes equal the earlier copy's; where ",
        "the pair file's rename took effect and then reported a failure, this run's pair file stands under its ",
        "final name.",
    ),
    concat!(
        "An entry that another party put at either name stands, and so does a name whose read fails: a second ",
        "reader with the same `into`, whose exclusive create is refused at a name the first reader created, ",
        "removes nothing.",
    ),
    concat!(
        "A link planted at a staging name therefore takes no byte and no mode change at its target: the open ends ",
        "the block at a link to a regular file, to a directory or to no entry, and opens the target of a link to a ",
        "FIFO or a device for writing, which `fresh` then refuses ahead of every write.",
    ),
    concat!(
        "The trap reads a name and then removes it by name, two steps; a writer outside the kind's lock that ",
        "replaces the name between them loses its entry, and recorded exclusive administration of the kind's ",
        "directory and its parents covers such a writer for a credited run, as for the reader of \"Reading a pair\".",
    ),
];

fn worded(recipe: &str) -> Result<(), String> {
    let flat = recipe.split_whitespace().collect::<Vec<_>>().join(" ");
    for sentence in PLACED {
        let count = flat.matches(sentence).count();
        if count != 1 {
            return Err(format!("the recipe holds {count} times: {sentence}"));
        }
    }
    Ok(())
}

fn fenced() -> [&'static str; 3] {
    let recipe = include_str!("start-commit-recipe.md");
    let blocks: Vec<&str> = (recipe.split("\n```bash\n").skip(1))
        .map(|rest| rest.split_once("\n```\n").expect("a block's end").0)
        .collect();
    blocks.try_into().expect("three command blocks")
}

fn blocks() -> [&'static str; 2] {
    let [first, later, _] = fenced();
    [first, later]
}

fn reader() -> &'static str {
    fenced()[2]
}

fn defined<'a>(block: &'a str, name: &str) -> Result<&'a str, String> {
    let open = format!("\n{name}() {{\n");
    let count = block.matches(&open).count();
    if count != 1 {
        return Err(format!("the block holds {count} opening lines of {name}"));
    }
    if let Some(refusal) = redefined(block) {
        return Err(refusal);
    }
    let from = block.find(&open).expect("one opening line") + 1;
    let end = block[from..].find("\n}\n");
    let end = end.ok_or_else(|| format!("{name} has no closing line"))?;
    Ok(&block[from..from + end + 3])
}

fn function<'a>(block: &'a str, name: &str) -> &'a str {
    defined(block, name).unwrap_or_else(|refusal| panic!("{refusal}"))
}

fn worded_as_a_name(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn opening(line: &str) -> Option<&str> {
    let name = line.strip_suffix("() {")?;
    let named = !name.is_empty() && name.bytes().all(worded_as_a_name);
    named.then_some(name)
}

fn redefined(block: &str) -> Option<String> {
    let squeezed = |line: &str| -> String { line.split_whitespace().collect() };
    let keyword = |line: &str| {
        (line.split(|c: char| !c.is_ascii() || !worded_as_a_name(c as u8)))
            .any(|word| word == "function")
    };
    if block.lines().any(keyword) {
        return Some("the block holds the function keyword".to_owned());
    }
    for name in block.lines().filter_map(opening) {
        let open = format!("{name}()");
        let defines = |line: &str| {
            let line = squeezed(line);
            let starts = line.match_indices(&open).filter(|(at, _)| {
                let before = at.checked_sub(1).map(|at| line.as_bytes()[at]);
                !before.is_some_and(worded_as_a_name)
            });
            starts.count()
        };
        let count: usize = block.lines().map(defines).sum();
        if count != 1 {
            return Some(format!("the block defines {name} {count} times"));
        }
    }
    let loose = |line: &&str| opening(line).is_none() && squeezed(line).contains("()");
    let found = block.lines().find(loose)?;
    Some(format!(
        "the block defines a function outside an opening line: {found}"
    ))
}

fn commands(block: &str) -> Vec<&str> {
    let raw: Vec<&str> = block.split('\n').collect();
    top_level(block).into_iter().map(|at| raw[at]).collect()
}

fn top_level(block: &str) -> Vec<usize> {
    let mut inside = false;
    let outside = |(_, line): &(usize, &str)| {
        let opens = opening(line).is_some();
        let kept = !inside && !opens;
        inside = (inside || opens) && *line != "}";
        kept
    };
    let lines = block.split('\n').enumerate();
    lines.filter(outside).map(|(at, _)| at).collect()
}

fn probe_id() -> String {
    let name = "built_at_the_shipped_tick";
    let defined = format!("\npub(crate) fn {name}() {{\n");
    assert_eq!(include_str!("measure.rs").matches(&defined).count(), 1);
    let path = module_path!().split_once("::").expect("a module").1;
    let cell = path.strip_suffix("binding_tests").expect("this module");
    format!("{cell}measure::{name}")
}

/// `sequenced` requires lines matching `keys` to reproduce `keys` in order and multiplicity. On mismatch, the error reports the observed sequence of matching lines.
fn sequenced(block: &str, first: bool) -> Result<(), String> {
    if block.contains('\r') {
        return Err("the block holds a carriage return".to_owned());
    }
    if let Some(refusal) = redefined(block) {
        return Err(refusal);
    }
    let named: &[&str] = match first {
        true => &[
            "built",
            "units",
            "compiler",
            "bound",
            "clean",
            "overlaid",
            "packages",
            "adapted",
            "listing",
            "reads",
            "unarmed",
            "plain",
            "regular",
            "fresh",
            "owned",
            "undo",
            "configured",
        ],
        false => &[
            "built",
            "units",
            "compiler",
            "bound",
            "clean",
            "reads",
            "unarmed",
            "plain",
            "regular",
            "fresh",
            "owned",
            "undo",
            "emitted",
            "depends",
            "locked",
            "configured",
        ],
    };
    let names: Vec<&str> = block.lines().filter_map(opening).collect();
    if names != named {
        return Err(format!("the block defines the functions {names:?}"));
    }
    let lines = commands(block);
    let resolving = |line: &&str| line.contains("cargo metadata ");
    let unlocked = |line: &&str| {
        let code = line.split(" #").next().unwrap_or(line);
        code.contains("cargo ") && !format!("{code} ").contains(" --locked ")
    };
    let open: Vec<&str> = block.lines().filter(unlocked).collect();
    let admitted: &[&str] = if first { &[RESOLVING] } else { &[] };
    if open != admitted || block.lines().filter(resolving).count() != usize::from(first) {
        return Err("a Cargo command carries no --locked".to_owned());
    }
    let failed = format!(
        r"'{FOUND}{}' 'test result: FAILED\. 0 passed; 1 failed; .*'",
        test_tick()
    );
    let unset = format!(r#"test -z "${{{VARIABLE}+set}}""#);
    let probe = format!("probe={}", probe_id());
    let (lane, release) = (
        format!(r#"reads 101 "$lane" {failed}"#),
        format!(r#"reads 101 "$release" {failed}"#),
    );
    let units = if first { UNITS } else { "" };
    let excepted = match first {
        true => format!("{EXCEPTED} | CARGO_PROFILE_RELEASE_CODEGEN_UNITS) ;;"),
        false => format!("{EXCEPTED}) ;;"),
    };
    let measured = match first {
        true => format!(
            "measured=\"$({VARIABLE}=shipped {units}cargo test -v --locked -p kestrike --lib --release --no-run \\"
        ),
        false => MEASURED_LATER[0].to_owned(),
    };
    let measured_tail = if first {
        MEASURED_TAIL
    } else {
        MEASURED_LATER[1]
    };
    let trees = if first { "$start-$head" } else { "$head-$head" };
    let named = format!(
        r#"copy="$kind/measure-{trees}" kept="$kind/bind-{trees}" pair="$kind/pair-{trees}.sha256""#
    );
    let place = if first { "$tree" } else { "$root" };
    let exported = format!(
        "export CARGO_TARGET_DIR=\"{place}/target\" CARGO_BUILD_BUILD_DIR=\"{place}/target\" \\"
    );
    let lockfile = format!(r#"  CARGO_RESOLVER_LOCKFILE_PATH="{place}/Cargo.lock""#);
    let linked = format!(
        r#"test ! -L "{place}/target" || {{ echo "target is a link in {place}" >&2; false; }}"#
    );
    let rooted = r#"test ! -L "$root/target" || { echo "target is a link in $root" >&2; false; }"#;
    let read = r#"clean "$root""#;
    let held_tree = match first {
        true => r#"configured "$tree" "$start""#,
        false => r#"configured "$root" "$head""#,
    };
    let named_kind = r#"kind="$(cd .. && pwd)/kestrike-kind""#;
    let check = r#"sha256sum --quiet -c <<<"$held""#;
    let (held, kept) = (
        r#"held="$(sha256sum "$lane")""#,
        r#"held="$(sha256sum "$release")""#,
    );
    let built =
        format!("release=\"$({units}cargo test --locked -p kestrike --lib --release --no-run \\");
    let built_tail = "  2>&1 | built)\"";
    let cases = if first { "--lib" } else { "--test cell_unit" };
    let run = format!("{units}cargo test --locked -p kestrike {cases} --release -- \\");
    let binder = format!(
        "binder=\"$({units}cargo build --locked --release -p kestrike --bin kestrike-bind \\"
    );
    let staged = r#"reads 0 /dev/fd/7 'test result: ok\. 1 passed; 0 failed; .*'"#;
    let digest = r#"digest="$(sha256sum < /dev/fd/7)""#;
    let both = r#"regular "$kind/start-form.lock" "$kind/closure.txt""#;
    let mode = "chmod 0755 /dev/fd/7";
    let bound = "chmod 0755 /dev/fd/8";
    let held_kind = [
        r#"plain "$kind/.publish.lock""#,
        r#"exec 9>> "$kind/.publish.lock""#,
        r#"flock -n 9 || { echo "another run holds $kind" >&2; false; }"#,
    ];
    let measure_copy: &[&str] = match first {
        true => &[
            r#"staged="$(mktemp -u "$kind/measure.XXXXXX")""#,
            r#"set -C; mask="$(umask)"; umask 077; exec 7> "$staged"; umask "$mask"; set +C"#,
            r#"test ! -f /dev/fd/7 || made="$(stat -L -c %d:%i /dev/fd/7)""#,
            r#"fresh "$staged" 7"#,
            r#"cp -- "$measured" /dev/fd/7"#,
            mode,
            "exec 7< /dev/fd/7",
            "unarmed /dev/fd/7",
            staged,
            digest,
            &binder,
            CONTINUED,
        ],
        false => &[
            r#"staged="$(mktemp -u "$kind/measure.XXXXXX")""#,
            r#"set -C; mask="$(umask)"; umask 077; exec 7> "$staged"; umask "$mask"; set +C"#,
            r#"test ! -f /dev/fd/7 || made="$(stat -L -c %d:%i /dev/fd/7)""#,
            r#"fresh "$staged" 7"#,
            r#"cp -- "$measured" /dev/fd/7"#,
            mode,
            "exec 7< /dev/fd/7",
            digest,
            CHECKED[0],
            CHECKED[1],
            CHECKED[2],
            &binder,
            CONTINUED,
        ],
    };
    let binder_copy: &[&str] = &[
        r#"paired="$(mktemp -u "$kind/bind.XXXXXX")""#,
        r#"set -C; mask="$(umask)"; umask 077; exec 8> "$paired"; umask "$mask"; set +C"#,
        r#"test ! -f /dev/fd/8 || mated="$(stat -L -c %d:%i /dev/fd/8)""#,
        r#"fresh "$paired" 8"#,
        r#"cp -- "$binder" /dev/fd/8"#,
        bound,
        "exec 8< /dev/fd/8",
        r#"second="$(sha256sum < /dev/fd/8)""#,
        read,
    ];
    let seeding: &[&str] = &[
        r#"  seeded="$(mktemp -u "$kind/start-form.XXXXXX")""#,
        r#"  closure="$(mktemp -u "$kind/closure.XXXXXX")""#,
        r#"  set -C; mask="$(umask)"; umask 077; exec 7> "$seeded"; umask "$mask"; set +C"#,
        r#"  test ! -f /dev/fd/7 || sown="$(stat -L -c %d:%i /dev/fd/7)""#,
        r#"  fresh "$seeded" 7"#,
        r#"  set -C; mask="$(umask)"; umask 077; exec 8> "$closure"; umask "$mask"; set +C"#,
        r#"  test ! -f /dev/fd/8 || noted="$(stat -L -c %d:%i /dev/fd/8)""#,
        r#"  fresh "$closure" 8"#,
        "  cp Cargo.lock /dev/fd/7",
        r#"  whole="$(sha256sum < Cargo.lock)""#,
        r#"  listed="$(listing | tee /dev/fd/8 | sha256sum)""#,
        "  chmod 0644 /dev/fd/7 /dev/fd/8",
        r#"  mv -T "$closure" "$kind/closure.txt"; closure="#,
        r#"  mv -T "$seeded" "$kind/start-form.lock" || {"#,
        UNSEEDED,
        "    false; }",
        "  trap - EXIT",
        "  exec 7<&- 8<&-",
    ];
    let mut keys = vec!["(", "set -e -o pipefail", "hash -r", "shopt -u nocasematch"];
    keys.extend(&CLEARED[..3]);
    keys.push(if first { CLEARED[3] } else { CLEARED_LATER });
    keys.extend(&CLEARED[4..]);
    keys.extend([
        &unset,
        AMBIENT,
        r#"  test -z "${!name+set}" || { printf 'the environment sets %s\n' "$name" >&2; false; }"#,
        "done",
        NAMES,
        "while IFS= read -r name; do",
        r#"  case "$name" in"#,
        &excepted,
        PATTERNS,
        REFUSED,
        "  esac",
        SCANNED,
        r#"names="$(git rev-parse --local-env-vars)""#,
        r#"test -n "$names""#,
        "for name in $names; do",
        r#"  test -z "${!name+set}" || { printf 'the environment sets %s\n' "$name" >&2; false; }"#,
        "done",
        "unset -v GIT_NO_REPLACE_OBJECTS",
        REPLACING,
        "export GIT_NO_REPLACE_OBJECTS=1",
        r#"test "$(git rev-parse --show-toplevel)" = "$(pwd -P)""#,
        r#"case "$(pwd -P)" in *[{}]*) echo "the checkout's path holds a brace" >&2; false ;; esac"#,
        r#"head="$(git rev-parse HEAD)""#,
        &probe,
        &exported,
        &lockfile,
    ]);
    if first {
        keys.push(read);
        keys.extend([
            r#"git worktree add --detach "$tree" "$start""#,
            "sha256sum --quiet -c <<EOF",
            r#"git -C "$tree" apply "$cell/warmed.patch" "$cell/tick.patch" "$cell/wait.patch""#,
            "overlaid --ignored",
            held_tree,
            &linked,
            rooted,
            named_kind,
            r#"test ! -L "$kind""#,
            r#"test -e "$kind/start-form.lock" || mkdir "$kind""#,
            r#"test -d "$kind""#,
        ]);
        keys.extend(held_kind);
        keys.extend([
            r#"  regular "$kind/start-form.lock" "$kind/closure.txt""#,
            COPIED_IN,
            TREE_LISTED_IN,
            LISTED_IN,
            COMPARE_IN,
            STANDING,
            r#"  (set -C; git -C "$root" cat-file blob "$head:Cargo.lock" > Cargo.lock)"#,
            "  adapted",
            "  seeded= closure= sown= noted=",
            SOWN,
        ]);
        keys.extend(seeding);
        keys.extend([SEEDING, HOLD_IN, "fi"]);
    } else {
        keys.extend([linked.as_str(), named_kind, read, "locked", held_tree]);
        keys.extend([r#"test ! -L "$kind""#, r#"test -d "$kind""#]);
        keys.extend(held_kind);
        keys.extend([
            "listed=\"$(cargo tree --locked -p kestrike -e normal,build,dev --prefix none -f '{p} {f}' \\",
            "  | ROOT=\" ($(pwd -P)/\" LC_ALL=C awk '{ at = index($0, ENVIRON[\"ROOT\"]); if (at)",
            "      $0 = substr($0, 1, at + 1) substr($0, at + length(ENVIRON[\"ROOT\"])); print }' \\",
            "  | sed -e 's/ (\\*)$//' -e 's/ *$//' | LC_ALL=C sort -u)\"",
            r#"whole="$(sha256sum <<<"$listed")""#,
            r#"printf '%s  the whole listing of %s\n' "${whole%% *}" "$head""#,
        ]);
        keys.extend(DEPENDS);
        keys.push(both);
        keys.extend(FILTERS);
        keys.extend([LISTED, COMPARE]);
    }
    keys.extend([
        "lane=\"$(CARGO_PROFILE_DEV_OPT_LEVEL=1 CARGO_PROFILE_DEV_DEBUG=line-tables-only \\",
        BUILT,
        held,
        check,
        &lane,
        &built,
        built_tail,
        kept,
        &run,
        RUN_TAIL,
        check,
        &release,
    ]);
    if !first {
        keys.push(CLEANED);
    }
    keys.extend([
        "compiler",
        &measured,
        measured_tail,
        &named,
        if first { STAGED_NAMES } else { STAGED_LATER },
        "trap undo EXIT",
    ]);
    keys.extend(measure_copy);
    keys.extend(binder_copy);
    if first {
        keys.extend([both, "overlaid", held_tree, HELD_COPY]);
    } else {
        keys.extend(["locked", held_tree, both]);
    }
    keys.extend(DIGESTS);
    if first {
        keys.push(SAME_LOCK);
    }
    keys.extend([
        r#"if regular "$copy" "$kept" "$pair"; then"#,
        "  (cd \"$kind\" && sha256sum -- \"${copy##*/}\" \"${kept##*/}\" | cmp -s -- - \"${pair##*/}\") \\",
        r#"    && echo "the earlier pair passes its check" >&2 || echo "the earlier pair fails its check" >&2"#,
        "fi",
    ]);
    let counts = COUNTS
        .split_once('\n')
        .expect("the count check's two lines");
    let probed = PROBED
        .split_once('\n')
        .expect("the probed check's two lines");
    let printed = PRINTED.split_once('\n').expect("the receipt's two lines");
    let printed_later = PRINTED_LATER
        .split_once('\n')
        .expect("the receipt's two lines");
    let symbols = SYMBOLS
        .split_once('\n')
        .expect("the verdict check's two lines");
    let installed = INSTALLED_LATER
        .split_once('\n')
        .expect("the identity check's two lines");
    let staging = [
        r#"summed="$(mktemp -u "$kind/pair.XXXXXX")""#,
        r#"set -C; mask="$(umask)"; umask 077; exec 6> "$summed"; umask "$mask"; set +C"#,
        r#"test ! -f /dev/fd/6 || filed="$(stat -L -c %d:%i /dev/fd/6)""#,
        r#"fresh "$summed" 6"#,
        r#"printf '%s  %s\n' "${digest%% *}" "${copy##*/}" "${second%% *}" "${kept##*/}" >&6"#,
        "chmod 0644 /dev/fd/6",
        "exec 6< /dev/fd/6",
        r#"counted="$(mktemp -u "$kind/units.XXXXXX")""#,
        r#"set -C; mask="$(umask)"; umask 077; exec 5> "$counted"; umask "$mask"; set +C"#,
        r#"test ! -f /dev/fd/5 || tallied="$(stat -L -c %d:%i /dev/fd/5)""#,
        r#"fresh "$counted" 5"#,
        COUNTED,
        "chmod 0644 /dev/fd/5",
        "exec 5< /dev/fd/5",
    ];
    let later_tail: Vec<&str> = [r#"plain "$copy" "$kept" "$pair" "$copy.units" "$copy.symbols""#]
        .into_iter()
        .chain(staging)
        .chain([
            r#"vetted="$(mktemp -u "$kind/symbols.XXXXXX")""#,
            r#"set -C; mask="$(umask)"; umask 077; exec 4> "$vetted"; umask "$mask"; set +C"#,
            r#"test ! -f /dev/fd/4 || sealed="$(stat -L -c %d:%i /dev/fd/4)""#,
            r#"fresh "$vetted" 4"#,
            r#"printf '%s\n' "$symbols" >&4"#,
            "chmod 0644 /dev/fd/4",
            "exec 4< /dev/fd/4",
            IGNORED,
            REFUSE,
            RENAMED,
            r#"left=0; owned "$staged" "$made" || left=$?"#,
            r#"if test "$renamed" != 0 && test "$left" != 1; then"#,
            r#"  if test -e "$copy" || test -L "$copy"; then printf '%s stands, and this block publishes no copy over it\n' "$copy" >&2"#,
            r#"  else printf '%s was not renamed to %s\n' "$staged" "$copy" >&2; fi"#,
            "  false",
            "fi",
            "placed=1 staged=",
            r#"owned "$copy" "$made" || { printf '%s stands, and this block publishes no copy over it\n' "$copy" >&2; false; }"#,
            r#"mv -f -T "$paired" "$kept"; paired="#,
            r#"mv -f -T "$counted" "$copy.units"; counted="#,
            r#"mv -f -T "$vetted" "$copy.symbols"; vetted="#,
            r#"mv -f -T "$summed" "$pair""#,
            UNIGNORED,
            installed.0,
            installed.1,
            probed.0,
            probed.1,
            counts.0,
            counts.1,
            symbols.0,
            symbols.1,
            BOUND,
            PAIRED[0],
            PAIRED[1],
            r#"printf '%s  %s\n' "${digest%% *}" "$copy" "${second%% *}" "$kept""#,
            r#"printf '%s\n' "$sums""#,
            printed_later.0,
            printed_later.1,
            "trap - EXIT",
            ")",
        ])
        .collect();
    let first_tail: Vec<&str> = [r#"plain "$copy" "$kept" "$pair" "$copy.units""#]
        .into_iter()
        .chain(staging)
        .chain([
            PINNED,
            IGNORED,
            KEEP,
            r#"mv -f -T "$staged" "$copy"; staged="#,
            r#"mv -f -T "$paired" "$kept"; paired="#,
            r#"if owned "$earlier" "$aside"; then rm -f -- "$earlier"; fi; earlier="#,
            r#"mv -f -T "$counted" "$copy.units"; counted="#,
            r#"mv -f -T "$summed" "$pair""#,
            "trap - EXIT",
            UNIGNORED,
            INSTALLED[0],
            INSTALLED[1],
            probed.0,
            probed.1,
            counts.0,
            counts.1,
            BOUND,
            PAIRED[0],
            PAIRED[1],
            r#"printf '%s  %s\n' "${digest%% *}" "$copy" "${second%% *}" "$kept""#,
            r#"printf '%s\n' "$sums""#,
            printed.0,
            printed.1,
            ")",
        ])
        .collect();
    let tail = if first { first_tail } else { later_tail };
    keys.extend(&tail);
    let found: Vec<&str> = (lines.iter().copied())
        .filter(|line| keys.contains(line))
        .collect();
    if found != keys {
        return Err(format!("the block's key lines read {found:#?}"));
    }
    let prior = |line: &str| {
        let at = lines.iter().position(|found| *found == line);
        at.and_then(|at| at.checked_sub(1)).map(|at| lines[at])
    };
    let follows = [
        (held, BUILT),
        (lane.as_str(), check),
        (kept, built_tail),
        (built_tail, built.as_str()),
        (RUN_TAIL, run.as_str()),
        (release.as_str(), check),
        (digest, if first { staged } else { "exec 7< /dev/fd/7" }),
        (lockfile.as_str(), exported.as_str()),
        (
            BUILT,
            "lane=\"$(CARGO_PROFILE_DEV_OPT_LEVEL=1 CARGO_PROFILE_DEV_DEBUG=line-tables-only \\",
        ),
        (measured_tail, measured.as_str()),
        (measured.as_str(), "compiler"),
        (binder_copy[0], CONTINUED),
    ];
    if (follows.iter()).any(|(line, before)| prior(line) != Some(*before)) {
        return Err("a command stands between a build, its digest hold and its probe".to_owned());
    }
    let windows = [measure_copy, binder_copy, &DIGESTS[..]]
        .into_iter()
        .chain(first.then_some(seeding));
    let raw: Vec<&str> = block.split('\n').collect();
    let opened = top_level(block);
    let run_at = |window: &[&str]| {
        let from = opened.iter().copied().find(|at| raw[*at] == window[0]);
        from.and_then(|from| raw.get(from..from + window.len())) == Some(window)
    };
    for window in windows {
        if !run_at(window) {
            return Err(format!(
                "a command stands between the {} lines of the run that opens with `{}`, or one of \
                 them differs or is missing",
                window.len(),
                window[0]
            ));
        }
    }
    if !run_at(&tail) {
        return Err("a command stands between the lines of the tail".to_owned());
    }
    let counting = |line: &&str| line.contains("codegen-units=1");
    let summed = |line: &&str| *line == SUMS;
    if lines.iter().position(counting) < lines.iter().position(summed) {
        return Err("a count line stands ahead of the end of the second read".to_owned());
    }
    let chain: Vec<&str> = FILTERS.into_iter().chain([LISTED, COMPARE]).collect();
    if !first && chain.windows(2).any(|pair| prior(pair[1]) != Some(pair[0])) {
        return Err("a command stands between a filter and the compare".to_owned());
    }
    if block.matches(VARIABLE).count() != 2 + usize::from(first) {
        return Err("the variable stands in another place".to_owned());
    }
    if block.matches("grep -v").count() != FILTERS.len() * usize::from(!first) {
        return Err("a filter of the listing stands in another place".to_owned());
    }
    let cargo = |line: &&str| {
        let line = line.trim_start();
        line.contains("cargo ")
            || line.contains("scripts/tool.sh")
            || line.contains("$(listing)")
            || line.starts_with("listing ")
            || line.starts_with("depends ")
    };
    let ahead = if first { "overlaid --ignored" } else { read };
    if lines.iter().position(cargo) < lines.iter().position(|line| *line == ahead) {
        return Err("a Cargo command stands ahead of the first read".to_owned());
    }
    let second = lines.iter().rposition(|line| *line == read);
    let end_of_read = lines.iter().position(summed);
    let behind = |(at, line): (usize, &&str)| {
        let final_check = [HELD_COPY, LOCKSUM, LISTSUM].contains(line) && Some(at) < end_of_read;
        cargo(line) && Some(at) > second && !final_check && *line != RENAMED
    };
    if lines.iter().enumerate().any(behind) {
        return Err("a Cargo command stands behind the second read".to_owned());
    }
    let further = [COPIED_IN, TREE_LISTED_IN, LISTED_IN, COMPARE_IN, "else"];
    if first
        && further
            .windows(2)
            .any(|pair| prior(pair[1]) != Some(pair[0]))
    {
        return Err("a command stands between the further tree's copy and its compare".to_owned());
    }
    if first && prior(LOCKSUM) != Some(HELD_COPY) {
        return Err(
            "a command stands between the working copy's compare and the digests".to_owned(),
        );
    }
    if first && prior(SAME_LOCK) != Some(SUMS) {
        return Err("a command stands between the digests and the working copy's".to_owned());
    }
    Ok(())
}

#[test]
fn a_publishing_block_names_a_kept_file_in_its_tests_its_seeding_and_its_record_alone() {
    fn named(block: &str) -> Vec<&str> {
        (block.lines().map(str::trim))
            .filter(|line| line.contains("start-form.lock") || line.contains("closure.txt"))
            .collect()
    }
    let both = r#"regular "$kind/start-form.lock" "$kind/closure.txt""#;
    let first_names = [
        r#"test -e "$kind/start-form.lock" || mkdir "$kind""#,
        r#"if test -e "$kind/start-form.lock"; then"#,
        both,
        r#"mv -T "$closure" "$kind/closure.txt"; closure="#,
        r#"mv -T "$seeded" "$kind/start-form.lock" || {"#,
        r#"if owned "$kind/start-form.lock" "$sown"; test "$?" = 1 && owned "$kind/closure.txt" "$noted"; then rm -f -- "$kind/closure.txt"; fi"#,
        r#"printf 'start-form.lock is seeded from the tracked Cargo.lock of %s\n' "$head""#,
        both,
        SUMS,
    ];
    let later_names = [both, both, SUMS];
    let [first, later] = blocks();
    let plain = "\nplain \"$copy\" \"$kept\" \"$pair\"";
    let by_name = "\nsha256sum \"$kind/start-form.lock\" Cargo.lock \"$kind/closure.txt\"";
    for (block, is_first, names) in [
        (first, true, &first_names[..]),
        (later, false, &later_names[..]),
    ] {
        assert_eq!(
            named(block),
            names,
            "each line that names a kept file tests its entry, renames or removes a staged file, \
             tells of the seeding or composes the record; the scan reads the literal names alone"
        );
        let planted = block.replacen(plain, &[by_name, plain].concat(), 1);
        assert_ne!(planted, block, "the line ahead of the earlier pair's test");
        assert_eq!(sequenced(&planted, is_first), Ok(()), "the key lines stand");
        assert_ne!(
            named(&planted),
            names,
            "a read by name behind the second read"
        );
    }
}

#[test]
fn each_block_of_the_recipe_sets_the_variable_on_the_measure_build_alone_and_probes_each_executable_behind_its_build()
 {
    let [first, later] = blocks();
    assert_eq!(sequenced(first, true), Ok(()));
    assert_eq!(sequenced(later, false), Ok(()));
    let export = "export CARGO_TERM_COLOR=never";
    let exported = format!("export {VARIABLE}=shipped CARGO_TERM_COLOR=never");
    let release = "release=\"$(";
    let set = format!("release=\"$({VARIABLE}=shipped ");
    let measured = format!("measured=\"$({VARIABLE}=shipped ");
    let probe = r#"reads 0 /dev/fd/7 'test result: ok\. 1 passed; 0 failed; .*'"#;
    let held = "sha256sum --quiet -c <<<\"$held\"\nreads 101 \"$release\"";
    let toplevel = "test \"$(git rev-parse --show-toplevel)\" = \"$(pwd -P)\"\n";
    let profiled = "  cargo test --locked -p kestrike --lib --release --no-run 2>&1 | built)\"";
    let build = "cargo test --locked -p kestrike --lib --no-run\n";
    let checked = "sha256sum --quiet -c <<<\"$held\"\nreads 101 \"$lane\"";
    let rebuilt = format!("sha256sum --quiet -c <<<\"$held\"\n{build}reads 101 \"$lane\"");
    let hold = "held=\"$(sha256sum \"$lane\")\"\n";
    let late = format!("{build}{hold}");
    let probed = "reads 0 /dev/fd/7 'test result: ok\\. 1 passed; 0 failed; .*'\n";
    let copied = format!("{probed}cp \"$release\" \"$staged\"\n");
    let both = "regular \"$kind/start-form.lock\" \"$kind/closure.txt\"\n";
    let sums = "printf '%s\\n' \"$sums\"";
    let listed = "sha256sum \"$kind/start-form.lock\" Cargo.lock \"$kind/closure.txt\"";
    let key = "the block's key lines";
    let between = "a command stands between";
    let ignored = format!("{IGNORED}\n");
    let restored = format!("{UNIGNORED}\n");
    let binder = "mv -f -T \"$paired\" \"$kept\"; paired=\n";
    let keep = format!("{KEEP}\n");
    let measure = "mv -f -T \"$staged\" \"$copy\"; staged=\n";
    let moved = (
        format!("{ignored}{keep}{measure}{binder}"),
        format!("{keep}{measure}{binder}{ignored}"),
    );
    for (old, planted, refusal) in [
        (export, exported.as_str(), "the variable stands"),
        (release, set.as_str(), key),
        (measured.as_str(), "measured=\"$(", key),
        (probe, r#"reads 0 "$measured" 'test result: ok\. .*'"#, key),
        (held, r#"reads 101 "$release""#, key),
        (
            "cargo build --locked ",
            "cargo build ",
            "a Cargo command carries",
        ),
        (
            "\nlocksum=\"$(",
            "\ncargo build --locked \nlocksum=\"$(",
            "a Cargo command stands behind",
        ),
        (
            "\ntreesum=\"$(",
            "\ncargo build --locked \ntreesum=\"$(",
            between,
        ),
        (
            "\nsums=\"${locksum%% *}",
            "\ncargo build --locked \nsums=\"${locksum%% *}",
            between,
        ),
        (format!("{LOCKSUM}\n").as_str(), "", key),
        (format!("{LISTSUM}\n").as_str(), "", key),
        (format!("{TREESUM}\n").as_str(), "", key),
        (format!("{DIGESTED}\n").as_str(), "", key),
        (format!("{SAME_LOCK}\n").as_str(), "", key),
        (
            "test \"${locksum%% *}\" = \"${treesum%% *}\" || {",
            "test \"${locksum%% *}\" = \"${treesum%% *}\" || true || {",
            key,
        ),
        (
            format!("{SAME_LOCK}\n").as_str(),
            format!("sync\n{SAME_LOCK}\n").as_str(),
            "a command stands between the digests and the working copy's",
        ),
        (
            format!("{LOCKSUM}\n{LISTSUM}\n").as_str(),
            format!("{LOCKSUM} {LISTSUM}\n").as_str(),
            key,
        ),
        (
            format!("{LOCKSUM}\n{LISTSUM}\n").as_str(),
            format!("{LOCKSUM} && {LISTSUM}\n").as_str(),
            key,
        ),
        ("\" = 67:76:67 || {", "\" = 67:76:67 || true || {", key),
        (
            "test \"${#locksum}:${#treesum}:${#listsum}\" = 67:76:67 ",
            "test \"${#locksum}:${#listsum}\" = 67:67 ",
            key,
        ),
        (
            "$'\\n'\"$treesum\"$'\\n'",
            "$'\\n'\"$(sha256sum Cargo.lock)\"$'\\n'",
            key,
        ),
        (
            "\nlocksum=\"$(env -u CARGO_RESOLVER_LOCKFILE_PATH bash \"$root/scripts/tool.sh\" kind-receipt lock \"$kind\" | sha256sum)\"\n",
            "\nlocksum=\"$(sha256sum < \"$kind/start-form.lock\")\"\n",
            key,
        ),
        (
            "\nlistsum=\"$(env -u CARGO_RESOLVER_LOCKFILE_PATH bash \"$root/scripts/tool.sh\" kind-receipt listing \"$kind\" | sha256sum)\"\n",
            "\nlistsum=\"$(sha256sum < \"$kind/closure.txt\")\"\n",
            key,
        ),
        (
            "\nlocksum=\"$(env -u CARGO_RESOLVER_LOCKFILE_PATH bash ",
            "\nlocksum=\"$(bash ",
            key,
        ),
        (
            "\nlistsum=\"$(env -u CARGO_RESOLVER_LOCKFILE_PATH bash ",
            "\nlistsum=\"$(bash ",
            key,
        ),
        (
            "kind-receipt lock \"$kind\" | sha256sum)\"\n",
            "kind-receipt lock \"$kind\")\"\n",
            key,
        ),
        (
            "\nlocksum=\"$(env -u CARGO_RESOLVER_LOCKFILE_PATH bash \"$root/scripts/tool.sh\" kind-receipt lock \"$kind\" | sha256sum)\"\n",
            "\nlocksum=\"$(sha256sum < <(env -u CARGO_RESOLVER_LOCKFILE_PATH bash \"$root/scripts/tool.sh\" kind-receipt lock \"$kind\"))\"\n",
            key,
        ),
        (
            "  CARGO_RESOLVER_LOCKFILE_PATH=",
            "  CARGO_LOCKFILE_PATH=",
            key,
        ),
        ("for name in $names; do", "for name in; do", key),
        ("export GIT_NO_REPLACE_OBJECTS=1\n", "", key),
        ("unset -v GIT_NO_REPLACE_OBJECTS\n", "", key),
        (format!("{DECLARED}\n").as_str(), "", key),
        (format!("{REPLACING}\n").as_str(), "", key),
        (
            "test -z \"$(declare -p \"$@\" 2>/dev/null)\" || {",
            "test -z \"$(declare -p \"$@\" 2>/dev/null)\" || true || {",
            key,
        ),
        (toplevel, "", key),
        ("in *[{}]*) echo", "in *[}]*) echo", key),
        (BUILT, profiled, key),
        (checked, rebuilt.as_str(), between),
        (hold, late.as_str(), between),
        (probed, copied.as_str(), between),
        (
            "--message-format=json-render-diagnostics | bound)\"\npaired=",
            "--message-format=json-render-diagnostics | bound)\"\ncp -- \"$binder\" \"$kind/binder\"\npaired=",
            "a command stands between a build",
        ),
        (
            "cp -- \"$binder\" /dev/fd/8\n",
            "cp -- \"$binder\" \"$paired\"\n",
            key,
        ),
        ("unarmed /dev/fd/7\n", "unarmed \"$staged\"\n", key),
        ("reads 0 /dev/fd/7 ", "reads 0 \"$staged\" ", key),
        (
            "digest=\"$(sha256sum < /dev/fd/7)\"",
            "digest=\"$(sha256sum < \"$staged\")\"",
            key,
        ),
        (
            "second=\"$(sha256sum < /dev/fd/8)\"",
            "second=\"$(sha256sum < \"$paired\")\"",
            key,
        ),
        ("exec 7< /dev/fd/7\n", "", key),
        ("exec 8< /dev/fd/8\n", "", key),
        (
            "set -C; mask=\"$(umask)\"; umask 077; exec 7> \"$staged\"; umask \"$mask\"; set +C\n",
            "exec 7< \"$staged\"\n",
            key,
        ),
        (
            "staged=\"$(mktemp -u \"$kind/measure.XXXXXX\")\"",
            "staged=\"$(mktemp \"$kind/measure.XXXXXX\")\"",
            key,
        ),
        (
            "test ! -f /dev/fd/7 || made=\"$(stat -L -c %d:%i /dev/fd/7)\"\n",
            "",
            key,
        ),
        (
            "test ! -f /dev/fd/8 || mated=\"$(stat -L -c %d:%i /dev/fd/8)\"\n",
            "",
            key,
        ),
        (
            "digest=\"$(sha256sum < /dev/fd/7)\"\n",
            "digest=\"$(sha256sum < /dev/fd/7)\"\nchmod 0755 \"$staged\"\n",
            between,
        ),
        (
            "second=\"$(sha256sum < /dev/fd/8)\"\n",
            "second=\"$(sha256sum < /dev/fd/8)\"\nchmod 0755 \"$paired\"\n",
            between,
        ),
        (format!("{BOUND}\n").as_str(), "", key),
        (format!("{}\n{}\n", PAIRED[0], PAIRED[1]).as_str(), "", key),
        (
            format!("{}\n{}\n", INSTALLED[0], INSTALLED[1]).as_str(),
            "",
            key,
        ),
        (
            "cp -- \"$measured\" /dev/fd/7\n",
            "cp -- \"$measured\" \"$staged\"\n",
            key,
        ),
        ("fresh \"$staged\" 7\n", "", key),
        ("fresh \"$paired\" 8\n", "", key),
        ("fresh \"$summed\" 6\n", "", key),
        ("fresh \"$counted\" 5\n", "", key),
        (
            "set -C; mask=\"$(umask)\"; umask 077; exec 6> \"$summed\"; umask \"$mask\"; set +C\n",
            "",
            key,
        ),
        (
            ">&6\nchmod 0644 /dev/fd/6\nexec 6< /dev/fd/6\ncounted=",
            ">| \"$summed\"\nchmod 0644 \"$summed\"\nexec 6< /dev/fd/6\ncounted=",
            key,
        ),
        (
            "exec 8< /dev/fd/8\nsecond=",
            "second=\"$(sha256sum < \"$paired\")\"\nexec 8< /dev/fd/8\nsecond=",
            between,
        ),
        ("(\nset -e -o pipefail", "set -e -o pipefail", key),
        ("\"${counts%% *}\"\n)", "\"${counts%% *}\"", key),
        (
            " \"${copy##*/measure-}\" \"${digest%% *}\"",
            " \"$head\" \"${digest%% *}\"",
            key,
        ),
        (
            " \\\n  CARGO_RESOLVER_LOCKFILE_PATH=",
            " \\\n  CARGO_HOME=/elsewhere \\\n  CARGO_RESOLVER_LOCKFILE_PATH=",
            between,
        ),
        (
            " \\\n  cargo test --locked -p kestrike --lib --no-run 2>&1 | built)",
            " \\\n  RUSTFLAGS= \\\n  cargo test --locked -p kestrike --lib --no-run 2>&1 | built)",
            between,
        ),
        (
            "--release --no-run \\\n  2>&1 | units)",
            "--release --no-run \\\n  --quiet \\\n  2>&1 | units)",
            between,
        ),
        (
            "mv -f -T \"$staged\" \"$copy\"; staged=\n",
            "mv -f -T \"$staged\" \"$copy\"; staged=\nsync\n",
            between,
        ),
        (
            "cp -- \"$measured\" /dev/fd/7\n",
            "cp -- \"$measured\" /dev/fd/7\nsync\n",
            between,
        ),
        (
            "cp -- \"$measured\" /dev/fd/7\nchmod 0755 /dev/fd/7\n",
            "cp -- \"$measured\" /dev/fd/7\nchmod 0755 /dev/fd/7\nsync\n",
            between,
        ),
        (
            "cp -- \"$binder\" /dev/fd/8\n",
            "cp -- \"$binder\" /dev/fd/8\nsync\n",
            between,
        ),
        (
            "cp -- \"$binder\" /dev/fd/8\nchmod 0755 /dev/fd/8\n",
            "cp -- \"$binder\" /dev/fd/8\nchmod 0755 /dev/fd/8\nsync\n",
            between,
        ),
        (
            "paired=\"$(mktemp -u \"$kind/bind.XXXXXX\")\"\n",
            "paired=\"$binder\"\n",
            key,
        ),
        (
            "|| { echo \"target is a link in",
            "|| true || { echo \"target is a link in",
            key,
        ),
        ("test ! -L \"$kind\"\n", "", key),
        ("test -d \"$kind\"\n", "", key),
        (
            "cargo build --locked --release",
            "cargo build --release # --locked ",
            "a Cargo command carries",
        ),
        ("flock -n 9 ||", "flock 9 ||", key),
        (
            "trap undo EXIT",
            "trap 'rm -f -- \"$staged\" \"$paired\"' EXIT",
            key,
        ),
        (both, "", key),
        (ignored.as_str(), "", key),
        (" USR1 USR2 ALRM ", " USR2 ALRM ", key),
        (
            "PROF XCPU XFSZ PIPE\ntest -z \"$aside\" ||",
            "PROF XCPU XFSZ PIPE\nsync\ntest -z \"$aside\" ||",
            between,
        ),
        (moved.0.as_str(), moved.1.as_str(), key),
        (restored.as_str(), "", key),
        (
            restored.as_str(),
            "trap - HUP INT QUIT USR1 USR2 ALRM VTALRM PROF XCPU XFSZ PIPE\n",
            key,
        ),
        (
            "plain \"$copy\" \"$kept\" \"$pair\" \"$copy.units\"\n",
            "",
            key,
        ),
        (" \"$pair\" \"$copy.units\"\n", " \"$pair\"\n", key),
        (
            " | cmp -s -- - \"${pair##*/}\")",
            " | cmp -s -- - \"${copy##*/}\")",
            key,
        ),
        (
            "sha256sum -- \"${copy##*/}\" \"${kept##*/}\" | cmp -s -- - \"${pair##*/}\")",
            "sha256sum -c \"${pair##*/}\")",
            key,
        ),
        (
            "; earlier=\nmv -f -T \"$counted\"",
            "\nmv -f -T \"$counted\"",
            key,
        ),
        ("mv -f -T \"$summed\" \"$pair\"\n", "", key),
        (sums, listed, key),
        ("2>&1 | units)", "2>&1 | built)", key),
        ("\ncompiler\nmeasured=", "\nmeasured=", key),
        (
            "\ncompiler\nmeasured=",
            "\ncompiler\ncd ..\nmeasured=",
            between,
        ),
        (" release program measured ", " release measured ", key),
        (
            "\n  storage::device::spdk::hardware_tests::cell::\n",
            "\n  storage::device::spdk::hardware_tests::\n",
            key,
        ),
        ("cargo test -v --locked", "cargo test --locked", key),
        (AMBIENT, "for name in RUSTFLAGS; do", key),
        ("unset -n \"$@\" GIT_NO_REPLACE_OBJECTS ", "unset -n ", key),
        (
            "unset -n \"$@\" GIT_NO_REPLACE_OBJECTS ",
            "unset -n \"$@\" ",
            key,
        ),
        (
            "unset -n \"$@\" GIT_NO_REPLACE_OBJECTS ",
            "unset \"$@\" GIT_NO_REPLACE_OBJECTS ",
            key,
        ),
        (
            " CARGO_PROFILE_RELEASE_CODEGEN_UNITS ROOT\n",
            " ROOT\n",
            key,
        ),
        (
            " CARGO_TERM_QUIET CARGO_TERM_VERBOSE LC_ALL\n",
            " CARGO_TERM_QUIET CARGO_TERM_VERBOSE\n",
            key,
        ),
        (
            " CARGO_TERM_VERBOSE LC_ALL\nunset -n \"$@\" GIT_NO_REPLACE_OBJECTS ",
            " CARGO_TERM_VERBOSE\nunset -n \"$@\" LC_ALL GIT_NO_REPLACE_OBJECTS ",
            key,
        ),
        ("unset -v \"$@\"\n", "", key),
        ("unset -v \"$@\"\n", "unset \"$@\"\n", key),
        ("set -- IFS name exported names ", "set -- IFS names ", key),
        ("set -- IFS name ", "set -- name ", key),
        ("set -e -o pipefail\nhash -r\n", "set -e -o pipefail\n", key),
        (
            "unset -v \"$@\"\ntest -z",
            "test -z \"${KESTRIKE_MEASURE_INSTALL_RUN+set}\"\nunset -v \"$@\"\ntest -z",
            key,
        ),
        (
            EXCEPTED,
            "    CARGO_PROFILE_DEV_OPT_LEVEL | CARGO_PROFILE_DEV_DEBUG | CARGO_PROFILE_RELEASE_LTO",
            key,
        ),
        (
            PATTERNS,
            PATTERNS
                .replacen(" | CARGO_TARGET_*_RUSTFLAGS", "", 1)
                .as_str(),
            key,
        ),
        (
            PATTERNS,
            PATTERNS.replacen("CARGO_PROFILE_* | ", "", 1).as_str(),
            key,
        ),
        (
            PATTERNS,
            PATTERNS
                .replacen(" | CARGO_TARGET_*_LINKER", "", 1)
                .as_str(),
            key,
        ),
        (
            PATTERNS,
            PATTERNS
                .replacen(" | CARGO_TARGET_*_RUNNER", "", 1)
                .as_str(),
            key,
        ),
        (
            PATTERNS,
            PATTERNS.replacen(" | CARGO_INCREMENTAL", "", 1).as_str(),
            key,
        ),
        (
            PATTERNS,
            PATTERNS
                .replacen(" | CARGO_BUILD_INCREMENTAL", "", 1)
                .as_str(),
            key,
        ),
        (format!("{REFUSED}\n").as_str(), "      ;;\n", key),
        (NAMES, r#"exported="$(compgen -e)" || true"#, key),
        (SCANNED, "done <<<\"$(compgen -e)\"", key),
        (COUNTED, "", key),
        (format!("{COUNTS}\n").as_str(), "", key),
        (
            "\nsecond=\"$(sha256sum < /dev/fd/8)\"\nclean \"$root\"\n",
            "\nsecond=\"$(sha256sum < /dev/fd/8)\"\nprintf '%s  codegen-units=1\\n' \"${digest%% *}\"\nclean \"$root\"\n",
            "a command stands between",
        ),
        (
            "\nlocksum=\"$(",
            "\nprintf '%s  codegen-units=1\\n' \"${digest%% *}\"\nlocksum=\"$(",
            "a count line stands ahead",
        ),
        (format!("{PROBED}\n").as_str(), "", key),
        (
            "\"$counts\" = \"$digest\" \\\n",
            "\"$counts\" = \"$digest\" || true \\\n",
            key,
        ),
        ("mv -f -T \"$counted\" \"$copy.units\"; counted=\n", "", key),
        (
            "; counted=\nmv -f -T \"$summed\"",
            "\nmv -f -T \"$summed\"",
            key,
        ),
        (
            " owned \"$earlier\" \"$aside\" || { printf '%s does not hold the earlier copy of %s\\n' \"$earlier\" \"$copy\" >&2; earlier= aside=; false; }; }\n",
            " }\n",
            key,
        ),
        (
            " exec 4< \"$copy\"; test -f /dev/fd/4; aside=\"$(stat -L -c %d:%i /dev/fd/4)\";",
            " aside=\"$(stat -c %d:%i -- \"$copy\")\";",
            key,
        ),
        (
            " made= mated= aside= filed= tallied=\n",
            " made= mated= filed= tallied=\n",
            key,
        ),
        (
            " made mated aside filed tallied \\\n",
            " made mated filed tallied \\\n",
            key,
        ),
        (
            format!("{PINNED}\n{IGNORED}\n").as_str(),
            format!("{IGNORED}\n{PINNED}\n").as_str(),
            key,
        ),
        (
            " ln -T \"$copy\" \"$earlier\";",
            " ln -f -T \"$copy\" \"$earlier\";",
            key,
        ),
        (
            " earlier=\"$(mktemp -u \"$kind/measure.XXXXXX\")\";",
            " earlier=\"$(mktemp \"$kind/measure.XXXXXX\")\";",
            key,
        ),
        (format!("\n{PRINTED}\n").as_str(), "\n", key),
    ] {
        for (block, first) in [(first, true), (later, false)] {
            if !first && !block.contains(old) {
                continue;
            }
            let changed = block.replacen(old, planted, 1);
            assert_ne!(changed, block, "{old}");
            let refused = sequenced(&changed, first).unwrap_err();
            assert!(refused.starts_with(refusal), "{old}: {refused}");
        }
    }
    for (old, planted, refusal) in [
        (CLEANED, "cargo clean --locked -p kestrike", key),
        (
            MEASURED_LATER[0],
            "measured=\"$({ cargo build -v --locked --release -p kestrike --bin kestrike-measure \\",
            key,
        ),
        (
            MEASURED_LATER[1],
            "  --message-format=json-render-diagnostics 2>&1 | units | emitted)\"",
            key,
        ),
        (CHECKED[2], "test -n \"$symbols\"", key),
        (REFUSE, ":", key),
        (
            "renamed=0; env -u CARGO_RESOLVER_LOCKFILE_PATH timeout -k 5 300 bash \"$root/scripts/tool.sh\" rename-noreplace \"$staged\" \"$copy\" || renamed=$?\n",
            "renamed=0; mv -n -T -- \"$staged\" \"$copy\" || renamed=$?\n",
            key,
        ),
        (
            "renamed=0; env -u CARGO_RESOLVER_LOCKFILE_PATH timeout -k 5 300 bash \"$root/scripts/tool.sh\" rename-noreplace \"$staged\" \"$copy\" || renamed=$?\n",
            "renamed=0; env -u CARGO_RESOLVER_LOCKFILE_PATH timeout -k 5 300 bash \"$root/scripts/tool.sh\" rename-noreplace \"$staged\" \"$copy\" || :\n",
            key,
        ),
        (
            "renamed=0; env -u CARGO_RESOLVER_LOCKFILE_PATH timeout -k 5 300 bash \"$root/scripts/tool.sh\" rename-noreplace \"$staged\" \"$copy\" || renamed=$?\n",
            "renamed=0; env -u CARGO_RESOLVER_LOCKFILE_PATH bash \"$root/scripts/tool.sh\" rename-noreplace \"$staged\" \"$copy\" || renamed=$?\n",
            key,
        ),
        ("placed=1 staged=\n", "staged=\n", key),
        ("mv -f -T \"$vetted\" \"$copy.symbols\"; vetted=\n", "", key),
        (SYMBOLS, ":", key),
        (INSTALLED_LATER, ":", key),
        (PRINTED_LATER, ":", key),
        (
            CLEARED_LATER,
            "  CARGO_TERM_QUIET CARGO_TERM_VERBOSE LC_ALL",
            key,
        ),
        (STAGED_LATER, STAGED_NAMES, key),
        (
            "cargo clean --locked --release -p kestrike\ncompiler\n",
            "compiler\ncargo clean --locked --release -p kestrike\n",
            key,
        ),
    ] {
        let changed = later.replacen(old, planted, 1);
        assert_ne!(changed, later, "{old}");
        let refused = sequenced(&changed, false).unwrap_err();
        assert!(
            refused.starts_with(refusal),
            "the later block, {old}: {refused}"
        );
    }
    let run = |first: &str, count: usize| {
        format!(
            "a command stands between the {count} lines of the run that opens with `{first}`, or one of them \
             differs or is missing"
        )
    };
    for (old, planted, opened, count) in [
        (
            "exec 7< /dev/fd/7\nunarmed /dev/fd/7\n",
            "exec 7< /dev/fd/7\n\nunarmed /dev/fd/7\n",
            r#"staged="$(mktemp -u "$kind/measure.XXXXXX")""#,
            12,
        ),
        (
            "exec 8< /dev/fd/8\nsecond=",
            "exec 8< /dev/fd/8\n# a comment\nsecond=",
            r#"paired="$(mktemp -u "$kind/bind.XXXXXX")""#,
            9,
        ),
        (
            "--bin kestrike-bind \\\n  --message-format",
            "--bin kestrike-bind \\\n  --offline \\\n  --message-format",
            r#"staged="$(mktemp -u "$kind/measure.XXXXXX")""#,
            12,
        ),
        (
            "--bin kestrike-bind \\\n  --message-format",
            "--bin kestrike-bind \\\n\n  --message-format",
            r#"staged="$(mktemp -u "$kind/measure.XXXXXX")""#,
            12,
        ),
    ] {
        for (block, first) in [(first, true), (later, false)] {
            let (old, count) = match (first, old) {
                (false, "exec 7< /dev/fd/7\nunarmed /dev/fd/7\n") => ("\"\nsymbols=\"$(env ", 13),
                (false, _) => (old, count + usize::from(count == 12)),
                (true, _) => (old, count),
            };
            let planted = match first {
                true => planted.to_owned(),
                false if old.starts_with("\"\nsymbols=") => "\"\n\nsymbols=\"$(env ".to_owned(),
                false => planted.to_owned(),
            };
            let changed = block.replacen(old, &planted, 1);
            assert_ne!(changed, block, "{old}");
            assert_eq!(sequenced(&changed, first), Err(run(opened, count)), "{old}");
        }
    }
    let seeded = r#"  seeded="$(mktemp -u "$kind/start-form.XXXXXX")""#;
    for (old, planted) in [
        (
            "closure=\n  mv -T \"$seeded\"",
            "closure=\n  sync\n  mv -T \"$seeded\"",
        ),
        (
            "    false; }\n  trap - EXIT\n",
            "    false; }\n  sync\n  trap - EXIT\n",
        ),
    ] {
        let changed = first.replacen(old, planted, 1);
        assert_ne!(changed, first, "{old}");
        assert_eq!(sequenced(&changed, true), Err(run(seeded, 18)), "{old}");
    }
    for (block, first) in [(first, true), (later, false)] {
        let line = "\nexec 8< /dev/fd/8\n";
        let changed = block.replacen(line, "\nexec 8< /dev/fd/8\r\n", 1);
        assert_ne!(changed, block);
        assert_eq!(
            sequenced(&changed, first),
            Err("the block holds a carriage return".to_owned()),
            "a carriage return ahead of a staging line's end"
        );
    }
    let helper = function(first, "configured");
    let moved = first.replacen(helper, "", 1).replacen(
        "  fresh \"$seeded\" 7\n",
        &format!("  fresh \"$seeded\" 7\n{helper}"),
        1,
    );
    assert_ne!(moved, first);
    assert_eq!(
        sequenced(&moved, true),
        Err(run(seeded, 18)),
        "the last helper's definition moved inside the seeding's run"
    );
    let early = first.replacen(
        "overlaid --ignored\n",
        "cargo fetch --locked \noverlaid --ignored\n",
        1,
    );
    let refused = sequenced(&early, true).unwrap_err();
    assert!(
        refused.starts_with("a Cargo command stands ahead"),
        "{refused}"
    );
    let listing = [TREE_LISTED_IN, "\n"].concat();
    let listing = listing.as_str();
    let filtered = "  compared=\"$(listing | grep -v -x -F 'a line')\"\n";
    let guarded = format!("{}\n{LISTED}\n", FILTERS[5]);
    let staged_ahead = format!(
        "{}\ncompared=\"$(sed -e 's/ child$//' <<<\"$compared\")\"\n{LISTED}\n",
        FILTERS[5]
    );
    let compared = format!("{LISTED}\n{COMPARE}\n");
    let staged_behind =
        format!("{LISTED}\ncompared=\"$(sed -e 's/ child$//' <<<\"$compared\")\"\n{COMPARE}\n");
    let by_name = "cmp - \"$kind/closure.txt\" <<<\"$compared\"";
    let digests = format!("{LOCKSUM}\n{LISTSUM}\n");
    let digests_by_name = concat!(
        hold!(),
        "\nlocksum=\"$(sha256sum < \"$kind/start-form.lock\")\"\n",
        "listsum=\"$(sha256sum < \"$kind/closure.txt\")\"\n",
    );
    let copy_by_name = "  (set -C; cat \"$kind/start-form.lock\" > Cargo.lock)";
    let further_by_name = "  listing | cmp - \"$kind/closure.txt\"\n";
    let further_read = format!("{TREE_LISTED_IN}\n{LISTED_IN}\n{COMPARE_IN}\n");
    let placed = "  mv -T \"$closure\" \"$kind/closure.txt\"; closure=\n  mv -T \"$seeded\" \"$kind/start-form.lock\" ||";
    let swapped = "  mv -T \"$seeded\" \"$kind/start-form.lock\"\n  mv -T \"$closure\" \"$kind/closure.txt\" ||";
    let made = "test -e \"$kind/start-form.lock\" || mkdir \"$kind\"\n";
    let edges = "-e normal,build,dev --prefix none -f '{p} {f}'";
    for (block, first, old, planted, refusal) in [
        (
            first,
            true,
            "closure.txt\"; closure=\n",
            "closure.txt\"\n",
            key,
        ),
        (later, false, "grep -v -x -F", "grep -v -F", key),
        (
            later,
            false,
            "v0.1.0 (proc-macro)",
            "v0.2.0 (proc-macro)",
            key,
        ),
        (
            later,
            false,
            "(crates/kept-threads) child'",
            "(crates/kept-threads) chile'",
            key,
        ),
        (
            later,
            false,
            "| LC_ALL=C command grep -v -x -F 'kept-threads",
            "| LC_ALL=C command grep -v -F 'kept-threads",
            key,
        ),
        (later, false, "'litrs v1.1.0'", "'litrs v1.1.1'", key),
        (
            later,
            false,
            "| LC_ALL=C command grep -v -x -F 'litrs",
            "| LC_ALL=C command grep -v -F 'litrs",
            key,
        ),
        (
            later,
            false,
            "| LC_ALL=C command grep -v -x -F 'litrs",
            "| LC_ALL=C command grep -v -x 'litrs",
            key,
        ),
        (later, false, &[FILTERS[2], "\n"].concat(), "", key),
        (
            later,
            false,
            "LC_ALL=C command grep -v -x -F 'unit-test-attribute",
            "LC_ALL=C grep -v -x -F 'unit-test-attribute",
            key,
        ),
        (
            later,
            false,
            "| LC_ALL=C command grep -v -x -F 'kept-threads",
            "| LC_ALL=C grep -v -x -F 'kept-threads",
            key,
        ),
        (
            later,
            false,
            "| LC_ALL=C command grep -v -x -F 'litrs",
            "| LC_ALL=C grep -v -x -F 'litrs",
            key,
        ),
        (
            later,
            false,
            "LC_ALL=C command grep -v -x -F 'unit-test-attribute",
            "command grep -v -x -F 'unit-test-attribute",
            key,
        ),
        (
            later,
            false,
            "| LC_ALL=C command grep -v -x -F 'kept-threads",
            "| command grep -v -x -F 'kept-threads",
            key,
        ),
        (
            later,
            false,
            "| LC_ALL=C command grep -v -x -F 'litrs",
            "| command grep -v -x -F 'litrs",
            key,
        ),
        (
            later,
            false,
            "  | LC_ALL=C command grep -v -x -F 'kept-threads",
            "  | cat \\\n  | LC_ALL=C command grep -v -x -F 'kept-threads",
            "a command stands between a filter",
        ),
        (
            later,
            false,
            "  | LC_ALL=C command grep -v -x -F 'litrs",
            "  | cat \\\n  | LC_ALL=C command grep -v -x -F 'litrs",
            "a command stands between a filter",
        ),
        (
            later,
            false,
            "\ncompared=\"$(LC_ALL=C command grep ",
            "\ngrep -v -x -F 'a line' <<<\"$listed\" > /dev/null\ncompared=\"$(LC_ALL=C command grep ",
            "a filter of the listing",
        ),
        (
            later,
            false,
            DEPENDS[1],
            "depends kept-threads 'libc v0.2.191,loom v0.7.2,quote v1.0.47'",
            key,
        ),
        (
            later,
            false,
            DEPENDS[1],
            "depends kept-threads 'libc loom'",
            key,
        ),
        (later, false, "depends unit-test-attribute ''\n", "", key),
        (
            later,
            false,
            "\nlocked\nconfigured \"$root\" \"$head\"\ntest ! -L",
            "\nconfigured \"$root\" \"$head\"\ntest ! -L",
            key,
        ),
        (
            later,
            false,
            "\nlocked\nconfigured \"$root\" \"$head\"\ntest ! -L",
            "\nlocked\ntest ! -L",
            key,
        ),
        (
            later,
            false,
            "\nlocked\nconfigured \"$root\" \"$head\"\nregular",
            "\nlocked\nregular",
            key,
        ),
        (
            later,
            false,
            "regular \"$kind/start-form.lock\" \"$kind/closure.txt\"\nlocksum=",
            "locksum=",
            key,
        ),
        (
            later,
            false,
            "\nregular \"$kind/start-form.lock\" \"$kind/closure.txt\"\ncompared=\"$(LC_ALL=C command grep ",
            "\ncompared=\"$(LC_ALL=C command grep ",
            key,
        ),
        (later, false, COMPARE, by_name, key),
        (
            later,
            false,
            COMPARE,
            concat!(hold!(), "\ncmp - \"$kind/closure.txt\" <<<\"$compared\""),
            key,
        ),
        (
            later,
            false,
            COMPARE,
            concat!("cmp - <(", tool!("listing \"$kind\""), ") <<<\"$compared\""),
            key,
        ),
        (
            later,
            false,
            COMPARE,
            "bash \"$root/scripts/tool.sh\" kind-receipt listing \"$kind\" | cmp - /dev/fd/3 3<<<\"$compared\"",
            key,
        ),
        (
            later,
            false,
            guarded.as_str(),
            [FILTERS[5], "\n"].concat().as_str(),
            key,
        ),
        (
            later,
            false,
            "\" || { echo \"no listing of this tree was taken\" >&2; false; }",
            "\" || true || { echo \"no listing of this tree was taken\" >&2; false; }",
            key,
        ),
        (later, false, digests.as_str(), digests_by_name, key),
        (first, true, digests.as_str(), digests_by_name, key),
        (
            first,
            true,
            HELD_COPY,
            "cmp Cargo.lock \"$kind/start-form.lock\"",
            key,
        ),
        (first, true, [HELD_COPY, "\n"].concat().as_str(), "", key),
        (
            first,
            true,
            [HELD_COPY, "\n"].concat().as_str(),
            [HELD_COPY, "\nsync\n"].concat().as_str(),
            "a command stands between the working copy's compare",
        ),
        (first, true, COPIED_IN, copy_by_name, key),
        (
            first,
            true,
            COPIED_IN,
            ["  ", hold!(), "\n", copy_by_name].concat().as_str(),
            key,
        ),
        (
            first,
            true,
            [COPIED_IN, "\n"].concat().as_str(),
            [COPIED_IN, "\n  sync\n"].concat().as_str(),
            "a command stands between the further tree's copy",
        ),
        (
            first,
            true,
            [TREE_LISTED_IN, "\n"].concat().as_str(),
            [TREE_LISTED_IN, "\n  sync\n"].concat().as_str(),
            "a command stands between the further tree's copy",
        ),
        (
            first,
            true,
            [LISTED_IN, "\n"].concat().as_str(),
            [LISTED_IN, "\n  sync\n"].concat().as_str(),
            "a command stands between the further tree's copy",
        ),
        (
            first,
            true,
            [COMPARE_IN, "\nelse\n"].concat().as_str(),
            [COMPARE_IN, "\n  sync\nelse\n"].concat().as_str(),
            "a command stands between the further tree's copy",
        ),
        (
            first,
            true,
            [LOCKSUM, "\n"].concat().as_str(),
            [LOCKSUM, "\nsync\n"].concat().as_str(),
            "a command stands between the 5 lines of the run that opens with `locksum=",
        ),
        (
            later,
            false,
            [LOCKSUM, "\n"].concat().as_str(),
            [LOCKSUM, "\nsync\n"].concat().as_str(),
            "a command stands between the 5 lines of the run that opens with `locksum=",
        ),
        (first, true, further_read.as_str(), further_by_name, key),
        (
            first,
            true,
            further_read.as_str(),
            ["  ", hold!(), "\n", further_by_name].concat().as_str(),
            key,
        ),
        (first, true, [LISTED_IN, "\n"].concat().as_str(), "", key),
        (
            first,
            true,
            "  test ! -e \"$kind.seed\" && ",
            "  : || ",
            key,
        ),
        (
            first,
            true,
            concat!("  ", hold!(), "\n  printf 'start-form.lock is seeded"),
            "  printf 'start-form.lock is seeded",
            key,
        ),
        (
            first,
            true,
            "  exec 7<&- 8<&-\n  env -u CARGO_RESOLVER_LOCKFILE_PATH bash \"$root/scripts/tool.sh\" kind-receipt seed ",
            "  exec 7<&- 8<&-\n  : ",
            key,
        ),
        (
            first,
            true,
            "kind-receipt seed \"$kind\" \"$head\" \"${whole%% *}\" \"${listed%% *}\"\n",
            "kind-receipt seed \"$kind\" \"$head\" \"$(sha256sum < \"$kind/start-form.lock\")\" \"${listed%% *}\"\n",
            key,
        ),
        (
            first,
            true,
            "\n  env -u CARGO_RESOLVER_LOCKFILE_PATH bash \"$root/scripts/tool.sh\" kind-receipt check \"$kind\"\n",
            "\n  bash \"$root/scripts/tool.sh\" kind-receipt check \"$kind\"\n",
            key,
        ),
        (
            first,
            true,
            "  listed=\"$(listing | tee /dev/fd/8 | sha256sum)\"\n",
            "  listing >| \"$closure\"\n  listed=\"$(sha256sum < \"$closure\")\"\n",
            key,
        ),
        (
            first,
            true,
            "  listed=\"$(listing | tee /dev/fd/8 | sha256sum)\"\n",
            "  listed=\"$(listing | tee \"$closure\" | sha256sum)\"\n",
            key,
        ),
        (
            first,
            true,
            "  set -C; mask=\"$(umask)\"; umask 077; exec 8> \"$closure\"; umask \"$mask\"; set +C\n",
            "",
            key,
        ),
        (
            first,
            true,
            "  set -C; mask=\"$(umask)\"; umask 077; exec 7> \"$seeded\"; umask \"$mask\"; set +C\n",
            "",
            key,
        ),
        (
            first,
            true,
            "  set -C; mask=\"$(umask)\"; umask 077; exec 7> \"$seeded\"; umask \"$mask\"; set +C\n",
            "  exec 7< \"$seeded\"\n",
            key,
        ),
        (
            first,
            true,
            "  exec 7<&- 8<&-\n",
            "  chmod 0644 \"$seeded\"\n  exec 7<&- 8<&-\n",
            "a command stands between",
        ),
        (first, true, "  fresh \"$seeded\" 7\n", "", key),
        (
            first,
            true,
            "  cp Cargo.lock /dev/fd/7\n",
            "  cp Cargo.lock \"$seeded\"\n",
            key,
        ),
        (
            first,
            true,
            "  chmod 0644 /dev/fd/7 /dev/fd/8\n",
            "  chmod 0644 \"$seeded\" \"$closure\"\n",
            key,
        ),
        (
            first,
            true,
            "  trap - EXIT\n  exec 7<&- 8<&-\n",
            "  exec 7<&- 8<&-\n  trap - EXIT\n",
            key,
        ),
        (first, true, "  fresh \"$closure\" 8\n", "", key),
        (first, true, "\nshopt -u nocasematch\n", "\n", key),
        (later, false, "\nshopt -u nocasematch\n", "\n", key),
        (
            later,
            false,
            edges,
            "-e normal,build --prefix none -f '{p} {f}'",
            key,
        ),
        (first, true, "  adapted\n", "", key),
        (
            first,
            true,
            "overlaid --ignored\nconfigured \"$tree\" \"$start\"\n",
            "overlaid --ignored\n",
            key,
        ),
        (
            first,
            true,
            "overlaid\nconfigured \"$tree\" \"$start\"\n",
            "overlaid\n",
            key,
        ),
        (
            first,
            true,
            "overlaid\nconfigured \"$tree\" \"$start\"\n",
            "overlaid\nconfigured \"$root\" \"$head\"\n",
            key,
        ),
        (
            first,
            true,
            COPIED_IN,
            concat!("  ", tool!("lock \"$kind\" > Cargo.lock")),
            key,
        ),
        (
            first,
            true,
            COPIED_IN,
            "  (set -C; bash \"$root/scripts/tool.sh\" kind-receipt lock \"$kind\" > Cargo.lock)",
            key,
        ),
        (
            first,
            true,
            "  (set -C; git -C \"$root\" cat-file blob",
            "  (git -C \"$root\" cat-file blob",
            key,
        ),
        (first, true, made, "mkdir -p \"$kind\"\n", key),
        (first, true, placed, swapped, key),
        (
            first,
            true,
            "  trap 'owned \"$seeded\" \"$sown\" || seeded=; ",
            "  : 'owned \"$seeded\" \"$sown\" || seeded=; ",
            key,
        ),
        (
            first,
            true,
            "owned \"$seeded\" \"$sown\" || seeded=; owned ",
            "owned ",
            key,
        ),
        (
            first,
            true,
            "owned \"$closure\" \"$noted\" || closure=; rm ",
            "rm ",
            key,
        ),
        (
            first,
            true,
            "  test ! -f /dev/fd/7 || sown=\"$(stat -L -c %d:%i /dev/fd/7)\"\n",
            "",
            key,
        ),
        (
            first,
            true,
            "  test ! -f /dev/fd/8 || noted=\"$(stat -L -c %d:%i /dev/fd/8)\"\n",
            "",
            key,
        ),
        (
            first,
            true,
            "    if owned \"$kind/start-form.lock\" \"$sown\"; test \"$?\" = 1 && owned ",
            "    if owned ",
            key,
        ),
        (first, true, " sown= noted=\n", "\n", key),
        (
            first,
            true,
            " seeded closure sown noted \\\n",
            " seeded closure \\\n",
            key,
        ),
        (
            first,
            true,
            "test ! -f /dev/fd/6 || filed=\"$(stat -L -c %d:%i /dev/fd/6)\"\n",
            "",
            key,
        ),
        (
            later,
            false,
            "test ! -f /dev/fd/6 || filed=\"$(stat -L -c %d:%i /dev/fd/6)\"\n",
            "",
            key,
        ),
        (
            first,
            true,
            "test ! -f /dev/fd/5 || tallied=\"$(stat -L -c %d:%i /dev/fd/5)\"\n",
            "",
            key,
        ),
        (
            later,
            false,
            "test ! -f /dev/fd/5 || tallied=\"$(stat -L -c %d:%i /dev/fd/5)\"\n",
            "",
            key,
        ),
        (first, true, " filed= tallied=\n", "\n", key),
        (
            later,
            false,
            " aside filed tallied \\\n",
            " aside \\\n",
            key,
        ),
        (
            later,
            false,
            guarded.as_str(),
            staged_ahead.as_str(),
            "a command stands between a filter",
        ),
        (
            later,
            false,
            compared.as_str(),
            staged_behind.as_str(),
            "a command stands between a filter",
        ),
        (
            later,
            false,
            "visit')\"\n",
            "visit' | sed -e 's/ child$//')\"\n",
            key,
        ),
        (first, true, listing, filtered, key),
        (
            first,
            true,
            [LISTED_IN, "\n"].concat().as_str(),
            [
                LISTED_IN,
                "\n  compared=\"$(grep -v -x -F 'a line' <<<\"$compared\")\"\n",
            ]
            .concat()
            .as_str(),
            "a filter of the listing",
        ),
        (
            first,
            true,
            "$(CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1 cargo test --locked -p kestrike --lib --release --no-run",
            "$(cargo test --locked -p kestrike --lib --release --no-run",
            key,
        ),
        (
            first,
            true,
            "\nCARGO_PROFILE_RELEASE_CODEGEN_UNITS=1 cargo test --locked -p kestrike --lib --release -- ",
            "\ncargo test --locked -p kestrike --lib --release -- ",
            key,
        ),
        (
            first,
            true,
            "shipped CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1 cargo",
            "shipped cargo",
            key,
        ),
        (
            first,
            true,
            "$(CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1 cargo build",
            "$(cargo build",
            key,
        ),
        (
            later,
            false,
            "$(cargo build",
            "$(CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1 cargo build",
            key,
        ),
    ] {
        let changed = block.replacen(old, planted, 1);
        assert_ne!(changed, block, "{old}");
        let refused = sequenced(&changed, first).unwrap_err();
        assert!(refused.starts_with(refusal), "{old}: {refused}");
    }
    for (filter, name) in FILTERS[3..].iter().zip(["proc-macro2", "quote", "syn"]) {
        let held = format!("  | LC_ALL=C command grep -v -x -F '{name} v");
        let between = "a command stands between a filter";
        for (old, planted, refusal) in [
            ([filter, "\n"].concat(), String::new(), key),
            (held.clone(), held.replacen(" -x", "", 1), key),
            (held.clone(), held.replacen(" -F", "", 1), key),
            (held.clone(), held.replacen(" command", "", 1), key),
            (held.clone(), held.replacen(" LC_ALL=C", "", 1), key),
            (held.clone(), format!("  | cat \\\n{held}"), between),
        ] {
            let changed = later.replacen(&old, &planted, 1);
            assert_ne!(changed, later, "{old}");
            let refused = sequenced(&changed, false).unwrap_err();
            assert!(refused.starts_with(refusal), "{planted}: {refused}");
        }
    }
    for name in [
        "built",
        "compiler",
        "bound",
        "clean",
        "reads",
        "plain",
        "regular",
        "fresh",
        "owned",
        "configured",
    ] {
        assert_eq!(function(first, name), function(later, name), "{name}");
    }
    assert_ne!(
        function(first, "undo"),
        function(later, "undo"),
        "a later build keeps no earlier copy to put back"
    );
    let lane = "\nlane=\"$(";
    for (block, first) in [(first, true), (later, false)] {
        let second = block.replacen(lane, "\nunits() {\n  cat\n}\nlane=\"$(", 1);
        assert_ne!(second, block);
        assert_eq!(
            defined(&second, "units"),
            Err("the block holds 2 opening lines of units".to_owned())
        );
        let separated = "\n:; units() {\n  return 1\n}\nlane=\"$(";
        let hidden = block.replacen(lane, separated, 1);
        assert_ne!(hidden, block);
        assert_eq!(
            defined(&hidden, "units"),
            Err("the block defines units 2 times".to_owned())
        );
        let shown = commands(&hidden);
        let kept = [":; units() {", "  return 1", "}"].map(|line| shown.contains(&line));
        assert_eq!(kept, [true; 3], "a definition behind a command separator");
        for (row, planted, refusal) in [
            (
                "a second units ahead of the lane build",
                "\nunits() {\n  cat\n}\nlane=\"$(",
                "the block defines units 2 times",
            ),
            (
                "a second units on one line",
                "\nunits() { cat; }\nlane=\"$(",
                "the block defines units 2 times",
            ),
            (
                "a second units behind a blank and with a space",
                "\n  units () { cat; }\nlane=\"$(",
                "the block defines units 2 times",
            ),
            (
                "a second units by the keyword",
                "\nfunction units { cat; }\nlane=\"$(",
                "the block holds the function keyword",
            ),
            (
                "a second units by the keyword and a tab",
                "\nfunction\tunits { cat; }\nlane=\"$(",
                "the block holds the function keyword",
            ),
            (
                "a second units by the keyword behind a command separator",
                "\n:; function units { cat; }\nlane=\"$(",
                "the block holds the function keyword",
            ),
            (
                "a second units behind a command separator",
                "\n:; units() { return 1; }\nlane=\"$(",
                "the block defines units 2 times",
            ),
            (
                "a second units behind a command separator on three lines",
                separated,
                "the block defines units 2 times",
            ),
            (
                "a second units behind a brace",
                "\n{ units() { return 1; }; }\nlane=\"$(",
                "the block defines units 2 times",
            ),
            (
                "a function of another name on one line",
                "\ncargo() { true; }\nlane=\"$(",
                "the block defines a function outside an opening line: cargo() { true; }",
            ),
            (
                "a function of another name in the opening form",
                "\ncargo() {\n  true\n}\nlane=\"$(",
                if first {
                    "the block defines the functions [\"built\", \"units\", \"compiler\", \"bound\", \"clean\", \"overlaid\", \"packages\", \"adapted\", \"listing\", \"reads\", \"unarmed\", \"plain\", \"regular\", \"fresh\", \"owned\", \"undo\", \"configured\", \"cargo\"]"
                } else {
                    "the block defines the functions [\"built\", \"units\", \"compiler\", \"bound\", \"clean\", \"reads\", \"unarmed\", \"plain\", \"regular\", \"fresh\", \"owned\", \"undo\", \"emitted\", \"depends\", \"locked\", \"configured\", \"cargo\"]"
                },
            ),
        ] {
            let changed = block.replacen(lane, planted, 1);
            assert_ne!(changed, block, "{row}");
            assert_eq!(sequenced(&changed, first), Err(refusal.to_owned()), "{row}");
        }
    }
    let tail = |block: &'static str| &block[block.find("\nlane=\"$(").expect("the lane build")..];
    let second = "overlaid\nconfigured \"$tree\" \"$start\"\n";
    let copy = [HELD_COPY, "\n"].concat();
    let copy = copy.as_str();
    let same = [SAME_LOCK, "\n"].concat();
    let same = same.as_str();
    assert_eq!(tail(first).matches(LISTING).count(), 1);
    assert_eq!(tail(first).matches(second).count(), 1);
    assert_eq!(tail(first).matches(copy).count(), 1);
    assert_eq!(tail(first).matches(same).count(), 1);
    assert_eq!(tail(later).matches(same).count(), 0);
    let own = "\nlocked\nconfigured \"$root\" \"$head\"\n";
    assert_eq!(tail(later).matches(own).count(), 1);
    assert_eq!(tail(first).matches(UNITS).count(), 4);
    let folded = (tail(first).replacen(LISTING, "", 1).replacen(second, "", 1))
        .replacen(copy, "", 1)
        .replacen(same, "", 1)
        .replace("$start-$head", "$head-$head")
        .replace(UNITS, "")
        .replacen(" --lib -- storage::", " --test cell_unit -- storage::", 1)
        .replacen(" --lib --release -- ", " --test cell_unit --release -- ", 1);
    let own_tail = tail(later).replacen(own, "\n", 1);
    let part = |text: &str, from: &str, to: &str| {
        let at = text.find(from).unwrap_or_else(|| panic!("{from}"));
        let end = at + text[at..].find(to).unwrap_or_else(|| panic!("{to}"));
        text[at..end].to_owned()
    };
    let builds = |text: &str, measure: &str| part(text, "\nlane=\"$(", measure);
    assert_eq!(
        builds(&folded, "\ncompiler\n"),
        builds(&own_tail, "\ncargo clean "),
        "the two test builds and their probes"
    );
    let binders = |text: &str| part(text, "\nbinder=\"$(", "\nplain \"$copy\" ");
    assert_eq!(
        binders(&folded),
        binders(&own_tail),
        "the binder's build, the second read and the digests"
    );
    let checks = |block: &str, name: &str, keys: &[&str]| {
        let body = function(block, name).lines();
        let found: Vec<&str> = body.filter(|line| keys.contains(line)).collect();
        assert_eq!(found, keys, "{name}");
    };
    checks(
        first,
        "clean",
        &[
            "clean() {",
            "  local status marked",
            r#"  status="$(git -C "$1" status --porcelain --untracked-files=all)" || return 1"#,
            r#"  marked="$(git -C "$1" ls-files -v | awk '!/^H /')" || return 1"#,
            r#"  test -z "$status$marked" || {"#,
            r#"    { printf 'clean: %s reads\n' "$1"; printf '%s\n' ${status:+"$status"} ${marked:+"$marked"}; } >&2"#,
            "    return 1; }",
            r#"  test "$(git -C "$1" rev-parse HEAD)" = "$head""#,
            "}",
        ],
    );
    assert_eq!(function(first, "clean").lines().count(), 9);
    checks(
        first,
        "overlaid",
        &[
            "overlaid() {",
            "  local entry path blob marked found wanted",
            r#"  test "$(git -C "$tree" rev-parse HEAD)" = "$start" || return 1"#,
            r#"  marked="$(git -C "$tree" ls-files -v | awk '!/^H /')" || return 1"#,
            r#"  test -z "$marked" || { printf 'clean: %s reads\n%s\n' "$tree" "$marked" >&2; return 1; }"#,
            "  git -C \"$root\" ls-tree -r -z \"$head\" -- \"${overlay[@]}\" | while IFS= read -r -d '' entry; do",
            "    path=\"${entry#*$'\\t'}\" blob=\"${entry%%$'\\t'*}\"",
            "    blob=\"${blob##* }\"",
            "    test \"$path\" != \"$cell/binding.rs\" || blob=\"$(git -C \"$root\" rev-parse \"$head:$cell/binding_start.rs\")\"",
            r#"    test -f "$tree/$path" && test ! -L "$tree/$path" || exit 1"#,
            r#"    test "$(git hash-object --no-filters -- "$tree/$path")" = "$blob" || exit 1; done || return 1"#,
            "  found=\"$(git -C \"$tree\" status --porcelain -z --untracked-files=all \"$@\" | LC_ALL=C sort -z \\",
            "    | sha256sum)\" || return 1",
            "  wanted=\"$({ printf ' M %s\\0' \"$parent\" \"$volume/helpers.rs\" \"$volume/mod.rs\" \"$volume/warm.rs\" \"$volume/warm_cycle_tests.rs\"",
            "      git -C \"$root\" ls-tree -r -z --name-only \"$head\" -- \"${overlay[@]}\" | sed -z 's/^/?? /'; } \\",
            "    | LC_ALL=C sort -z | sha256sum)\" || return 1",
            r#"  test "$found" = "$wanted" || {"#,
            r#"    git -C "$tree" status --porcelain --untracked-files=all "$@" >&2; return 1; }"#,
            "  sha256sum --quiet -c <<EOF",
            "EOF",
            "}",
        ],
    );
    assert_eq!(function(first, "overlaid").lines().count(), 26);
    assert_eq!(function(first, "overlaid").matches("<(").count(), 0);
    let digest = |line: &&str| {
        (line.get(..64)).is_some_and(|digest| digest.bytes().all(|b| b.is_ascii_hexdigit()))
    };
    let stated: Vec<&str> = (function(first, "overlaid").lines().filter(digest))
        .map(|line| &line[64..])
        .collect();
    let files = [
        "  $tree/$parent",
        "  $tree/$volume/warm_cycle_tests.rs",
        "  $tree/$volume/warm.rs",
        "  $tree/$volume/helpers.rs",
        "  $tree/$volume/mod.rs",
    ];
    assert_eq!(stated, files);
    checks(
        first,
        "packages",
        &[
            "packages() {",
            "  LC_ALL=C awk '/\\r/ || !(/^\\[\\[package\\]\\]$/ || /^(name|version|source|checksum) = \"[^\"]*\"$/ ||",
            "      /^dependencies = \\[$/ || /^ \"[^\"]*\",$/ || /^\\]$/ || /^version = [0-9]+$/ || /^#/ || /^$/) {",
            r#"      print "packages: line " NR " stands outside the forms Cargo writes" > "/dev/stderr"; bad = 1; exit }"#,
            r#"    /^\[\[package\]\]$/ { if (n != "") print n, v, s, c; n = v = s = c = "" }"#,
            r#"    $1 == "name" { n = $3 } $1 == "version" { v = $3 } $1 == "source" { s = $3 } $1 == "checksum" { c = $3 }"#,
            r#"    END { if (bad) exit 1; if (n != "") print n, v, s, c }' | LC_ALL=C sort"#,
            "}",
        ],
    );
    assert_eq!(function(first, "packages").lines().count(), 8);
    checks(
        first,
        "adapted",
        &[
            "adapted() {",
            "  local tracked own change other rows added",
            r#"  tracked="$(git -C "$root" cat-file blob "$head:Cargo.lock" | packages)" || return 1"#,
            r#"  own="$(packages < Cargo.lock)" || return 1"#,
            r#"  change="$({ command diff /dev/fd/3 /dev/fd/4 || test "$?" = 1; } 3<<<"$tracked" 4<<<"$own" && echo closed)" || return 1"#,
            r#"  test "${change##*$'\n'}" = closed || return 1; change="${change%closed}"; change="${change%$'\n'}""#,
            r#"  other="$({ LC_ALL=C command grep -c -v -E -e '^[0-9]+(,[0-9]+)?[acd][0-9]+(,[0-9]+)?$' -e '^[<>] ' -e '^---$' -e '^$' \"#,
            r#"    || test "$?" = 1; } <<<"$change" && echo closed)" || return 1"#,
            r#"  test "$other" = 0$'\n'closed || return 1"#,
            r#"  rows="$({ LC_ALL=C command grep '^[<>]' || test "$?" = 1; } <<<"$change" && echo closed)" || return 1"#,
            r#"  test "${rows##*$'\n'}" = closed || return 1; rows="${rows%closed}"; rows="${rows%$'\n'}""#,
            r#"  test "$tracked" = "$own" || test -n "$rows" || return 1"#,
            r#"  printf 'adapted: packages left out (<) and packages added or moved (>):\n%s\n' "$rows" >&2"#,
            r#"  added="$({ LC_ALL=C command grep -c '^>' || test "$?" = 1; } <<<"$rows" && echo closed)" || return 1"#,
            r#"  test -n "$own" && test "$added" = 0$'\n'closed"#,
            "}",
        ],
    );
    assert_eq!(function(first, "adapted").lines().count(), 16);
    checks(
        later,
        "depends",
        &[
            "depends() {",
            "  local found",
            r#"  test -n "$listed" || return 1"#,
            r#"  case $'\n'"$listed" in *$'\n'"$1 v"*) ;; *) return 0 ;; esac"#,
            "  found=\"$(cargo tree --locked -p \"$1\" -e normal,build,dev --target all --all-features --depth 1 \\",
            "    --prefix none -f '{p}' | sed -e 1d -e 's/ (\\*)$//' | LC_ALL=C sort -u | paste -s -d ',')\" || return 1",
            r#"  test "$found" = "$2" || {"#,
            r#"    printf 'depends: Cargo resolves %s with the dependencies: %s\n' "$1" "$found" >&2"#,
            "    return 1; }",
            "}",
        ],
    );
    assert_eq!(function(later, "depends").lines().count(), 10);
    checks(
        later,
        "locked",
        &[
            "locked() {",
            "  local blob",
            "  test -f Cargo.lock && test ! -L Cargo.lock || return 1",
            r#"  blob="$(git rev-parse --verify "$head:Cargo.lock")" || return 1"#,
            r#"  test "$(git hash-object --no-filters Cargo.lock)" = "$blob""#,
            "}",
        ],
    );
    assert_eq!(function(later, "locked").lines().count(), 6);
    checks(
        later,
        "configured",
        &[
            "configured() {",
            "  local blob",
            r#"  test ! -e "$1/.cargo/config" && test ! -L "$1/.cargo/config" || {"#,
            r#"    printf 'clean: %s reads\n.cargo/config\n' "$1" >&2; return 1; }"#,
            "  test -f \"$1/.cargo/config.toml\" && test ! -L \"$1/.cargo/config.toml\" \\",
            "    && blob=\"$(git -C \"$1\" rev-parse --verify \"$2:.cargo/config.toml\")\" \\",
            "    && test \"$(git hash-object --no-filters -- \"$1/.cargo/config.toml\")\" = \"$blob\" || {",
            r#"    printf 'clean: %s reads\n.cargo/config.toml, not the blob of %s\n' "$1" "$2" >&2; return 1; }"#,
            "  LC_ALL=C awk '/include/ || /\\\\/ || (NR == 1 && /^\\357\\273\\277/) { held = 1 } END { exit held }' \"$1/.cargo/config.toml\" || {",
            r#"    printf 'clean: %s reads\n.cargo/config.toml, which holds include, a backslash or a byte order mark\n' "$1" >&2; return 1; }"#,
            "}",
        ],
    );
    assert_eq!(function(later, "configured").lines().count(), 11);
    checks(
        later,
        "compiler",
        &[
            "compiler() {",
            "  local said found",
            r#"  said="$(cargo --locked --explain E0000 2>&1 || :; printf x)""#,
            "  program=\"${said#*\"error: process didn't exit successfully: \\`\"}\"",
            "  found=\"${program%\" --explain E0000\\` (exit status: 1)\"$'\\n'x}\"",
            r#"  test "$program" != "$said" && test "$found" != "$program" || {"#,
            r#"    printf 'compiler: Cargo states no command of its compiler in the form this block reads:\n%s\n' "${said%x}" >&2; return 1; }"#,
            r#"  program="$found""#,
            r#"  awk 'BEGIN { exit ARGV[1] ~ /[\001-\037\177]/ }' "$program" || {"#,
            r#"    printf 'compiler: the program that Cargo runs as its compiler holds a control character: %q\n' "$program" >&2; return 1; }"#,
            "  found=\"$(type -P -- \"$program\" && printf x)\" && found=\"$(realpath -e -- \"${found%$'\\n'x}\" && printf x)\" || {",
            r#"    printf 'compiler: no program resolves from the one that Cargo runs as its compiler: %q\n' "$program" >&2; return 1; }"#,
            "  found=\"${found%$'\\n'x}\"",
            r#"  awk 'BEGIN { exit ARGV[1] ~ /[\001-\037\177]/ }' "$found" || {"#,
            r#"    printf 'compiler: the resolved path of the program that Cargo runs as its compiler holds a control character: %q\n' "$found" >&2; return 1; }"#,
            r#"  printf 'compiler: Cargo runs %s, which resolves to %s\n' "$program" "$found" >&2"#,
            "}",
        ],
    );
    assert_eq!(function(later, "compiler").lines().count(), 17);
    assert_eq!(first.matches("configured").count(), 3);
    assert_eq!(later.matches("configured").count(), 3);
    checks(
        first,
        "reads",
        &[
            "reads() {",
            r#"  local want="$1" file="$2" text code=0 line"#,
            "  text=\"$(timeout -k 5 300 bash -c 'set -o pipefail; \"$1\" --ignored --exact \"$2\" 2>&1 | head -c 65536 | tr \"\\0\" \"\\001\"' \\",
            "      reads \"$file\" \"$probe\"",
            "    code=$?; printf x; exit \"$code\")\" || code=$?",
            r#"  text="${text%x}""#,
            r#"  printf '%s\nexit %s\n' "$text" "$code" >&2"#,
            r#"  test "$code" = "$want" || return 1"#,
            r#"  test "$(printf '%s' "$text" | wc -c)" -lt 65536 || return 1"#,
            r#"  test "$(grep -c '^test result: ' <<<"$text")" = 1 || return 1"#,
            "  shift 2",
            r#"  for line; do grep -qx -- "$line" <<<"$text" || return 1; done"#,
            "}",
        ],
    );
    assert_eq!(function(first, "reads").lines().count(), 13);
    checks(
        first,
        "plain",
        &[
            "plain() {",
            "  local name",
            "  for name; do",
            r#"    test ! -L "$name" && { test ! -e "$name" || test -f "$name"; } || return 1"#,
            "  done",
            "}",
        ],
    );
    checks(
        first,
        "regular",
        &[
            "regular() {",
            "  local name",
            r#"  for name; do test -f "$name" && test ! -L "$name" || return 1; done"#,
            "}",
        ],
    );
    checks(
        first,
        "owned",
        &[
            "owned() {",
            "  local found",
            r#"  test -n "$2" || return 1"#,
            r#"  if found="$(stat -c %d:%i -- "$1" 2>/dev/null)"; then"#,
            r#"    test "$found" = "$2" || return 1"#,
            "    return 0",
            "  fi",
            r#"  found="$(find "${1%/*}/" -mindepth 1 -maxdepth 1 -name "${1##*/}" -printf x)" && test -z "$found" || return 2"#,
            "  return 1",
            "}",
        ],
    );
    checks(
        first,
        "undo",
        &[
            "undo() {",
            "  local copy_read=0 kept_read=0",
            r#"  owned "$copy" "$made" || copy_read=$?"#,
            r#"  owned "$kept" "$mated" || kept_read=$?"#,
            r#"  if test "$copy_read:$kept_read" = 0:1; then"#,
            r#"    if test -z "$aside"; then rm -f -- "$copy" || :"#,
            r#"    elif owned "$earlier" "$aside"; then mv -f -T "$earlier" "$copy" || :; fi"#,
            "    earlier=",
            "  fi",
            r#"  case "$copy_read:$kept_read" in *2*) earlier= ;; esac"#,
            r#"  owned "$earlier" "$aside" || earlier="#,
            r#"  owned "$staged" "$made" || staged="#,
            r#"  owned "$paired" "$mated" || paired="#,
            r#"  owned "$summed" "$filed" || summed="#,
            r#"  owned "$counted" "$tallied" || counted="#,
            r#"  rm -f -- ${staged:+"$staged"} ${paired:+"$paired"} ${earlier:+"$earlier"} ${summed:+"$summed"} ${counted:+"$counted"}"#,
            "}",
        ],
    );
    checks(
        first,
        "fresh",
        &[
            "fresh() {",
            r#"  test -f "/dev/fd/$2" && test "$(stat -c %d:%i:%h:%s -- "$1"):600" = "$(stat -L -c %d:%i:1:0:%a "/dev/fd/$2")" || {"#,
            r#"    printf '%s is not the file this block staged\n' "$1" >&2; return 1; }"#,
            "}",
        ],
    );
    for (name, count) in [
        ("plain", 6),
        ("regular", 4),
        ("fresh", 4),
        ("owned", 10),
        ("undo", 17),
    ] {
        assert_eq!(function(first, name).lines().count(), count, "{name}");
    }
    let recipe = include_str!("start-commit-recipe.md");
    assert_eq!(worded(recipe), Ok(()));
    for sentence in PLACED {
        let flat = recipe.split_whitespace().collect::<Vec<_>>().join(" ");
        let out = flat.replacen(sentence, "", 1);
        assert_ne!(out, flat, "{sentence}");
        assert!(worded(&out).is_err(), "{sentence}");
        assert!(worded(&format!("{flat} {sentence}")).is_err(), "{sentence}");
    }
    let read: Vec<&str> = reader().lines().collect();
    let wanted = [
        "(",
        "trap '' PIPE XFSZ",
        "set -e -o pipefail",
        "shopt -u nocasematch",
        r#"set -- "$kind" "$trees" "$into" "$receipt" IFS kind trees into receipt measure binder pair name rows given held names root made mated mask start symbols verdict"#,
        r#"unset -n "${@:5}""#,
        r#"unset -v "${@:5}""#,
        r#"test -z "$(declare -p "${@:5}" 2>/dev/null)" || { echo "a calling scope declares a name this block sets" >&2; false; }"#,
        r#"kind="$1" trees="$2" into="$3" receipt="$4""#,
        r#"test -f scripts/tool.sh && test ! -L scripts/tool.sh || { echo "the block runs from the root of a checkout, where scripts/tool.sh stands" >&2; false; }"#,
        r#"names="$(git rev-parse --local-env-vars)""#,
        r#"test -n "$names""#,
        "for name in $names; do",
        r#"  test -z "${!name+set}" || { printf 'the environment sets %s\n' "$name" >&2; false; }"#,
        "done",
        "unset -v GIT_NO_REPLACE_OBJECTS",
        REPLACING,
        "export GIT_NO_REPLACE_OBJECTS=1",
        r#"root="$(pwd -P)""#,
        r#"test "$(git rev-parse --show-toplevel)" = "$root" || { echo "the block's working directory is not the top level of a checkout" >&2; false; }"#,
        r#"names="$(git status --porcelain --untracked-files=all && git ls-files -v | awk '!/^H /')""#,
        r#"test -z "$names" || { printf 'the checkout reads\n%s\n' "$names" >&2; false; }"#,
        r#"test ! -L "$root/target" || { echo "target is a link in $root" >&2; false; }"#,
        r#"while kind="${kind%"${kind##*[!/]}"}"; [[ "$kind" == */. ]]; do kind="${kind%.}"; done"#,
        r#"while into="${into%"${into##*[!/]}"}"; [[ "$into" == */. ]]; do into="${into%.}"; done"#,
        r#"test -n "$kind"; test -n "$into"; test -n "$receipt""#,
        r#"[[ "$trees" =~ ^[0123456789abcdef]{40}([0123456789abcdef]{24})?-[0123456789abcdef]{40}([0123456789abcdef]{24})?$ ]] || {"#,
        r#"  echo "trees is not two object ids joined by -" >&2; false; }"#,
        r#"case "$into" in /*) ;; *) into="./$into" ;; esac"#,
        r#"test ! -L "$into""#,
        "into=\"$(cd -P -- \"$into\" && pwd -P && echo x)\"; into=\"${into%$'\\n'x}\"",
        r#"test ! -L "$kind"; test -d "$kind"; test -d "$into""#,
        r#"case "$receipt" in /*) ;; *) receipt="./$receipt" ;; esac"#,
        "given=\"$(realpath -e -- \"${receipt%/*}/\" && echo x)\"; given=\"${given%$'\\n'x}\"",
        r#"receipt="$given/${receipt##*/}""#,
        r#"test -f "$receipt" && test ! -L "$receipt" || { printf '%s is no regular file\n' "$receipt" >&2; false; }"#,
        "held=\"$(realpath -e -- \"$kind\" && echo x)\"; held=\"${held%$'\\n'x}\"",
        r#"case "$given/" in "$held"/*) printf '%s stands in %s\n' "$receipt" "$kind" >&2; false ;; esac"#,
        r#"measure="measure-$trees" binder="bind-$trees" pair="pair-$trees.sha256""#,
        r#"for name in "$measure" "$binder"; do test ! -e "$into/$name"; test ! -L "$into/$name"; done"#,
        r#"test -f "$held/.publish.lock"; test ! -L "$held/.publish.lock""#,
        r#"exec 9< "$held/.publish.lock""#,
        r#"flock -n -s 9 || { echo "a run holds $kind" >&2; false; }"#,
        r#"(umask u=rwx; env -u CARGO_RESOLVER_LOCKFILE_PATH bash "$root/scripts/tool.sh" kind-receipt check "$held")"#,
        r#"for name in "$pair" "$measure" "$binder"; do"#,
        r#"  test -f "$held/$name" && test ! -L "$held/$name" || { printf '%s is no regular file\n' "$held/$name" >&2; false; }"#,
        "done",
        r#"test -f "$held/$measure.units" && test ! -L "$held/$measure.units" || {"#,
        r#"  printf '%s does not hold the digest of %s and the count 1\n' "$held/$measure.units" "$into/$measure" >&2; false; }"#,
        "start=a6887b8829ef52ac6262eb9e3ec8a1675a2bddf3",
        "symbols= verdict=",
        r#"if test "${trees%%-*}" != "$start"; then"#,
        r#"  symbols="$held/$measure.symbols""#,
        r#"  test -f "$symbols" && test ! -L "$symbols" || {"#,
        r#"    printf '%s does not hold the digest of %s and the verdict passed\n' "$symbols" "$into/$measure" >&2; false; }"#,
        "fi",
        r#"rows="$(head -c 4096 -- "$held/$pair" | tr '\0' '\001' && printf x)""#,
        r#"name="$(printf '%s' "$rows" | wc -c)""#,
        r#"test "$name" -le 4096 || { printf '%s reaches the bound of 4096 bytes\n' "$held/$pair" >&2; false; }"#,
        r#"case "$rows" in *$'\001'*) printf '%s holds a NUL or a byte of value 1\n' "$held/$pair" >&2; false ;; esac"#,
        r#"rows="$(printf '%s' "${rows%x}")""#,
        "name=\"$(sed -e 's/^[0123456789abcdef]\\{64\\}  //' -e t -e 's/^/!/' <<<\"$rows\")\"",
        "test \"$name\" = \"$measure\"$'\\n'\"$binder\"",
        "test -z \"$symbols\" || verdict=\"${rows%% *}  passed\"$'\\n'",
        r#"given="$(head -c 4096 -- "$receipt" | tr '\0' '\001' && printf x)""#,
        "test \"$given\" = \"trees $trees\"$'\\n'\"$rows\"$'\\n'\"${rows%% *}  codegen-units=1\"$'\\n'\"$verdict\"x || {",
        r#"  printf '%s is not the receipt of %s\n' "$receipt" "$held/$pair" >&2; false; }"#,
        "owned() {",
        "  local found",
        r#"  test -n "$2" || return 1"#,
        r#"  if found="$(stat -c %d:%i -- "$1" 2>/dev/null)"; then"#,
        r#"    test "$found" = "$2" || return 1"#,
        "    return 0",
        "  fi",
        r#"  found="$(find "${1%/*}/" -mindepth 1 -maxdepth 1 -name "${1##*/}" -printf x)" && test -z "$found" || return 2"#,
        "  return 1",
        "}",
        "dropped() {",
        r#"  if owned "$into/$measure" "$made"; then rm -f -- "$into/$measure"; fi"#,
        r#"  if owned "$into/$binder" "$mated"; then rm -f -- "$into/$binder"; fi"#,
        "}",
        r#"made= mated= mask="$(umask)""#,
        "set -C; umask 077",
        r#"exec 7> "$into/$measure""#,
        r#"test -f /dev/fd/7 && made="$(stat -L -c %d:%i /dev/fd/7)" || false"#,
        r#"exec 8> "$into/$binder" || { dropped; false; }"#,
        r#"umask "$mask"; set +C"#,
        "test -f /dev/fd/8 && mated=\"$(stat -L -c %d:%i /dev/fd/8)\" && test \"$(stat -L -c %a /dev/fd/7 /dev/fd/8)\" = 600$'\\n'600 \\",
        r#"  && cat -- "$held/$measure" >&7 && cat -- "$held/$binder" >&8 \"#,
        r#"  && chmod 0755 /dev/fd/7 /dev/fd/8 && (cd -- "$into" && sha256sum --strict -c <<<"$rows") || {"#,
        "  dropped; false; }",
        r#"cmp -s -- "$held/$measure.units" - <<<"${rows%% *}  codegen-units=1" || {"#,
        "  dropped",
        r#"  printf '%s does not hold the digest of %s and the count 1\n' "$held/$measure.units" "$into/$measure" >&2; false; }"#,
        r#"test -z "$symbols" || cmp -s -- "$symbols" - <<<"${rows%% *}  passed" || {"#,
        "  dropped",
        r#"  printf '%s does not hold the digest of %s and the verdict passed\n' "$symbols" "$into/$measure" >&2; false; }"#,
        r#"printf '%s  codegen-units=1\n' "${rows%% *}" || { dropped; false; }"#,
        r#"test -z "$symbols" || printf '%s  passed\n' "${rows%% *}" || { dropped; false; }"#,
        ")",
    ];
    assert_eq!(read, wanted);
    let lock = "exec 9>> \"$kind/.publish.lock\"\n";
    assert!(first.contains(lock) && later.contains(lock));
    let traded = first
        .replacen(
            "cargo metadata --format-version",
            "cargo metadata --locked --format-version",
            1,
        )
        .replacen("cargo build --locked ", "cargo build ", 1);
    let refused = sequenced(&traded, true).unwrap_err();
    assert!(refused.starts_with("a Cargo command carries"), "{refused}");
}

fn ran(
    dir: &std::path::Path,
    script: &str,
    set: &[(&str, &std::ffi::OsStr)],
) -> (Option<i32>, String) {
    ran_under(dir, script, set, &[])
}

fn ran_under(
    dir: &std::path::Path,
    script: &str,
    set: &[(&str, &std::ffi::OsStr)],
    prefix: &[&str],
) -> (Option<i32>, String) {
    assert_eq!(super::tools::children_awaited(), Ok(()));
    let mut bash = std::process::Command::new("env");
    let defaults = IGNORED.replacen("trap '' ", "--default-signal=", 1);
    bash.arg(defaults.replace(' ', ","));
    bash.args(prefix);
    bash.args(["bash", "-c", script]).current_dir(dir);
    for (name, _) in std::env::vars_os() {
        let inherited = name.to_string_lossy();
        let flags = [
            "RUSTFLAGS",
            "CARGO_ENCODED_RUSTFLAGS",
            "CARGO_BUILD_RUSTFLAGS",
            "CARGO_INCREMENTAL",
            "CARGO_BUILD_INCREMENTAL",
            "CARGO_BUILD_TARGET",
        ];
        let targeted = inherited.starts_with("CARGO_TARGET_")
            && ["_RUSTFLAGS", "_LINKER", "_RUNNER"]
                .iter()
                .any(|end| inherited.ends_with(end));
        let ambient =
            inherited.starts_with("CARGO_PROFILE_") || targeted || flags.contains(&&*inherited);
        if inherited.starts_with("GIT_")
            || inherited == VARIABLE
            || inherited == "BASH_ENV"
            || ambient
        {
            bash.env_remove(&name);
        }
    }
    bash.env("GIT_CONFIG_GLOBAL", "/dev/null");
    bash.env("GIT_CONFIG_SYSTEM", "/dev/null");
    bash.env("LC_ALL", "C");
    bash.envs(set.iter().copied());
    let output = output_quiet(&mut bash).expect("bash starts");
    let text = [output.stdout, output.stderr].concat();
    let text = String::from_utf8_lossy(&text);
    let kept = text.split_inclusive('\n').filter(|line| !unlocalized(line));
    (output.status.code(), kept.collect())
}

/// `ran_under` filters bash's `setlocale` warnings when the requested locale is unavailable on the host.
fn unlocalized(line: &str) -> bool {
    let warned = line.contains("warning: setlocale: ") && line.contains(": cannot change locale (");
    line.starts_with("bash: ") && warned
}

fn os(text: &str) -> &std::ffi::OsStr {
    std::ffi::OsStr::new(text)
}

fn ahead_on_path(dirs: &[&std::path::Path]) -> Option<std::ffi::OsString> {
    if dirs.iter().any(|dir| !dir.is_absolute()) {
        return None;
    }
    let inherited = std::env::var_os("PATH").unwrap_or_default();
    let ahead = dirs.iter().map(|dir| dir.to_path_buf());
    std::env::join_paths(ahead.chain(std::env::split_paths(&inherited))).ok()
}

mod stand_in;

/// Writes the stand-in `text` to `path` at mode 0755 through a child that [`output_quiet`] starts.
/// `output_quiet` takes the spawn guard itself, so the caller holds no guard of [`spawn_quiet`], which its
/// thread would take a second time without return, and no membership of the count that guard waits on,
/// which the start would wait out to its bound and then panic.
fn executable(path: &std::path::Path, text: &str) {
    stand_in::written_by_a_child(path, text, output_quiet);
}

/// A stand-in that [`executable`] writes over a file this process holds open for writing starts while the
/// handle is open: the helper puts a new file in place, and this process holds no descriptor that writes
/// that file. A helper that wrote through `path` would rewrite the held file, whose start the kernel refuses
/// with `ETXTBSY`. A helper that wrote a new file in this process and renamed it would pass.
#[test]
fn a_stand_in_written_over_a_file_held_open_for_writing_starts_while_the_handle_is_open() {
    let scratch = Scratch::new();
    let path = scratch.path().join("stand-in");
    let held = std::fs::File::create(&path).unwrap();
    executable(&path, "#!/bin/sh\nexit 7\n");
    let started = output_quiet(&mut std::process::Command::new(&path));
    drop(held);
    assert_eq!(
        started
            .map(|output| output.status.code())
            .map_err(|error| error.raw_os_error()),
        Ok(Some(7)),
        "the start of the stand-in beside this process's handle on the file it replaced"
    );
}

/// [`executable`] writes no byte of a stand-in on the thread that calls it: across the call, the count of
/// bytes that the thread passed to its own writes, the `wchar` of `/proc/thread-self/io`, rises by less than
/// the stand-in's length in bytes. A helper that wrote the text itself, through the path or to a new file
/// that it then renamed, would raise the count by that length, as the premise's write of the same text
/// does.
///
/// The count is the thread's own. It holds no write of another thread, the test harness's among them, and
/// none of a child: the kernel adds a reaped child's count to the process's count, which
/// `/proc/self/io` gives, and to no thread's. The helper hands the text to its writer as an argument of the
/// child's command, which is no write; a helper that sent the text to a child through a pipe would write it
/// on this thread and fail here as well. The bound is the stand-in's length and not zero, so a write of
/// fewer bytes on this thread during the call passes. Where `/proc/thread-self/io` cannot be read or gives
/// no count as `wchar`, the case fails with a message that names that premise.
#[test]
fn a_stand_in_s_text_is_written_by_no_write_of_the_thread_that_calls_the_helper() {
    const PREMISE: &str =
        "premise: /proc/thread-self/io gives the count of bytes this thread wrote as `wchar`";
    let written = || {
        let io = std::fs::read_to_string("/proc/thread-self/io").expect(PREMISE);
        let count = io.lines().find_map(|line| line.strip_prefix("wchar: "));
        count.expect(PREMISE).parse::<usize>().expect(PREMISE)
    };
    let scratch = Scratch::new();
    let text = format!("#!/bin/sh\nexit 7\n#{}\n", "x".repeat(4096));
    let before = written();
    std::fs::write(scratch.path().join("written-here"), &text).unwrap();
    let here = written() - before;
    let path = scratch.path().join("stand-in");
    let before = written();
    executable(&path, &text);
    let by_the_helper = written() - before;
    let stands = std::fs::read_to_string(&path).is_ok_and(|stands| stands == text);
    assert!(
        here >= text.len(),
        "premise: the count rises by the length of a text this thread writes: {here}"
    );
    assert_eq!(
        (by_the_helper < text.len(), stands),
        (true, true),
        "(the count rose by less than the text's length across the helper's call, the stand-in holds the \
         text): the count rose by {by_the_helper}"
    );
}

fn held_by(kind: &std::path::Path) -> Vec<(String, String)> {
    let mut held: Vec<(String, String)> = (std::fs::read_dir(kind).unwrap())
        .map(|entry| {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            let plain = std::fs::symlink_metadata(&path).unwrap().is_file();
            let text = match plain {
                true => std::fs::read_to_string(&path).unwrap(),
                false => "no regular file".to_owned(),
            };
            (name, text.lines().next().unwrap_or("").to_owned())
        })
        .collect();
    held.sort();
    held
}

/// `between` returns the text of `source` from the first `from` through the first `to` behind it.
fn between<'s>(source: &'s str, from: &str, to: &str) -> &'s str {
    let start = source.find(from).unwrap_or_else(|| panic!("{from}"));
    let length = source[start..].find(to).unwrap_or_else(|| panic!("{to}"));
    &source[start..start + length + to.len()]
}

fn upto<'s>(source: &'s str, from: &str, to: &str) -> &'s str {
    let text = between(source, from, to);
    &text[..text.len() - to.len()]
}

fn launched(root: &std::path::Path) {
    launched_as(root, LAUNCHER);
}

fn launched_as(root: &std::path::Path, launcher: &str) {
    let scripts = root.join("scripts");
    std::fs::create_dir_all(&scripts).unwrap();
    std::fs::write(scripts.join("tool.sh"), launcher).unwrap();
    let ignored = "/*\n!/.gitignore\n!/scripts/\n/scripts/*\n!/scripts/tool.sh\n";
    std::fs::write(root.join(".gitignore"), ignored).unwrap();
    let committed = concat!(
        "set -e\ngit init -q .\ngit add .gitignore scripts/tool.sh\n",
        "git diff --cached --quiet || git -c user.name=n -c user.email=e@e -c commit.gpgsign=false ",
        "commit -q -m launcher\n",
        "test -z \"$(git status --porcelain --untracked-files=all)\"\n",
    );
    let (code, output) = ran(root, committed, &[]);
    assert_eq!(code, Some(0), "the launcher's checkout: {output}");
}

fn calls(root: &std::path::Path) -> Vec<String> {
    let record = root.join("scripts/tool.sh.calls");
    let bytes = std::fs::read(&record).unwrap_or_default();
    let _ = std::fs::remove_file(&record);
    let mut fields = bytes.split(|byte| *byte == 0);
    let mut calls = Vec::new();
    while let Some(count) = fields.next().filter(|count| !count.is_empty()) {
        let count = String::from_utf8_lossy(count).parse::<usize>();
        let mut call = String::new();
        for _ in 0..count.expect("a call's argument count") {
            call += &String::from_utf8_lossy(fields.next().expect("an argument"));
            call.push(' ');
        }
        call += &String::from_utf8_lossy(fields.next().expect("the lock path's field"));
        calls.push(call);
    }
    calls
}

fn verifies(kind: &std::path::Path) -> bool {
    let Ok(pair) = std::fs::read_to_string(kind.join(PAIR)) else {
        return false;
    };
    let rows: Vec<(&str, &str)> = (pair.lines())
        .filter_map(|line| line.split_once("  "))
        .collect();
    let names: Vec<&str> = rows.iter().map(|(_, name)| *name).collect();
    names == [MEASURE, BINDER]
        && rows.iter().all(|(digest, name)| {
            (std::fs::read(kind.join(name))).is_ok_and(|bytes| sha256_of(&bytes) == *digest)
        })
}

#[test]
fn each_block_counts_the_measure_build_s_codegen_units_and_refuses_ambient_flags_by_name() {
    let [first, later] = blocks();
    let scratch = Scratch::new();
    let dir = scratch.path();
    let strict = "set -e -o pipefail\n";
    let nested = "LC_ALL=other bash -c 'echo passed'\n";
    assert_eq!(
        ran(dir, nested, &[]),
        (Some(0), "passed\n".to_owned()),
        "a shell under a locale that the host lacks: its warning is no line of the output"
    );
    assert_ne!(
        function(first, "units"),
        function(later, "units"),
        "a later build counts the binary's two units with its own units"
    );
    let script = [
        strict,
        function(first, "units"),
        "program=\"$PROGRAM\"\nprintf '%s' \"$LINES\" | units\n",
    ]
    .concat();
    let test = "     Running `rustc --crate-name kestrike --edition=2024 crates/kestrike/src/lib.rs --test";
    let path = "/work/target/release/deps/kestrike-0a";
    let executable = format!("  Executable `{path}`\n");
    let plain = format!("  Executable unittests src/lib.rs ({path})\n");
    let quoted = "  Executable `'/work/a@b/target/release/deps/kestrike-0a'`\n";
    let spaced = "  Executable `/work/a b/target/release/deps/kestrike-0a`\n";
    let shell_quoted = "  Executable `'/work/a b/target/release/deps/kestrike-0a'`\n";
    let ticked = "  Executable `/work/a`b/target/release/deps/kestrike-0a`\n";
    let unclosed = "  Executable `/work/target/release/deps/kestrike-0a\n";
    let library = "     Running `rustc --crate-name kestrike --edition=2024 crates/kestrike/src/lib.rs -C codegen-units=16`\n";
    let one = format!("{test} -C opt-level=3 -C codegen-units=1 -C debuginfo=2`\n");
    let sixteen = format!("{test} -C opt-level=3 -C codegen-units=16 -C debuginfo=2`\n");
    let refusal = |n: u32, one: u32, e: u32| {
        format!(
            "units: read {n} compiler lines of the library test target, {one} at one codegen unit, and {e} executable lines"
        )
    };
    let named = |line: &str| {
        let line = line.trim_end();
        format!(
            "units: line 2 names a path with a quote, a backtick or white space, or no closing backtick: {line}"
        )
    };
    let in_a_path = "a compiler program path that holds the option at one unit, ahead of an argument at sixteen";
    let named_twice = "a compiler program path that holds the crate's name and the option at sixteen, ahead of an argument at one unit";
    let checked = |row: &str| match row {
        row if row == in_a_path => "/opt/a -C codegen-units=1 b/rustc",
        row if row == named_twice => "/opt/a --crate-name kestrike -C codegen-units=16 b/rustc",
        _ => "rustc",
    };
    for (row, lines, passes, told) in [
        (
            "one unit",
            format!("{library}{one}{executable}"),
            true,
            None,
        ),
        (
            "sixteen units",
            format!("{sixteen}{executable}"),
            false,
            Some(refusal(1, 0, 1)),
        ),
        (
            "a fresh build",
            executable.clone(),
            false,
            Some(refusal(0, 0, 1)),
        ),
        (
            "two lines",
            format!("{one}{one}{executable}"),
            false,
            Some(refusal(2, 2, 1)),
        ),
        (
            "one unit then sixteen on one line",
            format!("{test} -C codegen-units=1 -C codegen-units=16`\n{executable}"),
            false,
            Some(refusal(1, 0, 1)),
        ),
        (
            "one unit then a joined sixteen",
            format!("{test} -C codegen-units=1 -Ccodegen-units=16`\n{executable}"),
            false,
            Some(refusal(1, 0, 1)),
        ),
        (
            "one unit then a grouped sixteen",
            format!("{test} -C codegen-units=1 -gCcodegen-units=16`\n{executable}"),
            false,
            Some(refusal(1, 0, 1)),
        ),
        (
            "one unit then a sixteen behind the long form and a space",
            format!("{test} -C codegen-units=1 --codegen codegen-units=16`\n{executable}"),
            false,
            Some(refusal(1, 0, 1)),
        ),
        (
            "one unit then a sixteen behind a grouped short form and a space",
            format!("{test} -C codegen-units=1 -gC codegen-units=16`\n{executable}"),
            false,
            Some(refusal(1, 0, 1)),
        ),
        (
            "one unit then an underscore sixteen",
            format!("{test} -C codegen-units=1 --codegen codegen_units=16`\n{executable}"),
            false,
            Some(refusal(1, 0, 1)),
        ),
        (
            "one unit then a sixteen behind the long form of the short option",
            format!("{test} -C codegen-units=1 --C=codegen-units=16`\n{executable}"),
            false,
            Some(refusal(1, 0, 1)),
        ),
        (
            "one unit then an underscore sixteen behind that form",
            format!("{test} -C codegen-units=1 --C=codegen_units=16`\n{executable}"),
            false,
            Some(refusal(1, 0, 1)),
        ),
        (
            "one unit then a sixteen joined to --codegen by an equals sign",
            format!("{test} -C codegen-units=1 --codegen=codegen-units=16`\n{executable}"),
            false,
            Some(refusal(1, 0, 1)),
        ),
        ("no executable", one.clone(), false, Some(refusal(1, 1, 0))),
        (
            "one unit beside a path that holds the option's name",
            format!("{test} -C codegen-units=1 --out-dir /x/codegen-units/t`\n{executable}"),
            true,
            None,
        ),
        (
            "one unit beside an out-dir that holds a whole option-shaped part",
            format!("{test} -C codegen-units=1 --out-dir /x/-Ccodegen-units=16/t`\n{executable}"),
            true,
            None,
        ),
        (
            "one unit beside an out-dir that holds the long form with its value",
            format!(
                "{test} -C codegen-units=1 --out-dir /x/--codegen=codegen-units=16/t`\n{executable}"
            ),
            true,
            None,
        ),
        (
            in_a_path,
            format!(
                "{}{executable}",
                test.replacen("`rustc ", "`/opt/a -C codegen-units=1 b/rustc ", 1)
                    + " -C codegen-units=16`\n"
            ),
            false,
            Some(refusal(1, 0, 1)),
        ),
        (
            named_twice,
            format!(
                "{}{executable}",
                test.replacen(
                    "`rustc ",
                    "`/opt/a --crate-name kestrike -C codegen-units=16 b/rustc ",
                    1
                ) + " -C codegen-units=1`\n"
            ),
            false,
            Some(refusal(1, 0, 1)),
        ),
        (
            "the crate's name twice with one space between the two",
            format!(
                "{}{executable}",
                test.replacen(
                    " --crate-name kestrike ",
                    " --crate-name kestrike --crate-name kestrike ",
                    1
                ) + " -C codegen-units=1`\n"
            ),
            false,
            Some(refusal(1, 0, 1)),
        ),
        (
            "the crate's name twice with an argument between the two",
            format!(
                "{}{executable}",
                test.replacen(
                    " --crate-name kestrike ",
                    " --crate-name kestrike -C codegen-units=16 --crate-name kestrike ",
                    1
                ) + " -C codegen-units=1`\n"
            ),
            false,
            Some(refusal(1, 0, 1)),
        ),
        (
            "one unit at the line's end",
            format!("{test} -C codegen-units=1`\n{executable}"),
            true,
            None,
        ),
        (
            "one line at one unit and one at sixteen",
            format!("{one}{sixteen}{executable}"),
            false,
            Some(refusal(2, 1, 1)),
        ),
        (
            "another crate's test line at sixteen",
            format!(
                "     Running `rustc --crate-name other --test -C codegen-units=16`\n{one}{executable}"
            ),
            true,
            None,
        ),
        (
            "two executables",
            format!("{one}{executable}{executable}"),
            false,
            Some(refusal(1, 1, 2)),
        ),
        (
            "the plain form of the path",
            format!("{one}{plain}"),
            false,
            Some(refusal(1, 1, 0)),
        ),
        (
            "a quoted path",
            format!("{one}{quoted}"),
            false,
            Some(named(quoted)),
        ),
        (
            "a path with a space",
            format!("{one}{spaced}"),
            false,
            Some(named(spaced)),
        ),
        (
            "Cargo's quoting of a path with a space",
            format!("{one}{shell_quoted}"),
            false,
            Some(named(shell_quoted)),
        ),
        (
            "a path with a backtick",
            format!("{one}{ticked}"),
            false,
            Some(named(ticked)),
        ),
        (
            "a path with a backtick beside a plain one",
            format!("{one}{ticked}{executable}"),
            false,
            Some(refusal(1, 1, 2)),
        ),
        (
            "a path with no closing backtick",
            format!("{one}{unclosed}"),
            false,
            Some(named(unclosed)),
        ),
    ] {
        let program = checked(row);
        let set = [("LINES", os(&lines)), ("PROGRAM", os(program))];
        let (code, output) = ran(dir, &script, &set);
        assert_eq!(code == Some(0), passes, "{row}: {output}");
        if let Some(told) = told {
            assert!(output.contains(&told), "{row}: {output}");
            let counted = output.contains("units: read ") && output.contains(" executable lines\n");
            assert!(counted, "{row}: the counts it read: {output}");
        }
        let printed = |script: &str| {
            let mut bash = std::process::Command::new("bash");
            bash.args(["-c", script])
                .env("LINES", os(&lines))
                .env("PROGRAM", os(program))
                .env_remove("BASH_ENV");
            let output = output_quiet(&mut bash).expect("bash starts");
            String::from_utf8_lossy(&output.stdout).into_owned()
        };
        let alone = match passes {
            true => format!("{path}\n"),
            false => String::new(),
        };
        assert_eq!(
            printed(&script),
            alone,
            "{row}: the path alone on standard output"
        );
        if passes {
            let twice = script.replacen(
                "if (ok) print path",
                "if (ok) { print path; print path }",
                1,
            );
            assert_ne!(twice, script, "{row}");
            assert_ne!(printed(&twice), alone, "{row}: a second line printed");
        }
    }
    let refuses = |script: &str| {
        let lines = format!("{one}{spaced}");
        let set = [("LINES", os(&lines)), ("PROGRAM", os("rustc"))];
        ran(dir, script, &set).0 != Some(0)
    };
    let unchecked = script.replacen(
        "if (sub(/`$/, \"\", path) != 1 || path ~ /[[:space:]\\047\"`]/)",
        "if (0)",
        1,
    );
    assert_ne!(unchecked, script);
    assert!(refuses(&script) && !refuses(&unchecked), "the path's check");
    let opening = |block: &str| {
        let from = block
            .find(&format!("{AMBIENT}\n"))
            .expect("the ambient check");
        let end = format!("\n{SCANNED}\n");
        let to = from + block[from..].find(&end).expect("its end") + end.len();
        format!("{}echo passed\n)\n", &block[..to])
    };
    for (block, own) in [(first, true), (later, false)] {
        let script = opening(block);
        assert_eq!(ran(dir, &script, &[]), (Some(0), "passed\n".to_owned()));
        for (name, excepted) in [
            ("RUSTFLAGS", false),
            ("CARGO_ENCODED_RUSTFLAGS", false),
            ("CARGO_BUILD_RUSTFLAGS", false),
            ("CARGO_INCREMENTAL", false),
            ("CARGO_BUILD_INCREMENTAL", false),
            ("CARGO_BUILD_TARGET", false),
            ("CARGO_PROFILE_RELEASE_LTO", false),
            ("CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_RUSTFLAGS", false),
            ("CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS", false),
            ("CARGO_PROFILE_RELEASE_CODEGEN_UNITS", own),
            ("CARGO_PROFILE_DEV_OPT_LEVEL", true),
            ("CARGO_PROFILE_DEV_DEBUG", true),
            ("CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER", false),
            ("CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER", false),
            ("CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_RUNNER", false),
            ("CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUNNER", false),
            ("CARGO_TARGET_DIR", true),
        ] {
            let planted = ran(dir, &script, &[(name, os("1"))]);
            let named = match excepted {
                true => (Some(0), "passed\n".to_owned()),
                false => (Some(1), format!("the environment sets {name}\n")),
            };
            assert_eq!(planted, named, "{name}, the first block: {own}");
        }
        let triples = ["aarch64-unknown-linux-gnu", "x86_64-unknown-linux-gnu", ""];
        for (name, values) in [
            ("CARGO_INCREMENTAL", ["0", "false", ""]),
            ("CARGO_BUILD_INCREMENTAL", ["0", "false", ""]),
            ("CARGO_BUILD_TARGET", triples),
        ] {
            for value in values {
                let planted = ran(dir, &script, &[(name, os(value))]);
                let refused = (Some(1), format!("the environment sets {name}\n"));
                assert_eq!(
                    planted, refused,
                    "{name} at the value {value:?}, the first block: {own}"
                );
            }
        }
        for held in [
            "declare -l exported",
            "declare -l name",
            "declare -i name",
            "declare -i exported",
            "declare -n name=other",
            "declare -n exported=other",
        ] {
            for planted in ["CARGO_PROFILE_RELEASE_OPT_LEVEL", "RUSTFLAGS"] {
                let inherited = format!("{held}\n{script}");
                let refused = (Some(1), format!("the environment sets {planted}\n"));
                let found = ran(dir, &inherited, &[(planted, os("1"))]);
                assert_eq!(found, refused, "{held}, {planted}, the first block: {own}");
            }
        }
        let scoped = "a calling scope declares a name this block sets\n";
        let refused = "the environment sets CARGO_INCREMENTAL\n";
        for (row, above, within, unguarded) in [
            (
                "a lower-case name in two calling scopes",
                "declare -l name\ng() { local name; h; }\n",
                "",
                (Some(0), "passed\n"),
            ),
            (
                "a lower-case name in the calling function",
                "g() { h; }\n",
                "local -l name\n",
                (Some(1), refused),
            ),
        ] {
            let nested = format!("{above}h() {{\n{within}{script}}}\ng\n");
            let set = [("CARGO_INCREMENTAL", os("1"))];
            let found = ran(dir, &nested, &set);
            assert_eq!(
                found,
                (Some(1), scoped.to_owned()),
                "{row}, the first block: {own}"
            );
            let open = nested.replacen(&format!("{DECLARED}\n"), "", 1);
            assert_ne!(open, nested, "{row}");
            let found = ran(dir, &open, &set);
            assert_eq!(
                (found.0, found.1.as_str()),
                unguarded,
                "{row}, the check taken out, the first block: {own}"
            );
        }
        for prefix in [
            "KESTRIKE_MEASURE_INSTALL_RUN",
            "CARGO_PROFILE_DEV_OPT_LEVEL",
            "CARGO_PROFILE_DEV_DEBUG",
            "CARGO_PROFILE_RELEASE_CODEGEN_UNITS",
            "LC_ALL",
            "ROOT",
        ] {
            let given = format!("{prefix}=word env | grep -x '{prefix}=word'\n");
            let started = script.replacen("echo passed\n", &given, 1);
            assert_ne!(started, script, "{prefix}");
            let inherited = format!("declare -n {prefix}=other\n{started}");
            let reached = (Some(0), format!("{prefix}=word\n"));
            assert_eq!(
                ran(dir, &inherited, &[]),
                reached,
                "a name reference on {prefix}, the first block: {own}"
            );
        }
        let given = "LC_ALL=C env | grep -x 'LC_ALL=C'\n";
        let started = script.replacen("echo passed\n", given, 1);
        assert_ne!(started, script);
        for (row, caller, unguarded) in [
            (
                "a name reference on LC_ALL in two calling scopes",
                format!(
                    "declare -n LC_ALL=other\ng() {{ local -n LC_ALL=inner; h; }}\nh() {{\n{started}}}\ng\n"
                ),
                (Some(1), ""),
            ),
            (
                "LC_ALL declared by the function that runs the block",
                format!("h() {{\nlocal LC_ALL=POSIX\n{started}}}\nh\n"),
                (Some(0), "LC_ALL=C\n"),
            ),
        ] {
            assert_eq!(
                ran(dir, &caller, &[]),
                (Some(1), scoped.to_owned()),
                "{row}, the first block: {own}"
            );
            let open = caller.replacen(&format!("{DECLARED}\n"), "", 1);
            assert_ne!(open, caller, "{row}");
            let found = ran(dir, &open, &[]);
            assert_eq!(
                (found.0, found.1.as_str()),
                unguarded,
                "{row}, the check taken out, the first block: {own}"
            );
        }
        let table = "hash -t grep > /dev/null 2>&1 && echo remembered || echo cleared\n";
        let started = script.replacen("echo passed\n", table, 1);
        assert_ne!(started, script);
        let caller = format!("hash -p /nonexistent/grep grep\n{started}");
        assert_eq!(
            ran(dir, &caller, &[]),
            (Some(0), "cleared\n".to_owned()),
            "a location the caller's shell holds for grep, the first block: {own}"
        );
        let open = caller.replacen("set -e -o pipefail\nhash -r\n", "set -e -o pipefail\n", 1);
        assert_ne!(open, caller);
        assert_eq!(
            ran(dir, &open, &[]),
            (Some(0), "remembered\n".to_owned()),
            "a location the caller's shell holds for grep, the table's line taken out, the first block: {own}"
        );
        for held in [
            "readonly name",
            "readonly exported",
            "declare -rn names=other",
        ] {
            let inherited = format!("{held}\n{script}");
            let (code, output) = ran(dir, &inherited, &[("RUSTFLAGS", os("1"))]);
            let ended =
                output.contains(": cannot unset: readonly variable") && !output.contains("passed");
            assert!(
                code == Some(1) && ended,
                "{held}, the first block: {own}: {output}"
            );
        }
        let failing = format!("compgen() {{ return 2; }}\n{script}");
        let refused = (
            Some(1),
            "the environment's names cannot be listed\n".to_owned(),
        );
        assert_eq!(ran(dir, &failing, &[]), refused, "a failed listing");
        let unchecked = failing.replacen(NAMES, r#"exported="$(compgen -e)" || true"#, 1);
        assert_ne!(unchecked, failing);
        let passed = (Some(0), "passed\n".to_owned());
        assert_eq!(
            ran(dir, &unchecked, &[]),
            passed,
            "the listing's check taken out"
        );
    }
    let limit = concat!(
        "One run was made with a package from another registry, over a scratch copy of this tree whose ",
        "`kept-threads` takes `libc` 0.2.191 from a local registry named `local`, a Git index of files that ",
        "`CARGO_REGISTRIES_LOCAL_INDEX` names and that the copy's `Cargo.lock` records as the source ",
        "`registry+file://` with the index's path: the `cargo tree` of Cargo 1.99.0 printed that package as ",
        "``libc v0.2.191 (registry `local`)``, with the registry's name in parentheses, and the check ended with ",
        "exit 1 and ``depends: Cargo resolves kept-threads with the dependencies: libc v0.2.191 (registry `local`),",
        "loom v0.7.2``. A row that carries a source in parentheses is refused by that source unless the reviewed ",
        "set names it; a registry for which Cargo prints no source stands outside the runs made for this text, and ",
        "the check reads its package as one of crates.io.",
    );
    let recipe = include_str!("start-commit-recipe.md");
    let spaced = recipe.split_whitespace().collect::<Vec<_>>().join(" ");
    assert_eq!(spaced.matches(limit).count(), 1, "{limit}");
    let standing = "a package from crates.io printed none.";
    assert_eq!(spaced.matches(standing).count(), 1, "{standing}");
}

#[test]
fn units_ends_a_block_at_a_halved_compiler_line_a_control_byte_and_another_program_than_the_checked_one()
 {
    let [first, _] = blocks();
    let scratch = Scratch::new();
    let dir = scratch.path();
    let script = [
        "set -e -o pipefail\n",
        function(first, "units"),
        "program=\"$PROGRAM\"\nprintf '%s' \"$LINES\" | units\n",
    ]
    .concat();
    let test = "     Running `rustc --crate-name kestrike --edition=2024 crates/kestrike/src/lib.rs --test";
    let path = "/work/target/release/deps/kestrike-0a";
    let executable = format!("  Executable `{path}`\n");
    let one = format!("{test} -C opt-level=3 -C codegen-units=1 -C debuginfo=2`\n");
    let sixteen = format!("{test} -C opt-level=3 -C codegen-units=16 -C debuginfo=2`\n");
    let split = "/opt/a --crate-name kestrike --test -C codegen-units=1 \nb/rustc";
    let of = |program: &str, line: &str| line.replacen("`rustc ", &format!("`{program} "), 1);
    let halved = format!("{}{executable}", of(split, &sixteen));
    let ended = format!("{}{executable}", of("/opt/a\n", &one));
    let trailing =
        format!("{one}{executable}b/rustc --crate-name kestrike --test -C codegen-units=16`\n");
    let tabbed = format!("{test} -C codegen-units=1 --out-dir '/x\ty'`\n{executable}");
    let returned = format!("     Running `rustc --crate-name other\r --test`\n{one}{executable}");
    let elsewhere = format!("{}{executable}", of("/opt/other/rustc", &one));
    let wrapped = format!("{}{executable}", of("/opt/wrap rustc", &one));
    let plain = format!("{one}{executable}");
    let unopened = "holds the crate name argument and does not open as a running line: ";
    let control = "is a running line that holds a control byte\n";
    let other = "does not open with the program that the block checked: ";
    let counts = |n: u32, one: u32| {
        format!(
            "units: read {n} compiler lines of the library test target, {one} at one codegen unit, and 1 executable lines\n"
        )
    };
    let started = |script: &str, lines: &str, program: &str| {
        let set = [("LINES", os(lines)), ("PROGRAM", os(program))];
        ran(dir, script, &set)
    };
    let rows: [(&str, &str, &str, String, String); 9] = [
        (
            "a program whose line end stands behind a fragment that reads as one unit, ahead of arguments at sixteen",
            &halved,
            split,
            format!("units: line 2 {unopened}b/rustc --crate-name kestrike "),
            counts(1, 1),
        ),
        (
            "that line under the name of the compiler alone",
            &halved,
            "rustc",
            format!("units: line 1 {other}     Running `/opt/a --crate-name kestrike "),
            counts(1, 1),
        ),
        (
            "a program that ends at a line end",
            &ended,
            "/opt/a\n",
            format!("units: line 2 {unopened} --crate-name kestrike "),
            counts(0, 0),
        ),
        (
            "a line of the crate's name argument that opens as no running line, behind a build at one unit",
            &trailing,
            "rustc",
            format!("units: line 3 {unopened}b/rustc --crate-name kestrike "),
            counts(1, 1),
        ),
        (
            "a tab in an argument of the counted line",
            &tabbed,
            "rustc",
            format!("units: line 1 {control}"),
            counts(1, 1),
        ),
        (
            "a carriage return in another crate's running line",
            &returned,
            "rustc",
            format!("units: line 1 {control}"),
            counts(1, 1),
        ),
        (
            "another program than the checked one",
            &elsewhere,
            "rustc",
            format!("units: line 1 {other}     Running `/opt/other/rustc "),
            counts(1, 1),
        ),
        (
            "a wrapper ahead of the checked program",
            &wrapped,
            "rustc",
            format!("units: line 1 {other}     Running `/opt/wrap rustc "),
            counts(1, 1),
        ),
        (
            "no checked program",
            &plain,
            "",
            format!("units: line 1 {other}     Running `rustc "),
            counts(1, 1),
        ),
    ];
    let mut observed = Vec::new();
    let mut expected = Vec::new();
    for (row, lines, program, told, counted) in &rows {
        let (code, output) = started(&script, lines, program);
        let named = output.contains(told) && output.ends_with(counted);
        observed.push((*row, code, named, output.contains(&format!("{path}\n"))));
        expected.push((*row, Some(1), true, false));
    }
    assert_eq!(
        observed, expected,
        "each row's exit, its refusal with the counts behind it, and the executable's path on a line of its own"
    );
    let (code, output) = started(&script, &plain, "rustc");
    assert_eq!(code, Some(0), "an ordinary line: {output}");
    assert!(output.starts_with(&format!("{path}\n")), "{output}");
    let rules = [
        r#"/ --crate-name kestrike / && !/^ *Running `/ { print "units: line " NR " holds the crate name argument and does not open as a running line: " $0 > "/dev/stderr"; bad++ }"#,
        r#"/^ *Running `/ && /[\001-\037\177]/ { print "units: line " NR " is a running line that holds a control byte" > "/dev/stderr"; bad++ }"#,
        r#"if (index(t, "Running `" program " --crate-name kestrike ") != 1) { print "units: line " NR " does not open with the program that the block checked: " $0 > "/dev/stderr"; bad++ }"#,
    ];
    let without = |taken: &[usize]| {
        let mut open = script.clone();
        for rule in taken.iter().map(|at| rules[*at]) {
            let out = open.replacen(rule, "", 1);
            assert_ne!(out, open, "{rule}");
            open = out;
        }
        open
    };
    let (opening, bytes, checked, both): (&[usize], &[usize], &[usize], &[usize]) =
        (&[0], &[1], &[2], &[0, 2]);
    let taken = [
        (
            "the halved line, the opening rule out",
            &halved,
            split,
            opening,
            Some(1),
        ),
        (
            "the halved line, the program rule out",
            &halved,
            split,
            checked,
            Some(1),
        ),
        (
            "the halved line, both rules out",
            &halved,
            split,
            both,
            Some(0),
        ),
        (
            "a program that ends at a line end, the opening rule out",
            &ended,
            "/opt/a\n",
            opening,
            Some(1),
        ),
        (
            "a line that opens as no running line, its rule out",
            &trailing,
            "rustc",
            opening,
            Some(0),
        ),
        (
            "a tab in the counted line, the control rule out",
            &tabbed,
            "rustc",
            bytes,
            Some(0),
        ),
        (
            "a carriage return in another crate's line, the control rule out",
            &returned,
            "rustc",
            bytes,
            Some(0),
        ),
        (
            "another program, the program rule out",
            &elsewhere,
            "rustc",
            checked,
            Some(0),
        ),
    ];
    let mut observed = Vec::new();
    let mut expected = Vec::new();
    for (row, lines, program, out, ended) in taken {
        let (code, output) = started(&without(out), lines, program);
        observed.push((row, code, output.starts_with(&format!("{path}\n"))));
        expected.push((row, ended, ended == Some(0)));
    }
    assert_eq!(
        observed, expected,
        "each row's exit with a rule taken out, and the executable's path at the output's start"
    );
}

#[test]
fn the_first_block_checks_the_program_that_cargo_runs_as_its_compiler_whole_directly_ahead_of_its_measure_build()
 {
    let [first, _] = blocks();
    let scratch = Scratch::new();
    let dir = scratch.path();
    let strict = "set -e -o pipefail\n";
    let path = "/work/target/release/deps/kestrike-0a";
    let executable = format!("  Executable `{path}`\n");
    let split = "a --crate-name kestrike --test -C codegen-units=1 \nb/rustc";
    let guard = dir.join("guard");
    let (stubs, tools, ended) = (guard.join("bin"), guard.join("tools"), guard.join("ended"));
    let Some(standins) = ahead_on_path(&[&stubs, &tools]) else {
        println!(
            "not run: the compiler's case, whose stand-in Cargo stands under {}, a path that PATH cannot name",
            guard.display()
        );
        return;
    };
    let held = guard.join("a\nb");
    for made in [&stubs, &tools, &ended, &held] {
        std::fs::create_dir_all(made).unwrap();
    }
    let stub = concat!(
        "#!/bin/bash\n",
        "case \" $* \" in\n",
        "  *\" --explain E0000 \"*) echo stated >> \"$LOG\"; cat \"$STATED\" >&2; exit 101 ;;\n",
        "  *) echo built >> \"$LOG\"; cat \"$BUILT\" ;;\n",
        "esac\n",
    );
    self::executable(&stubs.join("cargo"), stub);
    let ending = ended.join("rustc\n");
    for compiler in [
        &tools.join("rustc"),
        &ended.join("rustc"),
        &ending,
        &held.join("rustc"),
    ] {
        self::executable(compiler, "#!/bin/sh\n");
    }
    symlink(&held, guard.join("linked")).unwrap();
    symlink(&ending, tools.join("ending")).unwrap();
    let shown = |path: &std::path::Path| path.to_str().expect("a path of text").to_owned();
    let ordinary = shown(&tools.join("rustc"));
    let resolved = shown(&tools.join("rustc").canonicalize().unwrap());
    let stated = |program: &str| {
        format!(
            "error: E0000 is not a valid error code\n\nerror: process didn't exit successfully: `{program} --explain E0000` (exit status: 1)\n"
        )
    };
    let built = |program: &str, count: u32| {
        format!(
            "     Running `{program} --crate-name kestrike --edition=2024 crates/kestrike/src/lib.rs --test -C opt-level=3 -C codegen-units={count} -C debuginfo=2`\n{executable}"
        )
    };
    let printed =
        "compiler: the program that Cargo runs as its compiler holds a control character: ";
    let reached = "compiler: the resolved path of the program that Cargo runs as its compiler holds a control character: ";
    let absent = "compiler: no program resolves from the one that Cargo runs as its compiler: ";
    let unstated =
        "compiler: Cargo states no command of its compiler in the form this block reads:\n";
    let crafted = format!("{}/{split}", shown(&guard));
    let unstarted = format!(
        "error: could not execute process `{ordinary} -vV` (never executed)\n\nCaused by:\n  No such file or directory (os error 2)\n"
    );
    let wrapped = format!("{} {ordinary}", shown(&tools.join("wrap")));
    let rows = [
        (
            "an ordinary path",
            stated(&ordinary),
            ordinary.clone(),
            1,
            Ok(resolved.as_str()),
        ),
        (
            "a bare name",
            stated("rustc"),
            "rustc".to_owned(),
            1,
            Ok(resolved.as_str()),
        ),
        (
            "a printed path whose line end stands behind a fragment that reads as one unit, at sixteen",
            stated(&crafted),
            crafted.clone(),
            16,
            Err([printed, "-C codegen-units=1 \\nb/rustc'\n"]),
        ),
        (
            "a printed path with a tab",
            stated(&ordinary.replacen("/rustc", "/ru\tstc", 1)),
            ordinary.replacen("/rustc", "/ru\tstc", 1),
            1,
            Err([printed, "/ru\\tstc'\n"]),
        ),
        (
            "a printed path that ends at a line end",
            stated(&shown(&ending)),
            shown(&ending),
            1,
            Err([printed, "/ended/rustc\\n'\n"]),
        ),
        (
            "a link to a directory whose path holds a line end",
            stated(&shown(&guard.join("linked/rustc"))),
            shown(&guard.join("linked/rustc")),
            1,
            Err([reached, "/a\\nb/rustc'\n"]),
        ),
        (
            "a link to a file whose path ends at a line end",
            stated(&shown(&tools.join("ending"))),
            shown(&tools.join("ending")),
            1,
            Err([reached, "/ended/rustc\\n'\n"]),
        ),
        (
            "a path at which no program stands",
            stated(&shown(&guard.join("absent/rustc"))),
            shown(&guard.join("absent/rustc")),
            1,
            Err([absent, "/absent/rustc\n"]),
        ),
        (
            "a file that is no program",
            stated(&shown(&guard.join("stated"))),
            shown(&guard.join("stated")),
            1,
            Err([absent, "/stated\n"]),
        ),
        (
            "a wrapper ahead of the compiler",
            stated(&wrapped),
            wrapped.clone(),
            1,
            Err([absent, "/wrap\\ "]),
        ),
        (
            "a compiler that never started",
            unstarted.clone(),
            ordinary.clone(),
            1,
            Err([unstated, "(never executed)\n"]),
        ),
        (
            "a statement with a line behind it",
            stated(&ordinary) + "more\n",
            ordinary.clone(),
            1,
            Err([unstated, "(exit status: 1)\nmore\n"]),
        ),
        (
            "no statement",
            String::new(),
            ordinary.clone(),
            1,
            Err([unstated, "\n"]),
        ),
    ];
    let guarded = |block: &str| {
        let defined: String = (block.lines().filter_map(opening))
            .filter(|name| ["units", "compiler"].contains(name))
            .map(|name| function(block, name))
            .collect();
        let from = block
            .find("\nreads 101 \"$release\" ")
            .expect("the release probe")
            + 1;
        let from = from + block[from..].find('\n').expect("its end") + 1;
        let end = format!("{MEASURED_TAIL}\n");
        let to = from + block[from..].find(&end).expect("the measure build") + end.len();
        [
            strict,
            &defined,
            &block[from..to],
            "printf 'measured %s\\n' \"$measured\"\n",
        ]
        .concat()
    };
    let (log, statement, lines) = (guard.join("log"), guard.join("stated"), guard.join("built"));
    let set = [
        ("PATH", standins.as_os_str()),
        ("LOG", log.as_os_str()),
        ("STATED", statement.as_os_str()),
        ("BUILT", lines.as_os_str()),
    ];
    let started = |script: &str| {
        let _ = std::fs::remove_file(&log);
        let (code, output) = ran(&guard, script, &set);
        let logged = std::fs::read_to_string(&log).unwrap_or_default();
        (code, logged, output)
    };
    let place = |script: &str| {
        let mut observed = Vec::new();
        for (name, stated, program, count, _) in &rows {
            std::fs::write(&statement, stated).unwrap();
            std::fs::write(&lines, built(program, *count)).unwrap();
            let (code, logged, output) = started(script);
            observed.push((*name, code, logged, output));
        }
        observed
    };
    let mut observed = Vec::new();
    let mut expected = Vec::new();
    let kept = ["", "shopt -s inherit_errexit\n", "set -o posix\n"];
    let block = first;
    for option in kept {
        let placed = place(&[option, &guarded(block)].concat());
        for ((name, code, logged, output), row) in placed.into_iter().zip(&rows) {
            let (program, verdict) = (&row.2, &row.4);
            let (ended, told) = match verdict {
                Ok(resolved) => {
                    let told =
                        format!("compiler: Cargo runs {program}, which resolves to {resolved}\n");
                    let read = output.starts_with(&format!("measured {path}\n"));
                    ((Some(0), "stated\nbuilt\n"), read && output.contains(&told))
                }
                Err([refusal, named]) => {
                    let told =
                        (output.split_once(refusal)).is_some_and(|(_, rest)| rest.contains(named));
                    ((Some(1), "stated\n"), told && !output.contains("measured "))
                }
            };
            observed.push((option, name, code, logged, told));
            expected.push((option, name, ended.0, ended.1.to_owned(), true));
        }
    }
    assert_eq!(
        observed, expected,
        "for the first block and each option that keeps set -e in a substitution: each row's exit, the stand-in Cargo's starts, and the guard's word"
    );
    let swallowed = "  said=\"$(cargo --locked --explain E0000 2>&1 || :; printf x)\"\n";
    let bare = "  said=\"$(cargo --locked --explain E0000 2>&1; printf x)\"\n";
    let block = first;
    for option in &kept[1..] {
        let script = [*option, &guarded(block)].concat();
        let ended = script.replacen(swallowed, bare, 1);
        assert_ne!(ended, script, "{option}, the first block");
        for (name, code, logged, output) in place(&ended) {
            assert_eq!(
                (code, logged.as_str(), output.as_str()),
                (Some(101), "stated\n", ""),
                "{name}, under {option:?} with the substitution's `|| :` taken out, the first block"
            );
        }
    }
    let block = first;
    let script = guarded(block);
    let open = script.replacen("\ncompiler\nmeasured=", "\nmeasured=", 1);
    assert_ne!(open, script, "the guard's line, the first block");
    for (name, code, logged, output) in place(&open) {
        let unguarded = code == Some(1) && logged == "built\n" && !output.contains("compiler: ");
        assert!(
            unguarded,
            "{name}, the guard's line taken out, the first block: {output}"
        );
    }
    let whole = "\" && printf x)\" || {";
    let mut stripped = script.clone();
    for (read, plain) in [
        (
            "  program=\"$found\"\n",
            "  program=\"$(printf '%s' \"$found\")\"\n",
        ),
        (whole, "\")\" || {"),
        ("  found=\"${found%$'\\n'x}\"\n", ""),
    ] {
        let changed = stripped.replacen(read, plain, 1);
        assert_ne!(changed, stripped, "{read}");
        stripped = changed;
    }
    let passed: Vec<&str> = (place(&stripped).into_iter())
        .filter(|(_, _, logged, output)| {
            logged == "stated\nbuilt\n" && output.contains("compiler: Cargo runs ")
        })
        .map(|(name, ..)| name)
        .collect();
    let through = [
        "an ordinary path",
        "a bare name",
        "a printed path that ends at a line end",
        "a link to a file whose path ends at a line end",
    ];
    assert_eq!(
        passed, through,
        "the guard's reads through a plain substitution, the first block"
    );
}

#[test]
fn the_run_form_names_the_block_s_environment_and_an_absolute_scratch_directory() {
    let recipe = include_str!("start-commit-recipe.md");
    let open = "`env -i PATH=";
    assert_eq!(recipe.matches(open).count(), 1);
    let from = recipe.find(open).expect("the run form") + 1;
    let to = from + recipe[from..].find('`').expect("the run form's end");
    let form = recipe[from..to].replacen("<block-file>", "\"$PWD/block\"", 1);
    assert_ne!(form, recipe[from..to]);
    let scratch = Scratch::new();
    let dir = scratch.path();
    let block = "printf '%s\\n' \"$TMPDIR\" \"${MARKER-absent}\"\n";
    std::fs::write(dir.join("block"), block).unwrap();
    for (row, caller, held) in [
        ("no TMPDIR in the calling shell", "unset TMPDIR", "/tmp"),
        ("an empty TMPDIR in the calling shell", "TMPDIR=", "/tmp"),
        (
            "a TMPDIR of the calling shell",
            "export TMPDIR=/somewhere",
            "/somewhere",
        ),
    ] {
        let script = format!("{caller}\n{form}\n");
        let found = ran(dir, &script, &[("MARKER", os("1"))]);
        assert_eq!(found, (Some(0), format!("{held}\nabsent\n")), "{row}");
    }
}

#[test]
fn a_relative_temporary_directory_gives_a_bash_row_s_scratch_paths_one_meaning_in_its_child() {
    let scratch = Scratch::new();
    let outer = scratch.path();
    std::fs::create_dir(outer.join("relative")).unwrap();
    let module = module_path!().split_once("::").expect("a module").1;
    let case = format!("{module}::undo_rolls_the_measure_copy_back_between_the_two_renames_alone");
    let mut child = std::process::Command::new(std::env::current_exe().unwrap());
    child.args(["--exact", &case, "--test-threads=1"]);
    child.current_dir(outer).env("TMPDIR", "relative");
    let ran = super::commands_tests::ran_as_a_child(&case, child, true, super::measure::clock_us);
    let (status, text) = ran.unwrap_or_else(|ran| {
        panic!(
            "the row under TMPDIR=relative ends within its limit of {} seconds: {}",
            super::commands_tests::CHILD_LIMIT_S,
            String::from(ran)
        )
    });
    assert!(
        status.success() && text.contains("test result: ok. 1 passed;"),
        "the row under TMPDIR=relative reaches its check and passes: {text}"
    );
    let left = std::fs::read_dir(outer.join("relative")).unwrap().count();
    assert_eq!(left, 0, "the row's scratch directory is removed: {text}");
}

/// The locales of the host, as `locale -a` lists them, in which GNU grep reads a line as no text, each
/// with a directory name whose bytes are no text of its encoding: a name in UTF-8 under the first listed
/// of four encodings that are neither C nor UTF-8, and a name that holds the byte `0xe9` alone under the
/// first listed of two UTF-8 locales. A host that lists none of them gives none.
fn undecodable(dir: &std::path::Path) -> Vec<(&'static str, Vec<u8>)> {
    let listed = ran(dir, "locale -a\n", &[]).1;
    let first = |names: &[&'static str]| {
        (names.iter().copied()).find(|name| listed.lines().any(|line| line == *name))
    };
    let other = first(&["ja_JP.eucjp", "zh_TW.big5", "ko_KR.euckr", "zh_CN.gb2312"]);
    let utf8 = first(&["C.utf8", "en_US.utf8"]);
    (other
        .map(|locale| (locale, "\u{540d}\u{524d}".as_bytes().to_vec()))
        .into_iter())
    .chain(utf8.map(|locale| (locale, b"caf\xe9".to_vec())))
    .collect()
}

/// The later block's lines from its check of `closure.txt` through its first build, run on stand-in
/// listings against a stand-in `closure.txt`, with a stand-in Cargo that leaves a mark where the build
/// starts. A listing that holds the kind's lines with any of the six named lines among them passes the
/// `cmp` and reaches the build. A listing with one further line ends at the `cmp`, which reports where
/// the two differ, and starts no build: a named crate at another version, with another feature set or
/// under a longer name, a line that differs from a named line at one of its dots, and a seventh crate.
/// Under a locale in which the further line is no text, the filters still hand it to the `cmp`.
#[test]
fn a_later_block_s_filters_take_the_named_lines_whole_and_leave_every_other_line_to_the_compare() {
    let [_, later] = blocks();
    let check = "regular \"$kind/start-form.lock\" \"$kind/closure.txt\"\n";
    let build = [BUILT, "\n"].concat();
    let from = later
        .find(check)
        .expect("the check of the kind's two files");
    let to = later[from..].find(&build).expect("the first build") + from + build.len();
    let script = [
        "set -e -o pipefail\nkind=\"$PWD\"\nroot=\"$PWD\"\nlisted=\"$LISTED\"\n",
        function(later, "regular"),
        function(later, "built"),
        &later[from..to],
    ]
    .concat();
    let scratch = Scratch::new();
    let dir = scratch.path();
    let mark = dir.join("built");
    let (bin, locale) = (dir.join("bin"), dir.join("locale"));
    let (Some(standin), Some(stated)) = (ahead_on_path(&[&bin]), ahead_on_path(&[&locale, &bin]))
    else {
        println!(
            "not run: the filters' case, whose stand-in Cargo stands under {}, a path that PATH cannot name",
            dir.display()
        );
        return;
    };
    std::fs::create_dir(&bin).unwrap();
    std::fs::create_dir(dir.join("scripts")).unwrap();
    std::fs::write(dir.join("scripts/tool.sh"), LAUNCHER).unwrap();
    let cargo =
        "#!/bin/sh\n: > \"$MARK\"\necho '  Executable unittests src/lib.rs (target/lane)'\n";
    executable(&dir.join("bin/cargo"), cargo);
    let kind = ["anyhow v1.0.105 default,std", "zmij v1.0.23"];
    std::fs::write(dir.join("closure.txt"), kind.join("\n") + "\n").unwrap();
    std::fs::write(dir.join("start-form.lock"), "adapted-lock\n").unwrap();
    let found = |script: &str, added: &[&[u8]], set: &[(&str, &std::ffi::OsStr)]| {
        let mut listed: Vec<&[u8]> = kind.iter().map(|line| line.as_bytes()).collect();
        listed.extend(added);
        listed.sort_unstable();
        let listed = std::ffi::OsString::from_vec(listed.join(&b'\n'));
        let mut all = vec![("PATH", standin.as_os_str())];
        all.extend(set);
        all.extend([("LISTED", listed.as_os_str()), ("MARK", mark.as_os_str())]);
        let _ = std::fs::remove_file(&mark);
        let (code, output) = ran(dir, script, &all);
        let differ = output.contains("- /dev/fd/3 differ: ");
        ((code, differ, mark.exists()), output)
    };
    let judged = |row: &str, added: &[&[u8]], passes: bool, set: &[(&str, &std::ffi::OsStr)]| {
        let (found, output) = found(&script, added, set);
        match passes {
            true => assert_eq!(found, (Some(0), false, true), "{row}: {output}"),
            false => assert_eq!(found, (Some(1), true, false), "{row}: {output}"),
        }
    };
    let attribute = "unit-test-attribute v0.1.0 (proc-macro) (crates/unit-test-attribute)";
    let supervisor = "kept-threads v0.1.0 (crates/kept-threads) child";
    let literals = "litrs v1.1.0";
    let tokens = "proc-macro2 v1.0.107 default,proc-macro,span-locations";
    let quoting = "quote v1.0.47 proc-macro";
    let syntax = "syn v2.0.119 clone-impls,default,derive,full,parsing,printing,proc-macro,visit";
    let named = [attribute, supervisor, literals, tokens, quoting, syntax];
    let seventh = [&named[..], &["indoc v2.0.7"]].concat();
    let newer = attribute.replace("v0.1.0", "v0.2.0");
    let rows: [(&str, &[&str], bool); 28] = [
        ("the kind's lines alone", &[], true),
        ("the attribute's line alone", &[attribute], true),
        ("the supervisor's line alone", &[supervisor], true),
        ("the third line alone", &[literals], true),
        ("the fourth line alone", &[tokens], true),
        ("the fifth line alone", &[quoting], true),
        ("the sixth line alone", &[syntax], true),
        ("the six named lines", &named, true),
        (
            "the fourth crate with the features a procedural macro takes",
            &["proc-macro2 v1.0.107 default,proc-macro"],
            false,
        ),
        (
            "the fourth crate at another version",
            &["proc-macro2 v1.0.108 default,proc-macro,span-locations"],
            false,
        ),
        (
            "the fifth crate with its default feature",
            &["quote v1.0.47 default,proc-macro"],
            false,
        ),
        (
            "the fifth crate at another version",
            &["quote v1.0.48 proc-macro"],
            false,
        ),
        (
            "the sixth crate with the features a procedural macro takes",
            &["syn v2.0.119 clone-impls,default,derive,full,parsing,printing,proc-macro"],
            false,
        ),
        (
            "the sixth crate at another version",
            &["syn v2.0.120 clone-impls,default,derive,full,parsing,printing,proc-macro,visit"],
            false,
        ),
        (
            "another byte at a dot of the sixth line",
            &["syn v2x0.119 clone-impls,default,derive,full,parsing,printing,proc-macro,visit"],
            false,
        ),
        (
            "the third crate at another version",
            &["litrs v1.1.1"],
            false,
        ),
        (
            "the third crate with a feature",
            &["litrs v1.1.0 check_suffix"],
            false,
        ),
        (
            "the third line with a longer version",
            &["litrs v1.1.01"],
            false,
        ),
        (
            "a longer name that ends in the third crate's",
            &["xlitrs v1.1.0"],
            false,
        ),
        (
            "another byte at a dot of the third line",
            &["litrs v1x1.0"],
            false,
        ),
        ("the third line behind a space", &[" litrs v1.1.0"], false),
        (
            "the supervisor with no feature",
            &["kept-threads v0.1.0 (crates/kept-threads)"],
            false,
        ),
        (
            "the supervisor with a second feature",
            &["kept-threads v0.1.0 (crates/kept-threads) child,threads"],
            false,
        ),
        (
            "another byte at a dot of the supervisor's line",
            &["kept-threads v0x1.0 (crates/kept-threads) child"],
            false,
        ),
        ("the attribute at another version", &[&newer], false),
        (
            "a longer name that ends in the attribute's",
            &["xunit-test-attribute v0.1.0 (proc-macro) (crates/unit-test-attribute)"],
            false,
        ),
        (
            "another byte at a dot of the attribute's line",
            &["unit-test-attribute v0.1x0 (proc-macro) (crates/unit-test-attribute)"],
            false,
        ),
        ("a seventh crate", &seventh, false),
    ];
    for (row, added, passes) in rows {
        let added: Vec<&[u8]> = added.iter().map(|line| line.as_bytes()).collect();
        judged(row, &added, passes, &[]);
    }
    for (locale, name) in undecodable(dir) {
        let further = [b"extra v0.1.0 (crates/".as_slice(), &name, b")"].concat();
        let row = format!("a further crate whose line is no text under {locale}");
        let set = [
            ("LC_ALL", os("")),
            ("LC_CTYPE", os(locale)),
            ("LC_MESSAGES", os("C")),
        ];
        judged(&row, &[literals.as_bytes(), &further], false, &set);
    }
    let seen = dir.join("seen");
    let used = || {
        let used = match std::fs::read_to_string(&seen) {
            Ok(used) => Some(used),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => panic!("the log of the stand-in: {error}"),
        };
        let _ = std::fs::remove_file(&seen);
        used
    };
    let drops = concat!(
        "#!/bin/sh\nprintf 'grep\\n' >> \"$SEEN\"\n",
        "grep \"$@\" | grep -v -x -F 'indoc v2.0.7'\n",
    );
    executable(&dir.join("bin/lenient"), drops);
    let longer: Vec<&[u8]> = seventh.iter().map(|line| line.as_bytes()).collect();
    let aliased = "alias grep=lenient\ngrep -c x /dev/null || true\n";
    let shadowed = "grep() { lenient \"$@\"; }\ngrep -c x /dev/null || true\n";
    for (row, caller) in [
        ("a seventh crate under the caller's alias of grep", aliased),
        (
            "a seventh crate under the caller's function named grep",
            shadowed,
        ),
    ] {
        let caller = ["shopt -s expand_aliases\n", caller, &script].concat();
        let (found, output) = found(&caller, &longer, &[("SEEN", seen.as_os_str())]);
        assert_eq!(
            (found, used().as_deref()),
            ((Some(1), true, false), Some("grep\n")),
            "{row}: {output}"
        );
    }
    std::fs::create_dir(&locale).unwrap();
    let states = concat!(
        "#!/bin/sh\nprintf '%s\\n' \"${LC_ALL-unset}\" >> \"$SEEN\"\n",
        "PATH=\"${PATH#*:}\" exec grep \"$@\"\n",
    );
    executable(&dir.join("locale/grep"), states);
    let cleared = [DECLARED, "\n"].concat();
    let to = later.find(&cleared).expect("the check of the names") + cleared.len();
    let own = script
        .strip_prefix("set -e -o pipefail\n")
        .expect("the options");
    let block = format!("{}{own})\n", &later[..to]);
    let recorded = [("PATH", stated.as_os_str()), ("SEEN", seen.as_os_str())];
    let scoped = "a calling scope declares a name this block sets\n";
    let named: Vec<&[u8]> = longer[..6].to_vec();
    for (row, caller, passes) in [
        ("no declaration of LC_ALL", block.clone(), true),
        (
            "a name reference on LC_ALL at the top level",
            format!("declare -n LC_ALL=other\n{block}"),
            true,
        ),
        (
            "a name reference on LC_ALL in two calling scopes",
            format!(
                "declare -n LC_ALL=other\ng() {{ local -n LC_ALL=inner; h; }}\nh() {{\n{block}}}\ng\n"
            ),
            false,
        ),
        (
            "LC_ALL declared by the function that runs the block",
            format!("h() {{\nlocal LC_ALL=POSIX\n{block}}}\nh\n"),
            false,
        ),
    ] {
        let (found, output) = found(&caller, &named, &recorded);
        let wanted = match passes {
            true => ((Some(0), false, true), Some("C\nC\nC\nC\nC\nC\n"), false),
            false => ((Some(1), false, false), None, true),
        };
        assert_eq!(
            (found, used().as_deref(), output.ends_with(scoped)),
            wanted,
            "{row}: {output}"
        );
    }
    let caller = format!("hash -p \"$PWD/bin/lenient\" grep\n{block}");
    let (held, output) = found(&caller, &longer, &recorded);
    assert_eq!(
        (held, used().as_deref()),
        ((Some(1), true, false), Some("C\nC\nC\nC\nC\nC\n")),
        "a seventh crate under a location the caller's shell holds for grep: {output}"
    );
    let open = caller.replacen("set -e -o pipefail\nhash -r\n", "set -e -o pipefail\n", 1);
    assert_ne!(open, caller);
    let (found, output) = found(&open, &longer, &recorded);
    let stood_in = used().map(|log| log.lines().filter(|line| *line == "grep").count());
    assert_eq!(
        (found, stood_in),
        ((Some(0), false, true), Some(6)),
        "a seventh crate under a location the caller's shell holds for grep, the table's line taken out: {output}"
    );
}

#[test]
fn the_recipe_s_functions_run_on_stand_ins_pass_what_a_block_admits_and_end_at_what_it_refuses() {
    let [first, later] = blocks();
    let scratch = Scratch::new();
    let dir = scratch.path();
    if ahead_on_path(&[dir]).is_none() {
        println!(
            "not run: the functions' case, whose stand-ins stand under {}, a path that PATH cannot name",
            dir.display()
        );
        return;
    }
    let strict = "set -e -o pipefail\n";
    let package = |name: &str| format!("[[package]]\nname = \"{name}\"\nversion = \"1\"\n\n");
    let exits_2 = "#!/bin/sh\nexit 2\n";

    let adapted = dir.join("adapted");
    std::fs::create_dir_all(adapted.join("bin")).unwrap();
    let script = [
        strict,
        "root=. head=x\ngit() { cat tracked.lock; }\n",
        function(first, "packages"),
        function(first, "adapted"),
        "PATH=\"$STUBS$PATH\" adapted\n",
    ]
    .concat();
    let stubs = format!("{}:", adapted.join("bin").display());
    let (both, one) = (package("a") + &package("b"), package("a"));
    let spelled = "[[package]]\nname = \"a\"\nversion = \"1\"\ndependencies=[\n \"b\",\n]\n\n";
    let rows = [
        ("a package left out", &both, one.clone(), None, true),
        (
            "a package added",
            &both,
            package("a") + &package("c"),
            None,
            false,
        ),
        (
            "a diff that exits 2",
            &both,
            one.clone(),
            Some("diff"),
            false,
        ),
        (
            "a grep that exits 2",
            &both,
            one.clone(),
            Some("grep"),
            false,
        ),
        ("dependencies=[", &both, spelled.to_owned(), None, false),
        (
            "a leading blank",
            &both,
            spelled.replace("dependencies=[", "  dependencies = ["),
            None,
            false,
        ),
        (
            "CRLF line ends",
            &both,
            one.replace('\n', "\r\n"),
            None,
            false,
        ),
        (
            "a tracked name=",
            &both.replace("name = ", "name="),
            one.clone(),
            None,
            false,
        ),
    ];
    for (row, tracked, own, stub, passes) in rows {
        std::fs::write(adapted.join("tracked.lock"), tracked).unwrap();
        std::fs::write(adapted.join("Cargo.lock"), own).unwrap();
        if let Some(name) = stub {
            executable(&adapted.join("bin").join(name), exits_2);
        }
        let set = match stub {
            Some(_) => stubs.as_str(),
            None => "",
        };
        let (code, output) = ran(&adapted, &script, &[("STUBS", os(set))]);
        assert_eq!(code == Some(0), passes, "{row}: {output}");
        let guarded = output.contains("stands outside the forms Cargo writes");
        assert_eq!(
            guarded,
            stub.is_none() && !passes && row != "a package added",
            "{row}"
        );
        if let Some(name) = stub {
            std::fs::remove_file(adapted.join("bin").join(name)).unwrap();
        }
    }
    for (locale, name) in undecodable(dir) {
        let named = [b"[[package]]\nname = \"".as_slice(), &name].concat();
        let own = [one.as_bytes(), &named, b"\"\nversion = \"1\"\n\n"].concat();
        std::fs::write(adapted.join("tracked.lock"), &both).unwrap();
        std::fs::write(adapted.join("Cargo.lock"), own).unwrap();
        let set = [
            ("STUBS", os("")),
            ("LC_ALL", os("")),
            ("LC_CTYPE", os(locale)),
            ("LC_MESSAGES", os("C")),
        ];
        let (code, output) = ran(&adapted, &script, &set);
        let found = (
            code,
            output.contains("\n> "),
            output.contains("stands outside the forms Cargo writes"),
        );
        let row = format!("a package added whose name is no text under {locale}");
        assert_eq!(found, (Some(1), true, false), "{row}: {output}");
    }
    let bulky = |name: &str| {
        let rest =
            "version = \"1\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n";
        format!(
            "[[package]]\nname = \"{name}\"\n{rest}checksum = \"{}\"\n\n",
            "ab".repeat(32)
        )
    };
    let held: String = (0..1000).map(|at| bulky(&format!("held{at}"))).collect();
    let further: String = (0..1000).map(|at| bulky(&format!("more{at}"))).collect();
    let grown = format!("{held}{further}");
    let unwritable = "cannot create temp file for here-document";
    let planted = |row: &str, tracked: &str, own: &str, step: Option<&str>| {
        std::fs::write(adapted.join("tracked.lock"), tracked).unwrap();
        std::fs::write(adapted.join("Cargo.lock"), own).unwrap();
        let limited = match step {
            Some(line) => {
                let limit = format!("  ulimit -f 0\n{line}");
                let planted = script.replacen(line, &limit, 1);
                assert_ne!(planted, script, "{row}");
                format!("trap '' XFSZ\n{planted}")
            }
            None => script.clone(),
        };
        ran(&adapted, &limited, &[("STUBS", os(""))])
    };
    let (code, output) = planted("a thousand packages left out", &grown, &held, None);
    assert_eq!(
        (code, output.contains(unwritable)),
        (Some(0), false),
        "a thousand packages left out"
    );
    let (code, output) = planted("a thousand packages added", &held, &grown, None);
    assert_eq!(
        (code, output.contains(unwritable)),
        (Some(1), false),
        "a thousand packages added"
    );
    let added: Vec<&str> = (output.lines())
        .filter(|line| line.starts_with("> "))
        .collect();
    assert_eq!(added.len(), 1000, "the rows of the packages added");
    let rows: usize = added.iter().map(|line| line.len() + 1).sum();
    let listing = rows - 2 * added.len();
    let capacity = {
        let (_reader, writer) = io::pipe().expect("a pipe");
        // SAFETY: `fcntl` with `F_GETPIPE_SZ` takes a descriptor and touches no memory of the caller.
        let size = unsafe { libc::fcntl(writer.as_raw_fd(), libc::F_GETPIPE_SZ) };
        usize::try_from(size).expect("the capacity of a pipe")
    };
    for (row, step, bytes) in [
        (
            "the comparison's two inputs cannot be written",
            "  change=\"$(",
            listing,
        ),
        (
            "the comparison's rows cannot be written",
            "  rows=\"$(",
            rows,
        ),
        ("the added rows cannot be written", "  added=\"$(", rows),
    ] {
        if bytes <= capacity {
            println!(
                "not run: {row}: the rows of its here-string hold {bytes} bytes, no more than the {capacity} bytes of a pipe"
            );
            continue;
        }
        let (code, output) = planted(row, &held, &grown, Some(step));
        assert_eq!(
            (code, output.contains(unwritable)),
            (Some(1), true),
            "{row}, a here-string whose rows hold {bytes} bytes, above a pipe of {capacity}: {}",
            output.lines().rev().take(3).collect::<Vec<_>>().join("\n")
        );
    }
    let seen = adapted.join("seen");
    let logs = "#!/bin/sh\nprintf '%s\\n' \"$1\" >> \"$SEEN\"\nexec \"$@\"\n";
    executable(&adapted.join("bin/seen"), logs);
    let aliased = concat!(
        "PATH=\"$STUBS$PATH\"\nshopt -s expand_aliases\n",
        "alias diff='seen diff -u' grep='seen grep --color=always'\n",
        "diff /dev/null /dev/null\ngrep -c x /dev/null || true\n",
    );
    let shadowed = concat!(
        "PATH=\"$STUBS$PATH\"\n",
        "diff() { seen diff -u \"$@\"; }\ngrep() { seen grep --color=always \"$@\"; }\n",
        "diff /dev/null /dev/null\ngrep -c x /dev/null || true\n",
    );
    for (row, caller) in [
        ("the caller's aliases of diff and grep", aliased),
        ("the caller's functions named diff and grep", shadowed),
    ] {
        std::fs::write(adapted.join("tracked.lock"), &both).unwrap();
        std::fs::write(adapted.join("Cargo.lock"), package("a") + &package("c")).unwrap();
        let _ = std::fs::remove_file(&seen);
        let set = [("STUBS", os(&stubs)), ("SEEN", seen.as_os_str())];
        let (code, output) = ran(&adapted, &[caller, &script].concat(), &set);
        let used = std::fs::read_to_string(&seen).unwrap_or_default();
        assert_eq!(
            (code, output.contains("\n> "), used.as_str()),
            (Some(1), true, "diff\ngrep\n"),
            "{row}: {output}"
        );
    }
    let unified =
        "#!/bin/sh\nprintf 'diff\\n' >> \"$SEEN\"\nPATH=\"${PATH#*:}\" exec diff -u \"$@\"\n";
    let silent = "#!/bin/sh\nprintf 'diff\\n' >> \"$SEEN\"\nexit 1\n";
    let rewritten = concat!(
        "#!/bin/sh\nprintf 'diff\\n' >> \"$SEEN\"\n",
        "PATH=\"${PATH#*:}\" diff \"$@\" | sed 's/^> /+ /'\n",
    );
    for (row, standin) in [
        ("a diff on the PATH that prints the unified format", unified),
        (
            "a diff on the PATH that prints no line for inputs that differ",
            silent,
        ),
        (
            "a diff on the PATH that prints the added row in another form beside a row left out",
            rewritten,
        ),
    ] {
        std::fs::write(adapted.join("tracked.lock"), &both).unwrap();
        std::fs::write(adapted.join("Cargo.lock"), package("a") + &package("c")).unwrap();
        executable(&adapted.join("bin/diff"), standin);
        let _ = std::fs::remove_file(&seen);
        let set = [("STUBS", os(&stubs)), ("SEEN", seen.as_os_str())];
        let (code, output) = ran(&adapted, &script, &set);
        let used = std::fs::read_to_string(&seen).unwrap_or_default();
        std::fs::remove_file(adapted.join("bin/diff")).unwrap();
        assert_eq!(
            (code, output.contains("adapted: packages"), used.as_str()),
            (Some(1), false, "diff\n"),
            "{row}: {output}"
        );
    }
    let unpiped = "cannot make pipe for command substitution";
    for (row, step) in [
        (
            "no pipe for the substitution of the comparison",
            "  change=\"$(",
        ),
        (
            "no pipe for the substitution that counts the lines of another form",
            "  other=\"$(",
        ),
        ("no pipe for the substitution of the rows", "  rows=\"$("),
        (
            "no pipe for the substitution that counts the added rows",
            "  added=\"$(",
        ),
    ] {
        std::fs::write(adapted.join("tracked.lock"), &both).unwrap();
        std::fs::write(adapted.join("Cargo.lock"), package("a") + &package("c")).unwrap();
        let at = script.find(step).expect(row);
        let mut end = at;
        loop {
            end += script[end..].find('\n').expect("the step's end") + 1;
            if !script[..end].ends_with("\\\n") {
                break;
            }
        }
        let limited = format!(
            "{}  ulimit -S -n 3\n{}  ulimit -S -n 64\n{}",
            &script[..at],
            &script[at..end],
            &script[end..]
        );
        let (code, output) = ran(&adapted, &limited, &[("STUBS", os(""))]);
        assert_eq!(
            (code, output.contains(unpiped)),
            (Some(1), true),
            "{row}: {output}"
        );
    }

    let reads = dir.join("reads");
    std::fs::create_dir(&reads).unwrap();
    let line = "test result: ok. 1 passed; 0 failed; x";
    for (bytes, exit, want, passes) in [
        (100, 0, 0, true),
        (65_535, 0, 0, true),
        (65_536, 0, 0, false),
        (70_000, 0, 0, false),
        (100, 3, 0, false),
        (100, 101, 101, true),
    ] {
        let filler = bytes - line.len() - 1;
        let probe = format!(
            "#!/bin/bash\nhead -c {filler} /dev/zero | tr '\\0' a\nprintf '\\n{line}'\nexit {exit}\n"
        );
        executable(&reads.join("probe"), &probe);
        let script = [
            strict,
            "probe=x\n",
            function(later, "reads"),
            &format!("reads {want} \"$PWD/probe\" 'test result: ok\\. 1 passed; 0 failed; .*'\n"),
        ]
        .concat();
        let (code, output) = ran(&reads, &script, &[]);
        assert_eq!(
            code == Some(0),
            passes,
            "{bytes} bytes, exit {exit}: {output}"
        );
    }

    for (row, padding, passes) in [
        (
            "NUL bytes behind the result line, under the cap",
            65_000,
            true,
        ),
        (
            "NUL bytes behind the result line, past the cap",
            70_000,
            false,
        ),
    ] {
        let probe =
            format!("#!/bin/bash\nprintf '{line}\\n'\nhead -c {padding} /dev/zero\nexit 0\n");
        executable(&reads.join("probe"), &probe);
        let script = [
            strict,
            "probe=x\n",
            function(later, "reads"),
            "reads 0 \"$PWD/probe\" 'test result: ok\\. 1 passed; 0 failed; .*'\n",
        ]
        .concat();
        let (code, output) = ran(&reads, &script, &[]);
        assert_eq!(
            code == Some(0),
            passes,
            "{row}: exit {code:?}, {} bytes",
            output.len()
        );
    }

    let depends = dir.join("depends");
    let standin = ahead_on_path(&[&depends.join("bin")]).expect("a directory that PATH names");
    std::fs::create_dir_all(depends.join("bin")).unwrap();
    let cargo = "#!/bin/sh\ntest -n \"$ROWS\" || exit 101\ncat \"$ROWS\"\n";
    executable(&depends.join("bin/cargo"), cargo);
    let script = [
        strict,
        "listed=\"$LISTED\"\n",
        function(later, "depends"),
        DEPENDS[1],
        "\n",
    ]
    .concat();
    let named = "kept-threads v0.1.0 (crates/kept-threads) child";
    let own = "kept-threads v0.1.0 (/root/crates/kept-threads)\n";
    let listed = depends.join("rows");
    let elsewhere = "libc v0.2.191 (https://example.invalid/libc?rev=0123#0123abcd)";
    let registry = "libc v0.2.191 (registry `https://registry.example.invalid/index`)";
    for (row, rows, names, resolves, wanted) in [
        (
            "the recorded set",
            "libc v0.2.191\nloom v0.7.2\n",
            named,
            true,
            None,
        ),
        (
            "one package listed twice",
            "libc v0.2.191\nloom v0.7.2\nlibc v0.2.191 (*)\n",
            named,
            true,
            None,
        ),
        (
            "two packages of one name",
            "libc v0.2.189\nlibc v0.2.191\nloom v0.7.2\n",
            named,
            true,
            Some("libc v0.2.189,libc v0.2.191,loom v0.7.2".to_owned()),
        ),
        (
            "a third dependency",
            "libc v0.2.191\nloom v0.7.2\nquote v1.0.47\n",
            named,
            true,
            Some("libc v0.2.191,loom v0.7.2,quote v1.0.47".to_owned()),
        ),
        (
            "an allowed name at another version",
            "libc v0.2.192\nloom v0.7.2\n",
            named,
            true,
            Some("libc v0.2.192,loom v0.7.2".to_owned()),
        ),
        (
            "an allowed name from another source",
            &format!("{elsewhere}\nloom v0.7.2\n"),
            named,
            true,
            Some(format!("{elsewhere},loom v0.7.2")),
        ),
        (
            "an allowed name from another registry",
            &format!("{registry}\nloom v0.7.2\n"),
            named,
            true,
            Some(format!("{registry},loom v0.7.2")),
        ),
        (
            "an unnamed crate",
            "",
            "other v1 (crates/other)",
            false,
            None,
        ),
        ("Cargo fails", "", named, false, Some(String::new())),
        ("an empty listing", "", "", true, Some(String::new())),
    ] {
        std::fs::write(&listed, [own, rows].concat()).unwrap();
        let read = match resolves {
            true => listed.as_os_str(),
            false => os(""),
        };
        let set = [
            ("PATH", standin.as_os_str()),
            ("LISTED", os(names)),
            ("ROWS", read),
        ];
        let (code, output) = ran(&depends, &script, &set);
        let said = (output.split_once("with the dependencies: ")).map(|(_, read)| read.trim_end());
        match wanted {
            None => assert_eq!((code, said), (Some(0), None), "{row}: {output}"),
            Some(wanted) => {
                let wanted = Some(wanted.as_str()).filter(|wanted| !wanted.is_empty());
                assert_eq!((code, said), (Some(1), wanted), "{row}: {output}");
            }
        }
    }

    let renames = dir.join("units.bind.measure.renames");
    let kind = renames.join("kind");
    let tails = [first, later].map(|block| {
        let held = block.find(&format!("\n{HELD_COPY}\n"));
        let from = held.or_else(|| block.find(&format!("\n{LOCKSUM}\n")));
        let from = from.expect("the tail") + 1;
        block[from..].strip_suffix("\n)").expect("the block's end")
    });
    let segment = tails[0];
    let from = later.find("regular \"$kind/start-form.lock\" \"$kind/closure.txt\"\nlocksum=\"$(");
    let later_segment = &later[from.expect("the tail's first read of the kind")..];
    let later_segment = later_segment.strip_suffix("\n)").expect("the block's end");
    let vacated = "rm -f -- \"$copy\"\n";
    let from = later.find("test ! -L \"$kind\"\n").expect("the lock");
    let to = later.find("\nlisted=").expect("the listing");
    let locking = &later[from..to];
    let staging = concat!(
        "\ncd tree\n",
        "copy=\"$kind/measure-",
        trees!(),
        "\" kept=\"$kind/bind-",
        trees!(),
        "\" pair=\"$kind/pair-",
        trees!(),
        ".sha256\"\n",
        "staged= paired= earlier= summed= counted= made= mated=\ntrap undo EXIT\n",
        "staged=\"$(mktemp -u \"$kind/measure.XXXXXX\")\"\nset -C; mask=\"$(umask)\"; umask 077; exec 7> \"$staged\"; umask \"$mask\"; set +C\n",
        "test ! -f /dev/fd/7 || made=\"$(stat -L -c %d:%i /dev/fd/7)\"\necho \"$BUILD-measure\" >&7\nexec 7< /dev/fd/7\n",
        "digest=\"$(sha256sum < /dev/fd/7)\"\nsymbols=\"${digest%% *}  passed\"\n",
        "paired=\"$(mktemp -u \"$kind/bind.XXXXXX\")\"\nset -C; mask=\"$(umask)\"; umask 077; exec 8> \"$paired\"; umask \"$mask\"; set +C\n",
        "test ! -f /dev/fd/8 || mated=\"$(stat -L -c %d:%i /dev/fd/8)\"\necho \"$BUILD-binder\" >&8\nexec 8< /dev/fd/8\n",
        "second=\"$(sha256sum < /dev/fd/8)\"\n",
    );
    let helpers_in = |block: &str| {
        [
            function(block, "plain"),
            function(block, "regular"),
            function(block, "fresh"),
            function(block, "owned"),
            function(block, "undo"),
            "kind=\"$PWD/kind\" root=\"$PWD\"\n",
        ]
        .concat()
    };
    let (helpers, later_helpers) = (helpers_in(first), helpers_in(later));
    let helpers_of = |tail: &str| match tail == tails[1] || tail == later_segment {
        true => later_helpers.clone(),
        false => helpers.clone(),
    };
    let fresh = || {
        renew(&scratch, &renames, false);
        std::fs::create_dir_all(scratch.held_at(&renames.join("tree"))).unwrap();
        std::fs::create_dir(scratch.held_at(&kind)).unwrap();
        for file in [
            "kind/start-form.lock",
            "kind/closure.txt",
            "tree/Cargo.lock",
        ] {
            std::fs::write(scratch.held_at(&renames.join(file)), "kept\n").unwrap();
        }
        launched(&renames);
    };
    let published = |build: &str, setup: &str, tail: &str| {
        let helpers = helpers_of(tail);
        let script = [strict, &helpers, locking, staging, setup, "\n", tail, "\n"].concat();
        ran(&renames, &script, &[("BUILD", os(build))])
    };
    let copies = |kind: &std::path::Path| {
        let of = |name: &str| {
            let held = held_by(kind);
            let found = held.iter().find(|(held, _)| held == name);
            found.map(|(_, text)| text.clone())
        };
        (
            of(MEASURE),
            of(BINDER),
            held_by(kind)
                .iter()
                .filter(|(held, _)| held != CHECKED_FILE)
                .count(),
        )
    };
    let pair = |build: &str| {
        (
            Some(format!("{build}-measure")),
            Some(format!("{build}-binder")),
            7,
        )
    };
    let count_line = |build: &str| {
        let digest = sha256_of(format!("{build}-measure\n").as_bytes());
        format!("{digest}  codegen-units=1\n")
    };
    let count_file = kind.join(COUNT);
    let counted = |build: &str| std::fs::read_to_string(&count_file).unwrap() == count_line(build);
    let into = dir.join("into");
    let kept = dir.join("receipt");
    let receipt_of = |build: &str| {
        let measure = sha256_of(format!("{build}-measure\n").as_bytes());
        let binder = sha256_of(format!("{build}-binder\n").as_bytes());
        format!(
            "trees {TREES}\n{measure}  {MEASURE}\n{binder}  {BINDER}\n{measure}  codegen-units=1\n"
        )
    };
    let keep = |build: &str| std::fs::write(&kept, receipt_of(build)).unwrap();
    let quiet = |output: &str| !output.contains("  codegen-units=1\n");
    let read = || {
        renew(&scratch, &into, true);
        let set = [
            ("kind", kind.as_os_str()),
            ("trees", os(TREES)),
            ("into", into.as_os_str()),
            ("receipt", kept.as_os_str()),
        ];
        let (code, output) = ran(&renames, &[reader(), "\n"].concat(), &set);
        (code, held_by(&into), output)
    };
    let taken = |build: &str| {
        vec![
            (BINDER.to_owned(), format!("{build}-binder")),
            (MEASURE.to_owned(), format!("{build}-measure")),
        ]
    };
    let killed = "mv() { case \"${3##*/}\" in bind.*) kill -KILL $$; sleep 0.2 ;; *) command mv \"$@\" ;; esac; }";
    let gate = dir.join("gate");
    std::fs::create_dir_all(gate.join("bin")).unwrap();
    let waits = concat!(
        "#!/bin/bash\ncase \"${3##*/}\" in \"$GATE_AT\".*)\n  : > \"$GATE/waiting\"\n",
        "  for _ in {1..12000}; do test ! -e \"$GATE/go\" || break; sleep 0.01; done\n",
        "  test -e \"$GATE/go\" || { echo \"the wait for the gate's release\" > \"$GATE/ran-out\"; exit 1; } ;;\n",
        "esac\nPATH=\"${PATH#*:}\" exec mv \"$@\"\n",
    );
    executable(&gate.join("bin/mv"), waits);
    let gated = |at: &str| {
        format!(
            concat!(
                "export GATE=\"{gate}\" GATE_AT={at}\n",
                "rm -f \"$GATE/waiting\" \"$GATE/go\" \"$GATE/ran-out\"\n",
                "PATH=\"$GATE/bin:$PATH\"\n",
            ),
            gate = gate.display(),
            at = at
        )
    };
    let signaled = |signal: &str, at: &str| {
        format!(
            concat!(
                "{gated}",
                "(for _ in {{1..12000}}; do test ! -e \"$GATE/waiting\" || break; sleep 0.01; done\n",
                " test -e \"$GATE/waiting\" || echo \"the wait for the rename's gate\" > \"$GATE/ran-out\"\n",
                " test -e \"$GATE/waiting\"; kill -{signal} $$; : > \"$GATE/go\") &",
            ),
            gated = gated(at),
            signal = signal
        )
    };
    let failing = "mv() { case \"${3##*/}\" in bind.*) return 1 ;; *) command mv \"$@\" ;; esac; }";
    let ran_out = || std::fs::read_to_string(gate.join("ran-out")).unwrap_or_default();

    fresh();
    let (code, output) = published("first", ":", segment);
    assert_eq!((code, copies(&kind)), (Some(0), pair("first")), "{output}");
    assert!(counted("first"), "{output}");
    let earlier = "the earlier pair passes its check\n";
    assert!(
        verifies(&kind) && !output.contains("the earlier pair "),
        "{output}"
    );
    let (code, output) = published("second", ":", segment);
    assert_eq!((code, copies(&kind)), (Some(0), pair("second")), "{output}");
    assert!(verifies(&kind) && output.contains(earlier), "{output}");
    let (code, output) = published("third", failing, segment);
    assert_eq!((code, copies(&kind)), (Some(1), pair("second")), "{output}");
    assert!(verifies(&kind));
    assert!(quiet(&output), "a count line behind a refusal: {output}");
    for (build, signal, at, tail) in [
        ("fourth", "HUP", "bind", tails[1]),
        ("fifth", "TERM", "bind", tails[1]),
        ("sixth", "USR1", "bind", tails[1]),
        ("seventh", "TERM", "units", tails[1]),
        ("eighth", "HUP", "bind", tails[0]),
        ("ninth", "TERM", "bind", tails[0]),
        ("tenth", "USR1", "measure", tails[0]),
    ] {
        let setup = match tail == tails[1] {
            true => [vacated, &signaled(signal, at)].concat(),
            false => signaled(signal, at),
        };
        let (code, output) = published(build, &setup, tail);
        assert_eq!(
            ran_out(),
            "",
            "{build}: this wait of 120 seconds ran out: {output}"
        );
        let found = (code, copies(&kind));
        assert_eq!(found, (Some(0), pair(build)), "{build}: {output}");
        assert!(
            verifies(&kind) && gate.join("go").exists(),
            "{build}: {output}"
        );
    }
    keep("tenth");
    let (code, taken_files, output) = read();
    assert_eq!((code, taken_files), (Some(0), taken("tenth")), "{output}");
    assert!(output.ends_with(&count_line("tenth")), "{output}");
    let (code, output) = published("eleventh", killed, segment);
    let halved = (
        Some("eleventh-measure".to_owned()),
        Some("tenth-binder".to_owned()),
        11,
    );
    assert_eq!((code, copies(&kind)), (None, halved), "{output}");
    assert!(!verifies(&kind));
    let (code, taken_files, output) = read();
    assert_eq!((code, taken_files), (Some(1), Vec::new()), "{output}");
    assert!(
        output.contains(concat!("measure-", trees!(), ": FAILED")),
        "{output}"
    );
    assert!(quiet(&output), "a count line behind a refusal: {output}");
    let (code, output) = published("twelfth", ":", segment);
    let replaced = (pair("twelfth").0, pair("twelfth").1, 11);
    assert_eq!((code, copies(&kind)), (Some(0), replaced), "{output}");
    assert!(
        verifies(&kind) && output.contains("the earlier pair fails its check"),
        "{output}"
    );
    assert!(!output.contains(earlier), "{output}");
    let (code, taken_files, output) = read();
    let unkept = "receipt is not the receipt of ";
    let found = (code, taken_files, output.contains(unkept));
    let row = "the twelfth pair read with the tenth's receipt";
    assert_eq!(found, (Some(1), Vec::new(), true), "{row}: {output}");
    assert!(quiet(&output), "{row}: {output}");
    keep("twelfth");
    let (code, taken_files, output) = read();
    assert_eq!((code, taken_files), (Some(0), taken("twelfth")), "{output}");

    let own = count_line("twelfth");
    let unread = concat!("measure-", trees!(), ".units does not hold the digest of ");
    for (row, text) in [
        ("no count file", None),
        ("another copy's digest", Some(count_line("tenth"))),
        ("another count", Some(own.replacen("=1\n", "=16\n", 1))),
        ("a trailing blank line", Some(format!("{own}\n"))),
        ("no line end", Some(own.trim_end().to_owned())),
    ] {
        match &text {
            Some(text) => std::fs::write(&count_file, text).unwrap(),
            None => std::fs::remove_file(&count_file).unwrap(),
        }
        let (code, taken_files, output) = read();
        let found = (code, taken_files, output.contains(unread));
        assert_eq!(found, (Some(1), Vec::new(), true), "{row}: {output}");
        assert!(
            quiet(&output),
            "{row}: a count line behind a refusal: {output}"
        );
    }
    std::fs::write(&count_file, &own).unwrap();
    let (code, taken_files, output) = read();
    assert_eq!((code, taken_files), (Some(0), taken("twelfth")), "{output}");
    assert!(output.ends_with(&own), "{output}");

    let rows = std::fs::read_to_string(kind.join(PAIR)).unwrap();
    let other = rows.replace("-a6887b", "-b6887b");
    let third = format!("{rows}{}", rows.lines().next().unwrap());
    let spaced = rows.replacen("  ", " ", 1);
    let trailed = format!("{rows}\n\n");
    let parted = rows.replacen('\n', "\n\n", 1);
    for (row, pair_file, lock, admitted) in [
        ("no pair file", None, true, false),
        ("another pair's names", Some(&other), true, false),
        ("a third row", Some(&third), true, false),
        ("one space in a row", Some(&spaced), true, false),
        ("an empty line between the rows", Some(&parted), true, false),
        ("no lock file", Some(&rows), false, false),
        (
            "empty lines behind the second row",
            Some(&trailed),
            true,
            true,
        ),
        ("the pair as it was written", Some(&rows), true, true),
    ] {
        let _ = std::fs::remove_file(kind.join(PAIR));
        let _ = std::fs::remove_file(kind.join(".publish.lock"));
        if let Some(text) = pair_file {
            std::fs::write(kind.join(PAIR), text).unwrap();
        }
        if lock {
            std::fs::write(kind.join(".publish.lock"), "").unwrap();
        }
        let (code, taken_files, output) = read();
        let wanted = match admitted {
            true => (Some(0), taken("twelfth")),
            false => (Some(1), Vec::new()),
        };
        assert_eq!((code, taken_files), wanted, "{row}: {output}");
        assert_eq!(quiet(&output), !admitted, "{row}: {output}");
    }
    let within = "timeout -k 5 20 bash -c \"$READER\"\n";
    let bounded = |row: &str| {
        renew(&scratch, &into, true);
        let text = [reader(), "\n"].concat();
        let set = [
            ("kind", kind.as_os_str()),
            ("trees", os(TREES)),
            ("into", into.as_os_str()),
            ("receipt", kept.as_os_str()),
            ("READER", os(&text)),
        ];
        let (code, output) = ran(&renames, within, &set);
        assert_ne!(
            code,
            Some(124),
            "{row}: the reader outlived its limit of 20 seconds: {output}"
        );
        (code, held_by(&into), output)
    };
    let no_file = " is no regular file\n";
    let named = [
        ("MEASURE", os(MEASURE)),
        ("BINDER", os(BINDER)),
        ("PAIR", os(PAIR)),
        ("COUNT", os(COUNT)),
    ];
    let count_kept = "mv \"$COUNT\" ../count.kept\n";
    let count_back = "rm \"$COUNT\"\nmv ../count.kept \"$COUNT\"\n";
    let pair_kept = "mv \"$PAIR\" ../pair.kept\n";
    let pair_back = "rm \"$PAIR\"\nmv ../pair.kept \"$PAIR\"\n";
    for (row, keep, plant, back, told) in [
        (
            "a FIFO at the count file's name",
            count_kept,
            "mkfifo \"$COUNT\"\n",
            count_back,
            unread,
        ),
        (
            "a link to a valid count file",
            count_kept,
            "ln -s ../count.kept \"$COUNT\"\n",
            count_back,
            unread,
        ),
        (
            "a FIFO at the pair file's name",
            pair_kept,
            "mkfifo \"$PAIR\"\n",
            pair_back,
            no_file,
        ),
        (
            "a link to the pair file",
            pair_kept,
            "ln -s ../pair.kept \"$PAIR\"\n",
            pair_back,
            no_file,
        ),
        (
            "a link to the measure copy",
            "mv \"$MEASURE\" ../measure.kept\n",
            "ln -s ../measure.kept \"$MEASURE\"\n",
            "rm \"$MEASURE\"\nmv ../measure.kept \"$MEASURE\"\n",
            no_file,
        ),
        (
            "a link to the binder's copy",
            "mv \"$BINDER\" ../bind.kept\n",
            "ln -s ../bind.kept \"$BINDER\"\n",
            "rm \"$BINDER\"\nmv ../bind.kept \"$BINDER\"\n",
            no_file,
        ),
    ] {
        let planted = ran(&kind, &[strict, keep, plant].concat(), &named);
        assert_eq!(planted.0, Some(0), "{row}: {}", planted.1);
        let (code, taken_files, output) = bounded(row);
        let found = (code, taken_files, output.contains(told));
        assert_eq!(found, (Some(1), Vec::new(), true), "{row}: {output}");
        assert!(
            quiet(&output),
            "{row}: a count line behind a refusal: {output}"
        );
        let restored = ran(&kind, &[strict, back].concat(), &named);
        assert_eq!(restored.0, Some(0), "{row}: {}", restored.1);
        let (code, taken_files, output) = bounded(row);
        assert_eq!(
            (code, taken_files),
            (Some(0), taken("twelfth")),
            "{row}, put back: {output}"
        );
    }
    let reached = concat!(
        "pair-",
        trees!(),
        ".sha256 reaches the bound of 4096 bytes\n"
    );
    let zeroed = concat!(
        "pair-",
        trees!(),
        ".sha256 holds a NUL or a byte of value 1\n"
    );
    for (row, size, filler, told) in [
        ("a pair file one byte under the bound", 4095, "\n", None),
        ("a pair file at the bound", 4096, "\n", Some(reached)),
        (
            "a pair file at the bound that holds one NUL",
            4096,
            "\0",
            Some(reached),
        ),
        (
            "a pair file one byte under the bound that holds one NUL",
            4095,
            "\0",
            Some(zeroed),
        ),
        (
            "a pair file under the bound with a byte of value 1 behind its rows",
            400,
            "\u{1}",
            Some(zeroed),
        ),
    ] {
        let padded = format!("{rows}{filler}{}", "\n".repeat(size - rows.len() - 1));
        assert_eq!(padded.len(), size, "{row}");
        std::fs::write(kind.join(PAIR), padded).unwrap();
        let (code, taken_files, output) = bounded(row);
        let wanted = match told {
            None => (Some(0), taken("twelfth"), true),
            Some(_) => (Some(1), Vec::new(), true),
        };
        let named = told.is_none_or(|told| output.contains(told));
        assert_eq!((code, taken_files, named), wanted, "{row}: {output}");
        assert_eq!(quiet(&output), told.is_some(), "{row}: {output}");
    }
    std::fs::write(kind.join(PAIR), &rows).unwrap();
    std::fs::write(&count_file, count_line("tenth")).unwrap();
    for (row, errors) in [
        ("the standard error full", "2> /dev/full"),
        ("the standard error closed", "2>&-"),
    ] {
        renew(&scratch, &into, true);
        let text = [reader(), "\n"].concat();
        let set = [
            ("kind", kind.as_os_str()),
            ("trees", os(TREES)),
            ("into", into.as_os_str()),
            ("receipt", kept.as_os_str()),
            ("READER", os(&text)),
        ];
        let script = format!("bash -c \"$READER\" {errors}\n");
        let (code, output) = ran(&renames, &script, &set);
        assert_eq!(
            (code, held_by(&into)),
            (Some(1), Vec::new()),
            "another copy's digest, {row}: {output}"
        );
        assert!(
            quiet(&output),
            "{row}: a count line behind a refusal: {output}"
        );
    }
    std::fs::write(&count_file, &own).unwrap();
    let (code, taken_files, output) = read();
    assert_eq!((code, taken_files), (Some(0), taken("twelfth")), "{output}");
    let checked = concat!(
        "sha256sum() { case \"$1\" in --strict) command sha256sum \"$@\" >&2 ;; ",
        "*) command sha256sum \"$@\" ;; esac; }\n",
    );
    for (row, target, code, left) in [
        (
            "the last print on a full device",
            "/dev/full",
            Some(1),
            Vec::new(),
        ),
        (
            "the last print on the null device",
            "/dev/null",
            Some(0),
            taken("twelfth"),
        ),
    ] {
        renew(&scratch, &into, true);
        let text = [checked, reader(), "\n"].concat();
        let set = [
            ("kind", kind.as_os_str()),
            ("trees", os(TREES)),
            ("into", into.as_os_str()),
            ("receipt", kept.as_os_str()),
            ("READER", os(&text)),
        ];
        let script = format!("bash -c \"$READER\" > {target}\n");
        let (ended, output) = ran(&renames, &script, &set);
        assert_eq!((ended, held_by(&into)), (code, left), "{row}: {output}");
        let verified = output.contains(concat!("measure-", trees!(), ": OK"));
        assert!(verified && quiet(&output), "{row}: {output}");
    }
    renew(&scratch, &into, true);
    let text = [checked, reader(), "\n"].concat();
    let set = [
        ("kind", kind.as_os_str()),
        ("trees", os(TREES)),
        ("into", into.as_os_str()),
        ("receipt", kept.as_os_str()),
        ("READER", os(&text)),
    ];
    let closed = "exec 3> >(exit 0)\nwait $!\nbash -c \"$READER\" >&3\n";
    let (ended, output) = ran(&renames, closed, &set);
    let row = "the last print on a pipe whose reader has gone";
    assert_eq!(
        (ended, held_by(&into)),
        (Some(1), Vec::new()),
        "{row}: {output}"
    );
    let verified = output.contains(concat!("measure-", trees!(), ": OK"));
    assert!(verified && quiet(&output), "{row}: {output}");
    renew(&scratch, &into, true);
    let filled = dir.join("filled");
    let mut set = set.to_vec();
    set.push(("OUT", filled.as_os_str()));
    let limited =
        "ulimit -f 1\nhead -c 1024 /dev/zero > \"$OUT\"\nbash -c \"$READER\" >> \"$OUT\"\n";
    let (ended, output) = ran(&renames, limited, &set);
    let row = "the last print past a file-size limit";
    assert_eq!(
        (ended, held_by(&into)),
        (Some(1), Vec::new()),
        "{row}: {output}"
    );
    let verified = output.contains(concat!("measure-", trees!(), ": OK"));
    assert!(verified && quiet(&output), "{row}: {output}");
    assert_eq!(std::fs::read(&filled).unwrap(), [0; 1024], "{row}");
    std::fs::write(into.join(MEASURE), "the reader's own\n").unwrap();
    let set = [
        ("kind", kind.as_os_str()),
        ("trees", os(TREES)),
        ("into", into.as_os_str()),
        ("receipt", kept.as_os_str()),
    ];
    let (code, output) = ran(&renames, &[reader(), "\n"].concat(), &set);
    assert_eq!(code, Some(1), "{output}");
    assert!(quiet(&output), "a count line behind a refusal: {output}");
    let standing = std::fs::read_to_string(into.join(MEASURE)).unwrap();
    assert_eq!(standing, "the reader's own\n");
    renew(&scratch, &into, true);
    let victims = [dir.join("victim-measure"), dir.join("victim-binder")];
    for victim in &victims {
        std::fs::write(victim, "victim\n").unwrap();
        std::fs::set_permissions(victim, PermissionsExt::from_mode(0o600)).unwrap();
    }
    let stood = |victim: &std::path::Path| {
        let meta = std::fs::symlink_metadata(victim).ok();
        let mode = meta.map(|meta| meta.permissions().mode() & 0o7777);
        (std::fs::read_to_string(victim).ok(), mode)
    };
    let untouched = (Some("victim\n".to_owned()), Some(0o600));
    let planted =
        |put: &str| format!("flock() {{\n  command flock \"$@\" || return\n  {put}\n}}\n");
    for (name, victim, at) in [
        (MEASURE, &victims[0], "$measure"),
        (BINDER, &victims[1], "$binder"),
    ] {
        renew(&scratch, &into, true);
        let behind = planted(&format!("ln -s \"$VICTIM\" \"$into/{at}\""));
        let set = [
            ("kind", kind.as_os_str()),
            ("trees", os(TREES)),
            ("into", into.as_os_str()),
            ("receipt", kept.as_os_str()),
            ("VICTIM", victim.as_os_str()),
        ];
        let (code, output) = ran(&renames, &[behind.as_str(), reader(), "\n"].concat(), &set);
        let refused = format!("{}/{name}{REFUSED_OPEN}", into.display());
        assert_eq!(
            (
                code,
                output.lines().any(|line| line.ends_with(&refused)),
                stood(victim),
                held_by(&into),
            ),
            (
                Some(1),
                true,
                untouched.clone(),
                vec![(name.to_owned(), "no regular file".to_owned())]
            ),
            "a link put at {name} in `into` behind the reader's check: the shell refuses that open, \
             the link's target keeps its bytes and mode, and the link alone stands: {output}"
        );
        assert!(quiet(&output), "a count line behind a refusal: {output}");
    }
    for (name, at) in [(MEASURE, "$measure"), (BINDER, "$binder")] {
        renew(&scratch, &into, true);
        let behind = planted(&format!("echo the other reader copy > \"$into/{at}\""));
        let set = [
            ("kind", kind.as_os_str()),
            ("trees", os(TREES)),
            ("into", into.as_os_str()),
            ("receipt", kept.as_os_str()),
        ];
        let (code, output) = ran(&renames, &[behind.as_str(), reader(), "\n"].concat(), &set);
        assert_eq!(
            (code, held_by(&into)),
            (
                Some(1),
                vec![(name.to_owned(), "the other reader copy".to_owned())]
            ),
            "a second reader's copy put at {name} in the same `into` behind the check: the \
             reader removes the copy it created alone, and the other copy stands: {output}"
        );
        assert!(quiet(&output), "a count line behind a refusal: {output}");
    }
    let modes = dir.join("modes");
    let recorded = "cat() {\n  test $# != 2 || test \"$1\" != -- || command stat -c %a -- \"$into/$measure\" \
                    \"$into/$binder\" >> \"$MODES\" || return 1\n  command cat \"$@\"\n}\n";
    for (row, stub, code, modes_read) in [
        (
            "under a umask of 0002",
            "umask 0002\n",
            Some(0),
            "600\n600\n600\n600\n",
        ),
        (
            "under a umask of 0002 that the reader cannot narrow",
            "umask 0002\numask() { :; }\n",
            Some(1),
            "",
        ),
    ] {
        renew(&scratch, &into, true);
        let _ = std::fs::remove_file(&modes);
        let set = [
            ("kind", kind.as_os_str()),
            ("trees", os(TREES)),
            ("into", into.as_os_str()),
            ("receipt", kept.as_os_str()),
            ("MODES", modes.as_os_str()),
        ];
        let script = [stub, recorded, reader(), "\n"].concat();
        let (ended, output) = ran(&renames, &script, &set);
        let left = match code {
            Some(0) => taken("twelfth"),
            _ => Vec::new(),
        };
        assert_eq!(
            (
                ended,
                std::fs::read_to_string(&modes).unwrap_or_default(),
                held_by(&into)
            ),
            (code, modes_read.to_owned(), left),
            "{row}: each copy reads mode 0600 ahead of its first write, or the reader ends ahead of \
             it: {output}"
        );
    }
    let traced = dir.join("traced");
    let tracing = "cat() {\n  printf 'cat %s\\n' \"$*\" >> \"$TRACE\"\n  test ! -p /dev/stdout || return 1\n  \
                   command cat \"$@\"\n}\n";
    for (name, at) in [(MEASURE, "$measure"), (BINDER, "$binder")] {
        renew(&scratch, &into, true);
        let _ = std::fs::remove_file(&traced);
        let drained = format!(
            "mkfifo -m 600 \"$into/{at}\"\n  timeout --foreground 30 cat -- \"$into/{at}\" > /dev/null 2>&1 < /dev/null &"
        );
        let set = [
            ("kind", kind.as_os_str()),
            ("trees", os(TREES)),
            ("into", into.as_os_str()),
            ("receipt", kept.as_os_str()),
            ("TRACE", traced.as_os_str()),
        ];
        let script = [planted(&drained).as_str(), tracing, reader(), "\n"].concat();
        let (code, output) = ran(&renames, &script, &set);
        assert_eq!(
            (
                code,
                std::fs::read_to_string(&traced).unwrap_or_default(),
                held_by(&into),
            ),
            (
                Some(1),
                String::new(),
                vec![(name.to_owned(), "no regular file".to_owned())]
            ),
            "a FIFO of mode 0600 put at {name} in `into` behind the reader's check: the open takes it \
             as it finds it, the descriptor's guard ends the reader ahead of every write, and the FIFO \
             alone stands in `into`: {output}"
        );
        assert!(quiet(&output), "a count line behind a refusal: {output}");
    }
    renew(&scratch, &into, true);
    let swapped = concat!(
        "stat() {\n  if test \"$3\" = %a; then\n",
        "    command mv -T -- \"$into/$measure\" \"$into/aside-measure\"\n",
        "    command mv -T -- \"$into/$binder\" \"$into/aside-binder\"\n",
        "    (umask 077; printf 'decoy\\n' > \"$into/$measure\"; printf 'decoy\\n' > \"$into/$binder\")\n",
        "  fi\n  command stat \"$@\"\n}\n",
    );
    let set = [
        ("kind", kind.as_os_str()),
        ("trees", os(TREES)),
        ("into", into.as_os_str()),
        ("receipt", kept.as_os_str()),
    ];
    let (code, output) = ran(&renames, &[swapped, reader(), "\n"].concat(), &set);
    let mode = |name: &str| {
        let meta = std::fs::symlink_metadata(into.join(name)).ok();
        meta.map(|meta| meta.permissions().mode() & 0o7777)
    };
    let mut left = taken("twelfth");
    for (name, _) in &mut left {
        *name = match name.starts_with("bind-") {
            true => "aside-binder".to_owned(),
            false => "aside-measure".to_owned(),
        };
    }
    left.extend([
        (BINDER.to_owned(), "decoy".to_owned()),
        (MEASURE.to_owned(), "decoy".to_owned()),
    ]);
    left.sort();
    assert_eq!(
        (
            code,
            held_by(&into),
            ["aside-measure", "aside-binder", MEASURE, BINDER].map(mode),
        ),
        (
            Some(1),
            left,
            [Some(0o755), Some(0o755), Some(0o600), Some(0o600)],
        ),
        "both copies' names in `into` replaced behind the reader's opens: the writes and the mode \
         change reach the files on descriptors 7 and 8, the files at the names keep their bytes and \
         mode, the check by name fails and the reader removes neither: {output}"
    );
    assert!(quiet(&output), "a count line behind a refusal: {output}");
    let pair_rows = std::fs::read_to_string(kind.join(PAIR)).unwrap();
    let (measure_row, binder_row) = pair_rows.split_once('\n').expect("two rows");
    let bare = format!("{MEASURE}\n{binder_row}");
    std::fs::write(kind.join(PAIR), &bare).unwrap();
    let unsummed = dir.join("unsummed-receipt");
    let bare_rows = bare.trim_end();
    let head_of = bare_rows.split_once(' ').expect("a space").0;
    std::fs::write(
        &unsummed,
        format!("trees {TREES}\n{bare_rows}\n{head_of}  codegen-units=1\n"),
    )
    .unwrap();
    renew(&scratch, &into, true);
    let set = [
        ("kind", kind.as_os_str()),
        ("trees", os(TREES)),
        ("into", into.as_os_str()),
        ("receipt", unsummed.as_os_str()),
    ];
    let copying = "cat() { echo a copy starts >&2; command cat \"$@\"; }\n";
    let (code, output) = ran(&renames, &[copying, reader(), "\n"].concat(), &set);
    std::fs::write(kind.join(PAIR), format!("{measure_row}\n{binder_row}")).unwrap();
    assert_eq!(
        (code, output.contains("a copy starts"), held_by(&into)),
        (Some(1), false, Vec::new()),
        "a pair file whose measure row carries no digest, under a receipt of the same rows: the \
         reader ends ahead of any copy: {output}"
    );
    assert!(quiet(&output), "a count line behind a refusal: {output}");
    let (local, decoy) = (dir.join("local"), dir.join("decoy"));
    for (row, wrong) in [
        ("copies of other bytes", true),
        ("the pair's copies", false),
    ] {
        for place in [local.join("into"), decoy.join("into")] {
            renew(&scratch, &place, true);
        }
        for name in [MEASURE, BINDER] {
            std::fs::copy(kind.join(name), decoy.join("into").join(name)).unwrap();
        }
        let measure = std::fs::read(kind.join(MEASURE)).unwrap();
        if wrong {
            std::fs::write(kind.join(MEASURE), "other bytes\n").unwrap();
        }
        let set = [
            ("kind", kind.as_os_str()),
            ("trees", os(TREES)),
            ("into", os("into")),
            ("receipt", kept.as_os_str()),
            ("CDPATH", decoy.as_os_str()),
        ];
        launched(&local);
        let (code, output) = ran(&local, &[reader(), "\n"].concat(), &set);
        std::fs::write(kind.join(MEASURE), measure).unwrap();
        let wanted = match wrong {
            true => (Some(1), Vec::new()),
            false => (Some(0), taken("twelfth")),
        };
        assert_eq!(
            (code, held_by(&local.join("into"))),
            wanted,
            "{row}: {output}"
        );
        assert_eq!(quiet(&output), wrong, "{row}: {output}");
        assert_eq!(held_by(&decoy.join("into")), taken("twelfth"), "{row}");
    }
    let referred = dir.join("referred");
    let spelled = dir.join("spelled");
    let (real, aside) = (spelled.join("real"), spelled.join("aside"));
    std::fs::create_dir_all(real.join("sub")).unwrap();
    std::fs::create_dir(&aside).unwrap();
    symlink("../real/sub", aside.join("link")).unwrap();
    for name in [MEASURE, BINDER] {
        std::fs::copy(kind.join(name), aside.join(name)).unwrap();
    }
    let through = aside.join("link/..");
    let beside = held_by(&aside);
    for (row, wrong) in [
        ("copies of other bytes", true),
        ("the pair's copies", false),
    ] {
        let measure = std::fs::read(kind.join(MEASURE)).unwrap();
        if wrong {
            std::fs::write(kind.join(MEASURE), "other bytes\n").unwrap();
        }
        let set = [
            ("kind", kind.as_os_str()),
            ("trees", os(TREES)),
            ("into", through.as_os_str()),
            ("receipt", kept.as_os_str()),
        ];
        let (code, output) = ran(&renames, &[reader(), "\n"].concat(), &set);
        std::fs::write(kind.join(MEASURE), measure).unwrap();
        let mut wanted = vec![("sub".to_owned(), "no regular file".to_owned())];
        if !wrong {
            wanted.splice(0..0, taken("twelfth"));
        }
        let row = format!("into spelled as a link and two dots, {row}");
        let found = (code == Some(0), held_by(&real));
        assert_eq!(found, (!wrong, wanted), "{row}: {output}");
        assert_eq!(quiet(&output), wrong, "{row}: {output}");
        assert_eq!(held_by(&aside), beside, "{row}: the directory of the link");
    }
    let lured = referred.join(concat!("pair-", trees!(), ".sha256"));
    std::fs::create_dir_all(&lured).unwrap();
    let mut lure = String::new();
    for (name, text) in [(MEASURE, "lured-measure\n"), (BINDER, "lured-binder\n")] {
        std::fs::write(lured.join(name), text).unwrap();
        lure += &format!("{}  {name}\n", sha256_of(text.as_bytes()));
    }
    std::fs::write(lured.join(PAIR), lure).unwrap();
    let lured_count = format!("{}  codegen-units=1\n", sha256_of(b"lured-measure\n"));
    std::fs::write(lured.join(COUNT), lured_count).unwrap();
    std::fs::write(lured.join(".publish.lock"), "").unwrap();
    for name in [MEASURE, BINDER] {
        std::fs::create_dir(referred.join(name)).unwrap();
    }
    launched(&referred);
    let decoys = || [MEASURE, BINDER, PAIR].map(|name| held_by(&referred.join(name)));
    let stood = decoys();
    for (holder, target) in [
        ("binder", "into"),
        ("measure", "into"),
        ("pair", "into"),
        ("pair", "kind"),
    ] {
        renew(&scratch, &into, true);
        let set = [
            ("kind", kind.as_os_str()),
            ("trees", os(TREES)),
            ("into", into.as_os_str()),
            ("receipt", kept.as_os_str()),
        ];
        let inherited = format!("declare -n {holder}={target}\n{}\n", reader());
        let (code, output) = ran(&referred, &inherited, &set);
        let row = format!("an inherited reference from {holder} to {target}");
        assert_eq!(
            (code, held_by(&into)),
            (Some(0), taken("twelfth")),
            "{row}: {output}"
        );
        assert!(output.ends_with(&count_line("twelfth")), "{row}: {output}");
        assert_eq!(decoys(), stood, "{row}: an entry of a decoy directory");
    }
    renew(&scratch, &into, true);
    std::fs::write(kind.join(PAIR), rows.to_uppercase()).unwrap();
    let set = [
        ("kind", kind.as_os_str()),
        ("trees", os(TREES)),
        ("into", into.as_os_str()),
        ("receipt", kept.as_os_str()),
    ];
    let lowered = format!("declare -l rows\n{}\n", reader());
    let (code, output) = ran(&renames, &lowered, &set);
    let row = "an inherited lower-case attribute on rows and a pair file of upper-case names";
    assert_eq!(
        (code, held_by(&into)),
        (Some(1), Vec::new()),
        "{row}: {output}"
    );
    assert!(quiet(&output), "{row}: {output}");
    let nested = format!(
        "declare -l rows\ng() {{ local rows; h; }}\nh() {{\n{}\n}}\ng\n",
        reader()
    );
    let scoped = "a calling scope declares a name this block sets\n";
    let found = (ran(&renames, &nested, &set), held_by(&into));
    let row = "a lower-case rows in two calling scopes and a pair file of upper-case names";
    assert_eq!(found, ((Some(1), scoped.to_owned()), Vec::new()), "{row}");
    let guard = nested.lines().find(|line| line.contains("declare -p"));
    let open = nested.replacen(guard.expect("the reader's check"), "", 1);
    let (code, output) = ran(&renames, &open, &set);
    assert_eq!(
        (code, held_by(&into).len()),
        (Some(0), 2),
        "{row}, the check taken out: {output}"
    );
    renew(&scratch, &into, true);
    std::fs::write(kind.join(PAIR), &rows).unwrap();

    let stored = |build: &str| {
        let whole = receipt_of(build);
        let (_, rest) = whole.split_once('\n').expect("the receipt's first line");
        let (pair_rows, count) = rest.split_at(rest.len() - count_line(build).len());
        std::fs::write(kind.join(MEASURE), format!("{build}-measure\n")).unwrap();
        std::fs::write(kind.join(BINDER), format!("{build}-binder\n")).unwrap();
        std::fs::write(kind.join(PAIR), pair_rows).unwrap();
        std::fs::write(&count_file, count).unwrap();
    };
    let traced = "cat() { echo a copy starts >&2; command cat \"$@\"; }\n";
    let asked = |receipt: &std::path::Path, script: &str| {
        renew(&scratch, &into, true);
        let text = [traced, script, "\n"].concat();
        let set = [
            ("kind", kind.as_os_str()),
            ("trees", os(TREES)),
            ("into", into.as_os_str()),
            ("receipt", receipt.as_os_str()),
            ("READER", os(&text)),
        ];
        let (code, output) = ran(&renames, within, &set);
        assert_ne!(code, Some(124), "the reader outlived its limit: {output}");
        (code, held_by(&into), output)
    };
    let compared = concat!(
        "test \"$given\" = \"trees $trees\"$'\\n'\"$rows\"$'\\n'\"${rows%% *}  codegen-units=1\"$'\\n'\"$verdict\"x || {\n",
        "  printf '%s is not the receipt of %s\\n' \"$receipt\" \"$held/$pair\" >&2; false; }\n",
    );
    let uncompared = reader().replacen(compared, "", 1);
    assert_ne!(uncompared, reader());
    let refused = |found: &(Option<i32>, Vec<(String, String)>, String), told: &str| {
        let (code, taken_files, output) = found;
        *code == Some(1)
            && taken_files.is_empty()
            && output.contains(told)
            && !output.contains("a copy starts")
            && quiet(output)
    };
    stored("other");
    keep("twelfth");
    let found = asked(&kept, reader());
    let row = "a pair of another build under the asked names, read with the asked pair's receipt";
    assert!(refused(&found, unkept), "{row}: {found:?}");
    let found = asked(&kept, &uncompared);
    let row = "that pair and that receipt, read without the receipt's comparison";
    assert_eq!(
        (found.0, &found.1),
        (Some(0), &taken("other")),
        "{row}: {}",
        found.2
    );
    keep("other");
    let found = asked(&kept, reader());
    let row = "that pair read with its own receipt";
    assert_eq!(
        (found.0, &found.1),
        (Some(0), &taken("other")),
        "{row}: {}",
        found.2
    );
    stored("twelfth");
    let found = asked(&kept, reader());
    let row = "the asked pair read with the other build's receipt";
    assert!(refused(&found, unkept), "{row}: {found:?}");
    keep("twelfth");
    let found = asked(&kept, reader());
    let row = "the asked pair read with its own receipt";
    assert_eq!(
        (found.0, &found.1),
        (Some(0), &taken("twelfth")),
        "{row}: {}",
        found.2
    );
    let own = receipt_of("twelfth");
    let (start, head) = TREES.split_once('-').expect("two ids");
    let other_head = own.replacen(head, &head.replace('0', "1"), 1);
    let other_binder = {
        let digest = sha256_of(b"twelfth-binder\n");
        own.replacen(&digest, &sha256_of(b"other-binder\n"), 1)
    };
    for (row, text) in [
        ("a first line of another recipe commit", other_head),
        (
            "a first line of the start commit alone",
            own.replacen(&format!("-{head}\n"), "\n", 1),
        ),
        ("a binder row of another digest", other_binder),
        (
            "a count line of sixteen units",
            own.replacen("=1\n", "=16\n", 1),
        ),
        ("no count line", own.replacen(&count_line("twelfth"), "", 1)),
        ("a trailing empty line", format!("{own}\n")),
        ("no line end", own.trim_end().to_owned()),
        ("a NUL behind the last line", format!("{own}\0")),
        (
            "empty lines up to the read's bound",
            format!("{own}{}", "\n".repeat(4096 - own.len())),
        ),
        ("an empty file", String::new()),
    ] {
        assert_ne!(text, own, "{row}");
        std::fs::write(&kept, &text).unwrap();
        let found = asked(&kept, reader());
        assert!(refused(&found, unkept), "{row}: {found:?}");
    }
    assert!(own.contains(start) && own.len() < 4096);
    keep("twelfth");
    let placed = dir.join("placed");
    std::fs::create_dir(&placed).unwrap();
    symlink(&kept, placed.join("link")).unwrap();
    symlink(&kind, placed.join("kind")).unwrap();
    let fifo = "mkfifo \"$PLACED/fifo\"\nmkdir \"$KIND/sub\"\n";
    let places = [("PLACED", placed.as_os_str()), ("KIND", kind.as_os_str())];
    assert_eq!(ran(dir, fifo, &places).0, Some(0));
    for name in ["receipt", "sub/receipt"] {
        std::fs::write(kind.join(name), &own).unwrap();
    }
    let no_file = " is no regular file\n";
    let inside = " stands in ";
    for (row, receipt, told) in [
        ("a link to the receipt", placed.join("link"), no_file),
        ("a FIFO at the receipt's name", placed.join("fifo"), no_file),
        ("a directory at the receipt's name", placed.clone(), no_file),
        (
            "no file at the receipt's name",
            placed.join("none"),
            no_file,
        ),
        (
            "a receipt in the kind's directory",
            kind.join("receipt"),
            inside,
        ),
        (
            "a receipt in the kind's directory, named through a link to that directory",
            placed.join("kind/receipt"),
            inside,
        ),
        (
            "a receipt in a directory under the kind's",
            kind.join("sub/receipt"),
            inside,
        ),
    ] {
        let found = asked(&receipt, reader());
        assert!(refused(&found, told), "{row}: {found:?}");
    }
    for name in ["receipt", "sub/receipt"] {
        std::fs::remove_file(kind.join(name)).unwrap();
    }
    std::fs::remove_dir(kind.join("sub")).unwrap();
    let found = asked(&kept, reader());
    assert_eq!(
        (found.0, &found.1),
        (Some(0), &taken("twelfth")),
        "the asked pair read with its own receipt: {}",
        found.2
    );
    let execs = dir.join("execs");
    std::fs::create_dir_all(execs.join("kind")).unwrap();
    std::fs::create_dir(execs.join("into")).unwrap();
    let mut receipt = String::new();
    let starts = "#!/bin/sh\nexit 0\n";
    for (name, text) in [(MEASURE, starts), (BINDER, "#!/bin/sh\ntrue\n")] {
        executable(&execs.join("kind").join(name), text);
        receipt += &format!("{}  {name}\n", sha256_of(text.as_bytes()));
    }
    let count = format!("{}  codegen-units=1\n", sha256_of(starts.as_bytes()));
    let whole = format!("trees {TREES}\n{receipt}{count}");
    std::fs::write(execs.join("receipt"), whole).unwrap();
    std::fs::write(execs.join("kind").join(PAIR), receipt).unwrap();
    std::fs::write(execs.join("kind").join(COUNT), count).unwrap();
    std::fs::write(execs.join("kind/.publish.lock"), "").unwrap();
    launched(&execs);
    let stood = execs.join("kind");
    let given = [
        ("kind", stood.as_os_str()),
        ("trees", os(TREES)),
        ("into", os("into")),
        ("receipt", os("receipt")),
    ];
    let masked = ["umask 0133\n", reader(), "\n"].concat();
    let (code, output) = ran(&execs, &masked, &given);
    assert_eq!(code, Some(0), "{output}");
    for name in [MEASURE, BINDER] {
        let copy = execs.join("into").join(name);
        let same = std::fs::read(&copy).ok() == std::fs::read(execs.join("kind").join(name)).ok();
        let launched = output_quiet(&mut std::process::Command::new(&copy));
        let started = launched.is_ok_and(|output| output.status.success());
        assert!(same && started, "{name}: {output}");
    }
    let malformed = "trees is not two object ids joined by -\n";
    let slashed = dir.join("slashed");
    let nested = slashed.join("kind");
    for part in ["measure-x", "bind-x", "pair-x"] {
        std::fs::create_dir_all(nested.join(part)).unwrap();
    }
    std::fs::create_dir(slashed.join("into")).unwrap();
    let (measure, binder) = ("slashed-measure\n", "slashed-binder\n");
    let digest = sha256_of(measure.as_bytes());
    let receipt = format!(
        "{digest}  measure-x/A-B\n{}  bind-x/A-B\n",
        sha256_of(binder.as_bytes())
    );
    for (file, text) in [
        ("measure-x/A-B", measure),
        ("bind-x/A-B", binder),
        ("pair-x/A-B.sha256", receipt.as_str()),
        (
            "measure-x/A-B.units",
            format!("{digest}  codegen-units=1\n").as_str(),
        ),
        (".publish.lock", ""),
    ] {
        std::fs::write(nested.join(file), text).unwrap();
    }
    let own = "the reader's own\n";
    std::fs::write(slashed.join("into/A-B"), own).unwrap();
    let whole = format!("trees x/A-B\n{receipt}{digest}  codegen-units=1\n");
    std::fs::write(slashed.join("receipt"), whole).unwrap();
    let given = [
        ("kind", nested.as_os_str()),
        ("trees", os("x/A-B")),
        ("into", os("into")),
        ("receipt", os("receipt")),
    ];
    launched(&slashed);
    let (code, output) = ran(&slashed, &[reader(), "\n"].concat(), &given);
    let stood = std::fs::read_to_string(slashed.join("into/A-B")).unwrap();
    assert_eq!(
        (code, stood.as_str(), output.as_str()),
        (Some(1), own, malformed),
        "a trees with a slash"
    );
    assert_eq!(
        held_by(&slashed.join("into")).len(),
        1,
        "a trees with a slash"
    );
    let (start, head) = TREES.split_once('-').expect("two ids");
    for (row, trees) in [
        ("two short names", "T-H".to_owned()),
        ("one id", start.to_owned()),
        (
            "a second id one digit short",
            format!("{start}-{}", &head[1..]),
        ),
        ("a third part", format!("{TREES}-x")),
        (
            "an id in capitals",
            format!("{}-{head}", start.to_uppercase()),
        ),
        ("a line behind the ids", format!("{TREES}\nx")),
    ] {
        renew(&scratch, &into, true);
        let set = set.map(|(name, value)| match name == "trees" {
            true => (name, os(&trees)),
            false => (name, value),
        });
        let (code, output) = ran(&renames, &[reader(), "\n"].concat(), &set);
        let found = (code, held_by(&into), output.as_str());
        assert_eq!(found, (Some(1), Vec::new(), malformed), "{row}");
    }
    let listed = ran(dir, "locale -a\n", &[]).1;
    let ranged = ["en_US.utf8", "en_GB.utf8", "de_DE.utf8", "fr_FR.utf8"];
    let other = (ranged.into_iter()).find(|name| listed.lines().any(|line| line == *name));
    if let Some(locale) = other {
        renew(&scratch, &into, true);
        let accented = format!("\u{e9}{}", &TREES[1..]);
        let mut set = set.to_vec();
        set.retain(|(name, _)| *name != "trees");
        set.extend([("trees", os(&accented)), ("LC_ALL", os(locale))]);
        let (code, output) = ran(&renames, &[reader(), "\n"].concat(), &set);
        let found = (code, held_by(&into), output.as_str());
        assert_eq!(
            found,
            (Some(1), Vec::new(), malformed),
            "an accented letter in place of a digit, under the locale {locale}"
        );
    }
    for unset in ["kind", "trees", "into", "receipt"] {
        renew(&scratch, &into, true);
        let set = set.map(|(name, value)| match name == unset {
            true => (name, os("")),
            false => (name, value),
        });
        let (code, output) = ran(&renames, &[reader(), "\n"].concat(), &set);
        assert_eq!(
            (code, held_by(&into)),
            (Some(1), Vec::new()),
            "{unset}: {output}"
        );
        assert!(
            quiet(&output),
            "{unset}: a count line behind a refusal: {output}"
        );
    }

    let corrupted =
        r#"chmod() { command chmod "$@"; test -z "$counted" || echo other > "$counted"; }"#;
    let trailed = r#"chmod() { command chmod "$@"; test -z "$counted" || echo >> "$counted"; }"#;
    for (build, tail, setup, trails) in [
        ("thirteenth", tails[0], corrupted, false),
        ("fifteenth", tails[0], trailed, true),
    ] {
        fresh();
        let good = format!("{build}-good");
        let (code, output) = published(&good, "exec 2> /dev/null", tail);
        let found = (code, copies(&kind), counted(&good), verifies(&kind));
        assert_eq!(
            found,
            (Some(0), pair(&good), true, true),
            "{build}, a good pair: {output}"
        );
        assert!(
            output.ends_with(&format!("\n{}", receipt_of(&good))),
            "{build}, a good pair: the receipt as the last four lines of the standard output: {output}"
        );
        std::fs::write(&kept, &output[output.len() - receipt_of(&good).len()..]).unwrap();
        let (code, taken_files, output) = read();
        assert_eq!(
            (code, taken_files),
            (Some(0), taken(&good)),
            "{build}, a good pair: {output}"
        );
        let (code, output) = published(build, setup, tail);
        assert_eq!(code, Some(1), "{build}: {output}");
        assert!(output.contains(unread), "{build}: {output}");
        assert!(
            quiet(&output),
            "{build}: a count line behind a refusal: {output}"
        );
        let damaged = match trails {
            true => format!("{}\n", count_line(build)),
            false => "other\n".to_owned(),
        };
        let held = std::fs::read_to_string(&count_file).unwrap();
        assert_eq!(held, damaged, "{build}: the count file's bytes");
        let found = (copies(&kind), verifies(&kind));
        assert_eq!(
            found,
            (pair(build), true),
            "{build}: the installed copies: {output}"
        );
        let (code, taken_files, output) = read();
        let found = (code, taken_files, output.contains(unkept));
        assert_eq!(
            found,
            (Some(1), Vec::new(), true),
            "{build}, read with the good pair's receipt: {output}"
        );
        keep(build);
        let (code, taken_files, output) = read();
        let found = (code, taken_files, output.contains(unread));
        assert_eq!(found, (Some(1), Vec::new(), true), "{build}: {output}");
        assert!(
            quiet(&output),
            "{build}: a count line behind a refusal: {output}"
        );
    }

    let swapped = concat!(
        "mv() {\n  command mv \"$@\"\n  case \"${3##*/}\" in pair.*)\n    echo other > \"$copy\"\n",
        "    printf '%s  codegen-units=1\\n' \"$(sha256sum < \"$copy\" | cut -d ' ' -f 1)\" > \"$copy.units\" ;;\n",
        "  esac\n}",
    );
    for (build, tail) in [("swapped-first", tails[0]), ("swapped-later", tails[1])] {
        fresh();
        let (code, output) = published(build, swapped, tail);
        let row = "the installed copy and its count file replaced behind the last rename";
        let told = " does not hold the bytes of the probed file\n";
        assert_eq!(code, Some(1), "{build}, {row}: {output}");
        assert!(
            output.contains(told) && quiet(&output),
            "{build}, {row}: {output}"
        );
        if build == "swapped-later" {
            assert_eq!(
                (copies(&kind).0, count_file.exists()),
                (None, false),
                "{build}, {row}: the trap removes the copy and the count file it staged"
            );
            continue;
        }
        let other = format!("{}  codegen-units=1\n", sha256_of(b"other\n"));
        let held = std::fs::read_to_string(&count_file).unwrap();
        assert_eq!(
            (copies(&kind).0.as_deref(), held),
            (Some("other"), other),
            "{build}, {row}"
        );
    }
    for (build, tail) in [("hung-first", tails[0]), ("hung-later", tails[1])] {
        fresh();
        let (code, output) = published("old", ":", tail);
        assert_eq!((code, copies(&kind)), (Some(0), pair("old")), "{output}");
        let named = std::fs::read_to_string(kind.join(PAIR)).unwrap();
        std::fs::write(kind.join(PAIR), named.replacen(MEASURE, "hung", 1)).unwrap();
        let script = [
            strict,
            &helpers_of(tail),
            locking,
            staging,
            "mkfifo \"$kind/hung\"\n",
            tail,
            "\n",
        ]
        .concat();
        let set = [("BUILD", os(build)), ("INNER", os(&script))];
        let (code, output) = ran(&renames, "timeout -k 5 20 bash -c \"$INNER\"\n", &set);
        let row = "an earlier pair file with a row that names a FIFO";
        assert_ne!(
            code,
            Some(124),
            "{build}, {row}: the block outlived its limit of 20 seconds: {output}"
        );
        let failed = output.contains("the earlier pair fails its check\n");
        if tail == tails[1] {
            let stood = (pair("old").0, pair("old").1, 8);
            assert_eq!(
                (code, copies(&kind)),
                (Some(1), stood),
                "{build}, {row}: {output}"
            );
            let refused = format!("/{MEASURE} stands, and this block publishes no copy over it\n");
            assert!(
                failed && output.contains(&refused) && quiet(&output),
                "{build}, {row}: the check reads the pair and the copy standing ends the block: {output}"
            );
            continue;
        }
        let installed = (pair(build).0, pair(build).1, 8);
        assert_eq!(
            (code, copies(&kind)),
            (Some(0), installed),
            "{build}, {row}: {output}"
        );
        assert!(
            failed && !output.contains(earlier) && verifies(&kind),
            "{build}, {row}: {output}"
        );
    }

    fresh();
    let (code, output) = published("zero", ":", segment);
    assert_eq!((code, copies(&kind)), (Some(0), pair("zero")), "{output}");
    let paused = (
        Some("one-measure".to_owned()),
        Some("zero-binder".to_owned()),
        11,
    );
    for left in ["waiting", "go", "ran-out"] {
        let _ = std::fs::remove_file(gate.join(left));
    }
    let (one, two, refused, reached, during) = std::thread::scope(|scope| {
        let one = scope.spawn(|| published("one", &gated("bind"), segment));
        let reached = (0..12_000).any(|_| {
            std::thread::sleep(std::time::Duration::from_millis(10));
            gate.join("waiting").exists()
        });
        let before = copies(&kind);
        let two = published("two", ":", segment);
        let refused = read();
        let during = (before, copies(&kind));
        std::fs::write(gate.join("go"), "").unwrap();
        (one.join().unwrap(), two, refused, reached, during)
    });
    let waited = "the wait of 120 seconds for the first publisher's gate ran out";
    assert!(reached, "{waited}: {}", one.1);
    assert_eq!(ran_out(), "", "this wait of 120 seconds ran out: {}", one.1);
    assert_eq!(during, (paused.clone(), paused), "{}", two.1);
    assert_eq!(two.0, Some(1), "{}", two.1);
    assert_eq!(two.1.matches("another run holds ").count(), 1, "{}", two.1);
    assert_eq!(
        (refused.0, refused.1),
        (Some(1), Vec::new()),
        "{}",
        refused.2
    );
    assert!(refused.2.contains("a run holds "), "{}", refused.2);
    assert!(
        quiet(&two.1) && quiet(&refused.2),
        "a count line behind a refusal"
    );
    assert_eq!((one.0, copies(&kind)), (Some(0), pair("one")), "{}", one.1);
    assert!(verifies(&kind));
    keep("one");
    let (code, taken_files, output) = read();
    assert_eq!((code, taken_files), (Some(0), taken("one")), "{output}");

    let cleared = || {
        for left in ["waiting", "go", "ran-out", "leader"] {
            let _ = std::fs::remove_file(gate.join(left));
        }
    };
    let waited = |what: &str| {
        let reached = (0..12_000).any(|_| {
            std::thread::sleep(std::time::Duration::from_millis(10));
            gate.join("waiting").exists()
        });
        let leader = std::fs::read_to_string(gate.join("leader")).unwrap_or_default();
        let leader = leader.trim().parse::<u32>().ok().filter(|&pid| pid > 1);
        assert!(reached, "the wait of 120 seconds for {what} ran out");
        leader.expect("the publisher's process id")
    };
    let led = "echo $$ > \"$GATE/leader\"\n";
    for (build, tail) in [("int-first", tails[0]), ("int-later", tails[1])] {
        fresh();
        cleared();
        let inner = [
            strict,
            &helpers_of(tail),
            locking,
            staging,
            &gated("bind"),
            led,
            tail,
            "\n",
        ]
        .concat();
        let set = [("BUILD", os(build)), ("INNER", os(&inner))];
        let (one, sent) = std::thread::scope(|scope| {
            let one = scope.spawn(|| ran(&renames, "exec setsid bash -c \"$INNER\"\n", &set));
            let leader = waited("the binder's gate");
            let sent = ran(&renames, &format!("kill -INT -- -{leader}\n"), &[]);
            std::fs::write(gate.join("go"), "").unwrap();
            (one.join().unwrap(), sent)
        });
        assert_eq!(ran_out(), "", "{build}: this wait of 120 seconds ran out");
        assert_eq!(sent.0, Some(0), "{build}: {}", sent.1);
        let found = (one.0, copies(&kind));
        assert_eq!(found, (Some(0), pair(build)), "{build}: {}", one.1);
        assert!(verifies(&kind), "{build}: {}", one.1);
    }
    let held = concat!(
        "printf() {\n",
        "  if test -n \"$summed\" && test ! -e \"$summed\" && test -e \"$pair\"; then\n",
        "    : > \"$GATE/waiting\"\n",
        "    for _ in {1..12000}; do test ! -e \"$GATE/go\" || break; sleep 0.01; done\n",
        "    test -e \"$GATE/go\" || echo \"the wait for the output's release\" > \"$GATE/ran-out\"\n",
        "  fi\n  builtin printf \"$@\"\n}\n",
    );
    for (build, tail) in [("held-first", tails[0]), ("held-later", tails[1])] {
        fresh();
        cleared();
        let script = [
            strict,
            &helpers_of(tail),
            locking,
            staging,
            &gated("none"),
            led,
            held,
            tail,
            "\n",
        ]
        .concat();
        let (one, sent, ended) = std::thread::scope(|scope| {
            let one = scope.spawn(|| ran(&renames, &script, &[("BUILD", os(build))]));
            let leader = waited("the held output");
            let sent = ran(&renames, &format!("kill -TERM {leader}\n"), &[]);
            let ended = (0..200).any(|_| {
                std::thread::sleep(std::time::Duration::from_millis(10));
                one.is_finished()
            });
            std::fs::write(gate.join("go"), "").unwrap();
            (one.join().unwrap(), sent, ended)
        });
        assert_eq!(sent.0, Some(0), "{build}: {}", sent.1);
        assert!(
            ended,
            "{build}: the publisher held at its output outlived TERM by 2 seconds"
        );
        assert_eq!(
            ran_out(),
            "",
            "{build}: this wait of 120 seconds ran out: {}",
            one.1
        );
        let printed = one.1.contains(&kind.join(MEASURE).display().to_string());
        assert_eq!((one.0, printed), (None, false), "{build}: {}", one.1);
        assert!(
            quiet(&one.1),
            "{build}: a count line from a publisher ended at its output: {}",
            one.1
        );
        if build == "held-later" {
            assert_eq!(
                copies(&kind).0,
                None,
                "{build}: the trap removes the pair of a publisher ended ahead of its receipt: {}",
                one.1
            );
        } else {
            assert_eq!(copies(&kind), pair(build), "{build}: {}", one.1);
            assert!(verifies(&kind), "{build}: {}", one.1);
        }
        let free = "exec 9>> kind/.publish.lock\nflock -n 9\n";
        assert_eq!(ran(&renames, free, &[]).0, Some(0), "{build}");
    }

    for (row, setup, measure) in [
        ("no earlier copy, a failed rename", failing, None),
        (
            "a directory at the binder's name",
            "echo old-measure > \"$copy\"; mkdir \"$kept\"",
            Some("old-measure"),
        ),
        (
            "a link at the measure's name",
            "ln -s nowhere \"$copy\"",
            Some("no regular file"),
        ),
        ("no kept lock", "rm \"$kind/start-form.lock\"", None),
        (
            "a FIFO at the listing's name",
            "rm \"$kind/closure.txt\"; mkfifo \"$kind/closure.txt\"",
            None,
        ),
    ] {
        fresh();
        let (code, output) = published("new", setup, later_segment);
        assert_eq!(code, Some(1), "{row}: {output}");
        assert_eq!(copies(&kind).0.as_deref(), measure, "{row}: {output}");
        let staged = |(name, _): &(String, String)| name.contains('.') && !name.contains('-');
        let left: Vec<String> = (held_by(&kind).into_iter().filter(staged))
            .map(|(name, _)| name)
            .collect();
        assert_eq!(left, [".publish.lock", "closure.txt"], "{row}");
        assert!(!verifies(&kind), "{row}");
    }

    let held = dir.join("held");
    std::fs::create_dir_all(scratch.held_at(&held.join("kind"))).unwrap();
    let from = later.find("test ! -L \"$kind\"\n").expect("the lock");
    let to = later.find("\nlisted=").expect("the listing");
    let lock = [
        strict,
        "kind=\"$PWD/kind\"\n",
        function(later, "plain"),
        &later[from..to],
        "\n",
    ]
    .concat();
    let twice = [
        &lock,
        "bash -c \"$INNER\" && exit 9\nexec 9>&-\nbash -c \"$INNER\"\n",
    ]
    .concat();
    let (code, output) = ran(&held, &twice, &[("INNER", os(&lock))]);
    assert_eq!(code, Some(0), "{output}");
    assert_eq!(output.matches("another run holds ").count(), 1, "{output}");
    let publish_lock = scratch.held_at(&held.join("kind/.publish.lock"));
    std::fs::remove_file(&publish_lock).unwrap();
    symlink("elsewhere", &publish_lock).unwrap();
    let (code, output) = ran(&held, &lock, &[]);
    assert_eq!(code, Some(1), "{output}");
    assert!(!held.join("kind/elsewhere").exists());
    renew(&scratch, &held.join("kind"), false);
    std::fs::create_dir(scratch.held_at(&held.join("real"))).unwrap();
    symlink("real", scratch.held_at(&held.join("kind"))).unwrap();
    let (code, output) = ran(&held, &lock, &[]);
    assert_eq!(code, Some(1), "{output}");
    assert!(!held.join("real/.publish.lock").exists());

    let made = concat!(
        "set -e\ngit init -q repo\ncd repo\n",
        "c() { git -c user.name=n -c user.email=e@e -c commit.gpgsign=false commit -q \"$@\"; }\n",
        "echo real > file\necho kept > Cargo.lock\nmkdir .cargo\necho '[build]' > .cargo/config.toml\n",
        "git add file Cargo.lock .cargo/config.toml\nc -m real\n",
        "real=\"$(git rev-parse HEAD)\"\necho forged > file\nc -a -m forged\n",
        "git replace \"$real\" \"$(git rev-parse HEAD)\"\ngit checkout -q --detach \"$real\"\n",
        "mkdir sub\ncp -r ../repo '../re{po}'\ngit cat-file blob HEAD:file\n",
    );
    let (code, output) = ran(dir, made, &[]);
    assert_eq!((code, output.trim_end()), (Some(0), "forged"));
    let repo = dir.join("repo");
    let scripts = [("the first block", first), ("the later block", later)].map(|(form, block)| {
        let cut = block
            .find("export CARGO_TERM_COLOR")
            .expect("the first export");
        let top = block[..cut].strip_prefix("(\n").expect("the block's start");
        (form, [top, "git cat-file blob HEAD:file\n"].concat())
    });
    let rows = [
        ("plain", "repo", Some(0), "real\n"),
        (
            "a brace",
            "re{po}",
            Some(1),
            "the checkout's path holds a brace\n",
        ),
    ];
    let mut observed = Vec::new();
    let mut expected = Vec::new();
    for (form, script) in &scripts {
        for (row, at, code, text) in rows {
            let (code_read, output) = ran(&dir.join(at), script, &[]);
            observed.push((*form, row, code_read, output));
            expected.push((*form, row, code, text.to_owned()));
        }
    }
    assert_eq!(observed, expected);
    let script = &scripts[1].1;
    assert!(script.contains("export GIT_NO_REPLACE_OBJECTS=1\n"));
    let git_dir = repo.join(".git");
    for (row, at, set, code, text) in [
        (
            "GIT_DIR",
            "repo",
            vec![
                ("GIT_DIR", git_dir.as_os_str()),
                ("GIT_WORK_TREE", repo.as_os_str()),
            ],
            Some(1),
            "the environment sets GIT_DIR\n",
        ),
        (
            "the caller's replacement switch",
            "repo",
            vec![("GIT_NO_REPLACE_OBJECTS", os("1"))],
            Some(1),
            "the environment sets GIT_NO_REPLACE_OBJECTS\n",
        ),
        ("a subdirectory", "repo/sub", vec![], Some(1), ""),
    ] {
        let (ended, output) = ran(&dir.join(at), script, &set);
        assert_eq!((ended, output.as_str()), (code, text), "{row}");
    }

    for (form, script) in &scripts {
        let referred = format!("declare -n GIT_NO_REPLACE_OBJECTS=other\n{script}");
        let (ended, output) = ran(&repo, &referred, &[]);
        assert_eq!(
            (ended, output.as_str()),
            (Some(0), "real\n"),
            "{form}, a name reference on GIT_NO_REPLACE_OBJECTS"
        );
        let exported = "env | grep -x 'GIT_NO_REPLACE_OBJECTS=1'\n";
        let arrayed = format!("declare -a GIT_NO_REPLACE_OBJECTS=()\n{script}{exported}");
        let (ended, output) = ran(&repo, &arrayed, &[]);
        assert_eq!(
            (ended, output.as_str()),
            (Some(0), "real\nGIT_NO_REPLACE_OBJECTS=1\n"),
            "{form}, an inherited empty array of the name GIT_NO_REPLACE_OBJECTS"
        );
        let nested = format!(
            concat!(
                "declare -a GIT_NO_REPLACE_OBJECTS=()\n",
                "g() {{ local -a GIT_NO_REPLACE_OBJECTS=(); h; }}\nh() {{\n{}{}}}\ng\n"
            ),
            script, exported
        );
        let (ended, output) = ran(&repo, &nested, &[]);
        assert_eq!(
            (ended, output.as_str()),
            (Some(1), "a calling scope declares GIT_NO_REPLACE_OBJECTS\n"),
            "{form}, an empty array of the name GIT_NO_REPLACE_OBJECTS in two calling scopes"
        );
        let open = nested.replacen(&format!("{REPLACING}\n"), "", 1);
        assert_ne!(open, nested, "{form}");
        let (ended, output) = ran(&repo, &open, &[]);
        assert_eq!(
            (ended, output.as_str()),
            (Some(1), "forged\n"),
            "{form}, that array with the check taken out"
        );
        let split = format!("IFS=$'_\\n'\n{script}");
        let set = [
            ("GIT_DIR", git_dir.as_os_str()),
            ("GIT_WORK_TREE", repo.as_os_str()),
        ];
        let (ended, output) = ran(&repo, &split, &set);
        let refused = (Some(1), "the environment sets GIT_DIR\n");
        assert_eq!(
            (ended, output.as_str()),
            refused,
            "{form}, an underscore and a line end in IFS"
        );
    }

    let cloned =
        "git clone -q repo ordinary 2> /dev/null\ngit clone -q repo second/tree 2> /dev/null\n";
    assert_eq!(ran(dir, cloned, &[]).0, Some(0));
    let prior = dir.join("kestrike-kind");
    std::fs::create_dir(&prior).unwrap();
    for (name, text) in [(MEASURE, "old-measure\n"), (BINDER, "old-binder\n")] {
        std::fs::write(prior.join(name), text).unwrap();
    }
    let marker = "BUILD-MARKER";
    let read_once = |block: &str, read: &str| {
        let to = block.find(read).expect("the block's first read") + read.len();
        [&block[..to], "echo ", marker, "\n)\n"].concat()
    };
    let export = "export GIT_NO_REPLACE_OBJECTS=1\n";
    for block in [first, later] {
        let guarded = read_once(block, "\nclean \"$root\"\n");
        let open = guarded.replacen(export, "", 1);
        assert_ne!(open, guarded);
        for (row, at, script, refused) in [
            ("the replacement's tree", "repo", &guarded, true),
            ("an ordinary checkout", "ordinary", &guarded, false),
            (
                "the replacement's tree, the export out",
                "repo",
                &open,
                false,
            ),
        ] {
            let before = held_by(&prior);
            let (code, output) = ran(&dir.join(at), script, &[]);
            let wanted = match refused {
                true => (Some(1), false),
                false => (Some(0), true),
            };
            assert_eq!((code, output.contains(marker)), wanted, "{row}: {output}");
            let named = output.contains("clean: ") && output.contains(" reads\nM  file\n");
            assert_eq!(named, refused, "{row}: {output}");
            assert_eq!(held_by(&prior), before, "{row}");
            assert!(!dir.join("kestrike-start").exists(), "{row}");
        }
    }

    let second = dir.join("second");
    let tree = second.join("tree");
    std::fs::create_dir(second.join("kind")).unwrap();
    for file in ["start-form.lock", "closure.txt"] {
        std::fs::write(second.join("kind").join(file), "kept\n").unwrap();
    }
    launched(&tree);
    let excluded = "printf 'scripts/\\n' >> .git/info/exclude\n";
    assert_eq!(ran(&tree, excluded, &[]).0, Some(0));
    let at_first = read_once(
        later,
        "\nclean \"$root\"\nlocked\nconfigured \"$root\" \"$head\"\n",
    );
    let from = later
        .rfind("\nclean \"$root\"\nlocked\nconfigured \"$root\" \"$head\"\n")
        .expect("the second read")
        + 1;
    let reopened = [vacated, REFUSE].concat();
    let second_tail = later[from..].strip_suffix("\n)").expect("the block's end");
    let second_tail = second_tail.replacen(REFUSE, &reopened, 1);
    assert!(
        second_tail.contains(&reopened),
        "the refusal of a standing copy"
    );
    let at_second = [
        strict,
        &later_helpers,
        function(later, "clean"),
        function(later, "locked"),
        function(later, "configured"),
        locking,
        staging,
        export,
        "root=\"$(pwd -P)\" head=\"$(git rev-parse HEAD)\"\n",
        &second_tail,
        "\n",
    ]
    .concat();
    assert!(
        later
            .find("\nclean \"$root\"\nlocked\nconfigured \"$root\" \"$head\"\n")
            .map(|at| at + 1)
            < Some(from)
    );
    let republished = |build: &str| ran(&second, &at_second, &[("BUILD", os(build))]);
    let (code, output) = republished("old");
    let old = pair("old");
    assert_eq!(
        (code, copies(&second.join("kind"))),
        (Some(0), old.clone()),
        "{output}"
    );
    let write = "  (set -C; git -C \"$root\" cat-file blob \"$head:Cargo.lock\" > Cargo.lock)\n";
    assert_eq!(first.matches(write).count(), 1);
    let raw = [
        strict,
        export,
        "root=\"$ROOT\"\nhead=\"$(git -C \"$root\" rev-parse HEAD)\"\n",
        write,
    ]
    .concat();
    let linked = "cp Cargo.lock ../kept.lock\nln -sf ../kept.lock Cargo.lock\n";
    let converted = concat!(
        "rm -f Cargo.lock\nprintf 'Cargo.lock text eol=crlf\\n' > .git/info/attributes\n",
        "git checkout -q -- Cargo.lock\n",
    );
    let exact = concat!(
        "rm -f Cargo.lock .git/info/attributes\ngit checkout -q -- Cargo.lock\n",
        "cp Cargo.lock ../exact.lock\nmv ../exact.lock Cargo.lock\n",
    );
    for (row, setup, bytes, by_clean, passes) in [
        ("a link", linked, "kept\n", true, false),
        (
            "other line ends that Git reads clean",
            converted,
            "kept\r\n",
            false,
            false,
        ),
        ("an exact regular copy", exact, "kept\n", false, true),
    ] {
        assert_eq!(ran(&tree, setup, &[]).0, Some(0), "{row}");
        assert_eq!(
            std::fs::read(tree.join("Cargo.lock")).unwrap(),
            bytes.as_bytes(),
            "{row}"
        );
        let (code, output) = ran(&tree, &at_first, &[]);
        let found = (
            code == Some(0),
            output.contains(marker),
            output.contains("clean: "),
        );
        assert_eq!(found, (passes, passes, by_clean), "{row}: {output}");
        let (code, output) = republished("new");
        let wanted = match passes {
            true => (Some(0), pair("new")),
            false => (Some(1), old.clone()),
        };
        assert_eq!(
            (code, copies(&second.join("kind"))),
            wanted,
            "{row}: {output}"
        );
        assert!(verifies(&second.join("kind")), "{row}");
        assert_eq!(quiet(&output), !passes, "{row}: {output}");
        assert_eq!(output.contains("clean: "), by_clean, "{row}: {output}");
        let start = dir.join("raw").join(row);
        std::fs::create_dir_all(&start).unwrap();
        let (code, output) = ran(&start, &raw, &[("ROOT", tree.as_os_str())]);
        assert_eq!(code, Some(0), "{row}: {output}");
        let written = start.join("Cargo.lock");
        assert!(
            std::fs::symlink_metadata(&written).unwrap().is_file(),
            "{row}"
        );
        assert_eq!(std::fs::read(&written).unwrap(), b"kept\n", "{row}");
    }
    let hidden = concat!(
        "mkdir -p .git/info\nprintf '.cargo/config\\n' >> .git/info/exclude\n",
        "printf '[build]\\nincremental = true\\n' > .cargo/config\n",
    );
    let dangling = "rm -f .cargo/config\nln -s ../nowhere .cargo/config\n";
    let converted = concat!(
        "rm -f .cargo/config .cargo/config.toml\n",
        "printf '.cargo/config.toml text eol=crlf\\n' > .git/info/attributes\n",
        "git checkout -q -- .cargo/config.toml\n",
    );
    let committed = concat!(
        "rm -f .git/info/attributes .cargo/config.toml\n",
        "git checkout -q -- .cargo/config.toml\n",
    );
    let unlisted = "test -z \"$(git status --porcelain --untracked-files=all)\"\n";
    for (row, build, setup, named) in [
        (
            "an ignored file .cargo/config",
            "hidden",
            hidden,
            Some(" reads\n.cargo/config\n"),
        ),
        (
            "a dangling link at .cargo/config",
            "dangling",
            dangling,
            Some(" reads\n.cargo/config\n"),
        ),
        (
            "other line ends in .cargo/config.toml that Git reads clean",
            "converted",
            converted,
            Some(" reads\n.cargo/config.toml, not the blob of "),
        ),
        (
            "the commit's .cargo/config.toml alone",
            "committed",
            committed,
            None,
        ),
    ] {
        let listed = ran(&tree, &[setup, unlisted].concat(), &[]);
        assert_eq!(listed.0, Some(0), "{row}: the status lists an entry");
        let passes = named.is_none();
        let told = |output: &str| {
            named.is_some_and(|named| output.contains("clean: ") && output.contains(named))
        };
        let (code, output) = ran(&tree, &at_first, &[]);
        let found = (code == Some(0), output.contains(marker), told(&output));
        assert_eq!(found, (passes, passes, !passes), "{row}: {output}");
        for (read, from, to) in [
            (
                "its first read",
                "\noverlaid --ignored\n",
                "test ! -L \"$tree/target\"",
            ),
            ("its second read", "\noverlaid\n", HELD_COPY),
        ] {
            let from = first
                .find(from)
                .expect("the first block's check of the overlay")
                + 1;
            let to = from + first[from..].find(to).expect("the line behind the read");
            let held = [
                strict,
                export,
                "overlaid() { :; }\n",
                function(first, "configured"),
                "tree=\"$TREE\" start=\"$(git -C \"$TREE\" rev-parse HEAD)\"\n",
                &first[from..to],
                "echo ",
                marker,
                "\n",
            ]
            .concat();
            let (code, output) = ran(dir, &held, &[("TREE", tree.as_os_str())]);
            let found = (code == Some(0), output.contains(marker), told(&output));
            assert_eq!(
                found,
                (passes, passes, !passes),
                "{row}, the first block at {read} of a start tree: {output}"
            );
        }
        let before = copies(&second.join("kind"));
        let (code, output) = republished(build);
        let wanted = match passes {
            true => (Some(0), pair(build)),
            false => (Some(1), before),
        };
        assert_eq!(
            (code, copies(&second.join("kind"))),
            wanted,
            "{row}: {output}"
        );
        assert_eq!(told(&output), !passes, "{row}: {output}");
        assert_eq!(quiet(&output), !passes, "{row}: {output}");
        assert!(verifies(&second.join("kind")), "{row}");
    }
    let linked = dir.join("linked");
    std::fs::create_dir_all(linked.join("kind")).unwrap();
    for file in ["start-form.lock", "closure.txt"] {
        std::fs::write(linked.join("kind").join(file), "kept\n").unwrap();
    }
    launched(&linked);
    let committed = concat!(
        "set -e\ngit init -q tree\ncd tree\n",
        "printf kept.lock > kept.lock\nln -s kept.lock Cargo.lock\necho input > file\n",
        "git add kept.lock Cargo.lock file\n",
        "git -c user.name=n -c user.email=e@e -c commit.gpgsign=false commit -q -m linked\n",
        "test -z \"$(git status --porcelain --untracked-files=all)\"\n",
        "test -z \"$(git ls-files -v | awk '!/^H /')\"\n",
        "test \"$(git hash-object --no-filters Cargo.lock)\" = \"$(git rev-parse HEAD:Cargo.lock)\"\n",
    );
    let (code, output) = ran(&linked, committed, &[]);
    assert_eq!(code, Some(0), "{output}");
    let seeded = [
        strict,
        &later_helpers,
        locking,
        staging,
        ":\n",
        later_segment,
        "\n",
    ]
    .concat();
    let (code, output) = ran(&linked, &seeded, &[("BUILD", os("old"))]);
    let stood = (Some(0), pair("old"));
    assert_eq!((code, copies(&linked.join("kind"))), stood, "{output}");
    let (code, output) = ran(&linked.join("tree"), &at_first, &[]);
    let found = (code, output.contains(marker), output.contains("clean: "));
    assert_eq!(found, (Some(1), false, false), "{output}");
    let (code, output) = ran(&linked, &at_second, &[("BUILD", os("new"))]);
    let found = (
        code,
        copies(&linked.join("kind")),
        output.contains("clean: "),
    );
    assert_eq!(found, (Some(1), pair("old"), false), "{output}");
    assert!(verifies(&linked.join("kind")) && quiet(&output), "{output}");
    let copied = [COPIED_IN, "\n"].concat();
    let copied = copied.as_str();
    assert_eq!(first.matches(copied).count(), 1);
    let kept_form = dir.join("kept-form");
    std::fs::create_dir(&kept_form).unwrap();
    std::fs::write(kept_form.join("start-form.lock"), "kept-form\n").unwrap();
    let printing = dir.join("kept-form-launcher");
    std::fs::create_dir_all(printing.join("scripts")).unwrap();
    std::fs::write(printing.join("scripts/tool.sh"), LAUNCHER).unwrap();
    let from_kept = [strict, "kind=\"$KIND\" root=\"$LAUNCHED\"\n"].concat();
    let from_blob = raw.strip_suffix(write).expect("the raw write's lines");
    for (name, lead, line, bytes) in [
        ("the kept file", from_kept.as_str(), copied, "kept-form\n"),
        ("the commit's blob", from_blob, write, "kept\n"),
    ] {
        for (row, setup, stands) in [
            ("no entry", ":", None),
            (
                "a link to a regular file",
                "echo other > ../other\nln -s ../other Cargo.lock",
                Some("other\n"),
            ),
            ("a dangling link", "ln -s ../nowhere Cargo.lock", None),
            ("a regular file", "echo own > Cargo.lock", Some("own\n")),
        ] {
            let start = dir.join("writes").join(name).join(row).join("tree");
            std::fs::create_dir_all(&start).unwrap();
            let script = [lead, setup, "\n", line].concat();
            let set = [
                ("KIND", kept_form.as_os_str()),
                ("ROOT", tree.as_os_str()),
                ("LAUNCHED", printing.as_os_str()),
            ];
            let (code, output) = ran(&start, &script, &set);
            let written = start.join("Cargo.lock");
            let plain = std::fs::symlink_metadata(&written).is_ok_and(|meta| meta.is_file());
            let read = std::fs::read_to_string(&written).ok();
            match row == "no entry" {
                true => assert_eq!(
                    (code, plain, read.as_deref()),
                    (Some(0), true, Some(bytes)),
                    "{name}, {row}: {output}"
                ),
                false => assert_eq!(
                    (code, read.as_deref()),
                    (Some(1), stands),
                    "{name}, {row}: {output}"
                ),
            }
            assert!(!start.with_file_name("nowhere").exists(), "{name}, {row}");
        }
    }
    let start = dir.join("writes").join("a plain redirect").join("tree");
    std::fs::create_dir_all(&start).unwrap();
    let plain = concat!(
        "echo other > ../other\nln -s ../other Cargo.lock\n",
        tool!("lock \"$kind\" > Cargo.lock\n"),
    );
    let set = [
        ("KIND", kept_form.as_os_str()),
        ("LAUNCHED", printing.as_os_str()),
    ];
    let (code, output) = ran(&start, &[from_kept.as_str(), plain].concat(), &set);
    let other = std::fs::read_to_string(start.with_file_name("other")).ok();
    assert_eq!(
        (code, other.as_deref()),
        (Some(0), Some("kept-form\n")),
        "{output}"
    );

    let fed = dir.join("fed");
    std::fs::create_dir_all(fed.join("stubs")).unwrap();
    std::fs::create_dir(fed.join("work")).unwrap();
    for name in ["git", "cargo"] {
        let logs = "#!/bin/sh\necho \"$0\" >> \"$LOG\"\nexit 1\n";
        executable(&fed.join("stubs").join(name), logs);
    }
    let feed = concat!(
        "printf 'bash\\n%s\\nexit 0\\n' \"$BLOCK\" ",
        "| env KESTRIKE_MEASURE_INSTALL_RUN=set PATH=\"$STUBS:$PATH\" bash\n",
    );
    let bare = (later.strip_prefix("(\n")).and_then(|block| block.strip_suffix("\n)"));
    let log = fed.join("log");
    for (block, runs_on) in [(later, false), (bare.expect("one compound command"), true)] {
        let _ = std::fs::remove_file(&log);
        let set = [
            ("BLOCK", os(block).to_owned()),
            ("STUBS", fed.join("stubs").as_os_str().to_owned()),
            ("LOG", log.as_os_str().to_owned()),
        ];
        let set: Vec<(&str, &std::ffi::OsStr)> = set
            .iter()
            .map(|(name, value)| (*name, value.as_ref()))
            .collect();
        let (_, output) = ran(&fed.join("work"), feed, &set);
        assert_eq!(log.exists(), runs_on, "{output}");
    }
    let stubs = fed.join("stubs");
    let started = "env KESTRIKE_MEASURE_INSTALL_RUN=set PATH=\"$STUBS:$PATH\" bash -c \"$BLOCK\"\n";
    for (row, placed, runs_on) in [
        (
            "the first block, a command of its own",
            format!("{first}\n"),
            false,
        ),
        (
            "the later block, a command of its own",
            format!("{later}\n"),
            false,
        ),
        (
            "the condition of an if",
            format!("if {later}\nthen :\nfi\n"),
            true,
        ),
        ("ahead of ||", format!("{later} || :\n"), true),
        ("ahead of &&", format!("{later} && :\n"), true),
    ] {
        let _ = std::fs::remove_file(&log);
        let set = [
            ("BLOCK", os(&placed)),
            ("STUBS", stubs.as_os_str()),
            ("LOG", log.as_os_str()),
        ];
        let (code, output) = ran(&fed.join("work"), started, &set);
        assert_eq!(log.exists(), runs_on, "{row}: {output}");
        if !runs_on {
            assert!(
                code.is_some_and(|code| code != 0),
                "{row}: {code:?} {output}"
            );
            let made = ["kestrike-kind", "kestrike-start"].map(|name| fed.join(name).exists());
            assert_eq!(made, [false, false], "{row}");
        }
    }

    let locked = [
        strict,
        "export GIT_NO_REPLACE_OBJECTS=1\nhead=\"$(git rev-parse HEAD)\"\n",
        function(later, "locked"),
    ]
    .concat();
    let marked = "git update-index --assume-unchanged Cargo.lock\necho more >> Cargo.lock\n";
    let linked = "cp Cargo.lock ../kept.lock\nln -sf ../kept.lock Cargo.lock\n";
    let untracked = concat!(
        "git rm -q --cached Cargo.lock\n",
        "git -c user.name=n -c user.email=e@e -c commit.gpgsign=false commit -q -m untracked\n",
        "head=\"$(git rev-parse HEAD)\"\n",
    );
    for (row, setup, code) in [
        ("the committed lock", "", Some(0)),
        ("a marked and changed lock", marked, Some(1)),
        ("a link at the lock's name", linked, Some(1)),
        ("a commit that tracks no lock", untracked, Some(1)),
    ] {
        let (ended, output) = ran(&repo, &[&locked, setup, "locked\n"].concat(), &[]);
        assert_eq!(ended, code, "{row}: {output}");
        let restore = "git update-index --no-assume-unchanged Cargo.lock\nrm -f Cargo.lock\ngit checkout -q -- Cargo.lock\n";
        if setup != untracked {
            assert_eq!(ran(&repo, restore, &[]).0, Some(0), "{row}");
        }
    }

    let configured = [
        strict,
        "export GIT_NO_REPLACE_OBJECTS=1\nroot=\"$(pwd -P)\" head=\"$(git rev-parse HEAD)\"\n",
        function(later, "configured"),
    ]
    .concat();
    let committed = "rm -f .cargo/config.toml\ngit checkout -q -- .cargo/config.toml\n";
    let linked = "cp .cargo/config.toml ../kept.toml\nln -sf ../kept.toml .cargo/config.toml\n";
    let entry = " reads\n.cargo/config\n";
    let other = " reads\n.cargo/config.toml, not the blob of ";
    for (row, setup, restore, told) in [
        ("the committed file", "", "", None),
        (
            "a directory at .cargo/config",
            "mkdir .cargo/config\n",
            "rmdir .cargo/config\n",
            Some(entry),
        ),
        (
            "a link to the committed bytes at .cargo/config.toml",
            linked,
            committed,
            Some(other),
        ),
        (
            "no .cargo/config.toml",
            "rm .cargo/config.toml\n",
            committed,
            Some(other),
        ),
        (
            "a line added to .cargo/config.toml",
            "echo more >> .cargo/config.toml\n",
            committed,
            Some(other),
        ),
    ] {
        let (code, output) = ran(
            &repo,
            &[&configured, setup, "configured \"$root\" \"$head\"\n"].concat(),
            &[],
        );
        let wanted = match told {
            Some(_) => Some(1),
            None => Some(0),
        };
        assert_eq!(code, wanted, "{row}: {output}");
        let named = told.is_none_or(|told| output.contains("clean: ") && output.contains(told));
        assert!(named, "{row}: {output}");
        assert_eq!(ran(&repo, restore, &[]).0, Some(0), "{row}");
    }
    let ignored = concat!(
        "set -e\nmkdir -p .git/info\nprintf '.cargo/extra.toml\\n' >> .git/info/exclude\n",
        "printf '[build]\\nincremental = true\\n' > .cargo/extra.toml\n",
    );
    assert_eq!(ran(&repo, ignored, &[]).0, Some(0));
    let tracked = concat!(
        "set -e\n",
        "git -c user.name=n -c user.email=e@e -c commit.gpgsign=false commit -q -a -m configured\n",
        "test -z \"$(git status --porcelain --untracked-files=all -- .cargo)\"\n",
    );
    let script = [tracked, &configured, "configured \"$root\" \"$head\"\n"].concat();
    let told =
        " reads\n.cargo/config.toml, which holds include, a backslash or a byte order mark\n";
    let rows: [(&str, &[u8], bool); 8] = [
        (
            "the plain key",
            b"include = [\"extra.toml\"]\n[build]\n",
            true,
        ),
        (
            "a quoted key with its first letter as the escape of four digits",
            b"\"\\u0069nclude\" = [\"extra.toml\"]\n[build]\n",
            true,
        ),
        (
            "a quoted key with its first letter as the escape of eight digits",
            b"\"\\U00000069nclude\" = [\"extra.toml\"]\n[build]\n",
            true,
        ),
        (
            "a quoted key with its first letter as the escape of two digits",
            b"\"\\x69nclude\" = [\"extra.toml\"]\n[build]\n",
            true,
        ),
        (
            "the plain key behind a byte order mark",
            b"\xef\xbb\xbfinclude = [\"extra.toml\"]\n[build]\n",
            true,
        ),
        (
            "a byte order mark ahead of a file with no such key",
            b"\xef\xbb\xbf[build]\n",
            true,
        ),
        (
            "the key as an array of tables behind another table",
            b"[build]\nincremental = false\n[[include]]\npath = \"extra.toml\"\n",
            true,
        ),
        ("a file that holds none of the three", b"[build]\n", false),
    ];
    let mut observed = Vec::new();
    let mut expected = Vec::new();
    for (row, bytes, refused) in rows {
        std::fs::write(repo.join(".cargo/config.toml"), bytes).unwrap();
        let (code, output) = ran(&repo, &script, &[]);
        let named = output.contains("clean: ") && output.contains(told);
        observed.push((row, code, named));
        expected.push(match refused {
            true => (row, Some(1), true),
            false => (row, Some(0), false),
        });
    }
    assert_eq!(
        observed, expected,
        "each tracked .cargo/config.toml beside an ignored file that stands"
    );
    assert!(repo.join(".cargo/extra.toml").is_file());
}

#[test]
fn each_block_of_the_recipe_lists_its_release_executable_and_its_measure_copy_for_the_cases_that_arm_the_refusal()
 {
    let [first, later] = blocks();
    let body = function(first, "unarmed");
    assert_eq!(body, function(later, "unarmed"));
    assert_eq!(body.lines().count(), 8);
    for (block, units, cases) in [(first, UNITS, "--lib"), (later, "", "--test cell_unit")] {
        let lines = commands(block);
        let calls: Vec<usize> = (0..lines.len())
            .filter(|&at| lines[at].starts_with("unarmed "))
            .collect();
        let (release, copy) = match (block == first, calls.as_slice()) {
            (true, [release, copy]) => (*release, Some(*copy)),
            (false, [release]) => (*release, None),
            _ => panic!("{} calls of unarmed", calls.len()),
        };
        let around = |at: usize| (lines[at - 1], lines[at], lines[at + 1]);
        let run = format!("{units}cargo test --locked -p kestrike {cases} --release -- \\");
        assert_eq!(
            around(release),
            (
                r#"held="$(sha256sum "$release")""#,
                r#"unarmed "$release""#,
                run.as_str()
            )
        );
        assert_eq!(lines[release + 2], RUN_TAIL);
        match copy {
            Some(copy) => assert_eq!(
                around(copy),
                (
                    "exec 7< /dev/fd/7",
                    "unarmed /dev/fd/7",
                    r#"reads 0 /dev/fd/7 'test result: ok\. 1 passed; 0 failed; .*'"#
                )
            ),
            None => assert!(
                !block.contains("/dev/fd/7 'test result") && block.contains(CHECKED[0]),
                "a later build checks its copy's symbols in place of a listing and a probe"
            ),
        }
    }
    let head_form = include_str!("binding.rs") != include_str!("binding_start.rs");
    let allocator =
        "an_armed_refusal_fails_the_thread_s_next_allocation_or_growth_once_and_counts_it";
    let cell = "a_flush_whose_key_reservation_is_refused_writes_its_rows_once_and_its_phase_closes_with_no_compared_sum";
    let defined = |source: &str, name: &str| source.matches(&format!("fn {name}()")).count();
    let instrument = include_str!("../../../../../instrument.rs");
    assert_eq!(defined(instrument, allocator), usize::from(head_form));
    assert_eq!(defined(include_str!("measure_tests.rs"), cell), 1);
    for name in [allocator, cell] {
        assert_eq!(body.matches(&format!("-e '{name}'")).count(), 1, "{name}");
    }
    assert_eq!(body.matches(" -e '").count(), 2);

    let scratch = Scratch::new();
    let dir = scratch.path();
    let measure = "storage::device::spdk::hardware_tests::cell::measure::measure: test";
    let other = "storage::device::spdk::hardware_tests::cell::commands::check: test";
    let listed = |lines: &[&str], code: u8| {
        let rows: String = lines.iter().map(|line| format!("{line}\n")).collect();
        format!(
            "#!/bin/sh\ntest \"$1\" = --list || exit 9\ncat <<'ROWS'\n{rows}ROWS\nexit {code}\n"
        )
    };
    let armed = format!("instrument::tests::{allocator}: test");
    let flushed =
        format!("storage::device::spdk::hardware_tests::cell::measure_tests::{cell}: test");
    let script = [
        "set -e -o pipefail\n",
        body,
        "unarmed ./listed\necho reached\n",
    ]
    .concat();
    for (row, lines, code, passes) in [
        (
            "the measure's entry beside another case",
            vec![other, measure],
            0,
            true,
        ),
        (
            "the allocator's arming case",
            vec![measure, &armed],
            0,
            false,
        ),
        ("the cell's arming case", vec![&flushed, measure], 0, false),
        ("no entry of the measure", vec![other], 0, false),
        ("an empty listing", vec![], 0, false),
        ("a listing that fails", vec![other, measure], 2, false),
    ] {
        executable(&dir.join("listed"), &listed(&lines, code));
        let (ended, output) = ran(dir, &script, &[]);
        assert_eq!(ended == Some(0), passes, "{row}: {output}");
        assert_eq!(output.contains("reached"), passes, "{row}: {output}");
    }
}

#[test]
fn the_probe_fails_with_the_tick_it_found_in_a_build_that_reads_another_tick_than_the_shipped_one()
{
    let body = concat!(
        "pub(crate) fn built_at_the_shipped_tick() {\n",
        "    let found = warm_cycle::install_run();\n",
        "    assert!(found == SHIPPED_INSTALL_RUN, \"install_run found {found}\");\n",
        "    let (lane, installed, pending, publishing) = warm_cycle::install_tick();\n",
        "    let whole = lane > 16 && installed == lane && pending == 0 && publishing;\n",
        "    assert!(\n        whole,\n",
        "        \"one install tick of a lane of {lane} entries: {installed} installed and {pending} pending\"\n",
        "    );\n}\n",
    );
    assert_eq!(include_str!("measure.rs").matches(body).count(), 1);
    assert!(!include_str!("measure.rs").contains("/*"));
    let found = crate::storage::warm_cycle::install_run();
    let ended = std::panic::catch_unwind(super::measure::built_at_the_shipped_tick);
    if found == SHIPPED_INSTALL_RUN {
        assert!(ended.is_ok());
        return;
    }
    assert_eq!(found.to_string(), test_tick());
    let tick = crate::storage::warm_cycle::install_tick();
    assert_eq!(tick, (23, found, 23 - found, false));
    let refusal = ended.expect_err("the probe passes at another tick than the shipped one");
    let line = format!("{FOUND}{found}");
    assert_eq!(refusal.downcast_ref::<String>(), Some(&line));
}

#[test]
fn private_state_dir_admits_a_private_directory_and_names_a_group_or_other_writable_entry() {
    use std::os::unix::fs::MetadataExt;
    let scratch = Scratch::new();
    let owner = std::fs::metadata(scratch.path()).unwrap().uid();
    let (parent, state) = (
        scratch.path().join("parent"),
        scratch.path().join("parent/state"),
    );
    let mode = |path: &PathBuf, mode| {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    std::fs::create_dir(&parent).unwrap();
    std::fs::create_dir(&state).unwrap();
    mode(&parent, 0o700);
    mode(&state, 0o700);
    let checked = |path: &PathBuf| super::binding::private_state_dir(path, owner);
    if checked(&scratch.path().to_path_buf()).is_err() {
        assert!(
            checked(&state).is_err(),
            "an ancestor of the scratch directory is shared"
        );
        return;
    }
    assert_eq!(checked(&state), Ok(()));
    mode(&parent, 0o770);
    assert_eq!(checked(&state), Err(parent.clone()));
    mode(&parent, 0o700);
    mode(&state, 0o702);
    assert_eq!(checked(&state), Err(state.clone()));
    mode(&state, 0o700);
    assert_eq!(checked(&state), Ok(()));
}

#[test]
fn a_kind_this_form_does_not_attach_is_refused_by_name() {
    assert_eq!(attached("ebs"), Ok(()));
    for kind in ["nvme", "hdd", "ebs-io2", ""] {
        let refused = attached(kind).unwrap_err();
        assert!(refused.starts_with(&format!("kind {kind}: ")), "{refused}");
    }
}

#[test]
fn a_link_or_a_fifo_at_the_mappings_name_is_refused_with_nothing_released() {
    let mut quiet = spawn_quiet();
    let scratch = Scratch::new();
    let state = scratch.path().join("state");
    std::fs::create_dir(&state).unwrap();
    let mappings = Record::sample();
    let pair = mappings.pair();
    let host = made_host(scratch.path(), pair.0, pair.1);
    let binder = Binder::new(host, state.clone());
    let path = mappings_path(&state);
    let aside = scratch.path().join("mappings-aside");
    mappings.write(&scratch.held_at(&state));
    std::fs::rename(&path, &aside).unwrap();
    symlink(&aside, &path).unwrap();
    let kept = std::fs::read(&aside).unwrap();
    let refused_under = |state: &std::path::Path| {
        let lock = freed(|| OwnerLock::acquire(state).map_err(|_| "the owner lock".to_owned()));
        let lock = lock.unwrap();
        let read = held(&lock, pair).unwrap_err();
        assert!(read.starts_with("the mappings file: "), "{read}");
        let admitted = admitted_volume(&lock, pair, SERIAL, None);
        assert_eq!(admitted, Err(Refused::new("mappings")));
    };
    refused_under(&state);
    let refusal = Err("release: the mappings file: mappings".to_owned());
    assert_eq!(
        freed(|| release(SERIAL, None, &binder, || u64::MAX)),
        refusal
    );
    assert!(std::fs::symlink_metadata(&path).unwrap().is_symlink());
    assert_eq!(std::fs::read(&aside).unwrap(), kept);

    std::fs::remove_file(&path).unwrap();
    let mut mkfifo = std::process::Command::new("mkfifo");
    let pipe = std::process::Stdio::piped;
    let made = super::binding::spawned(
        &mut quiet,
        mkfifo
            .arg(&path)
            .stdin(std::process::Stdio::null())
            .stderr(pipe())
            .stdout(pipe()),
    );
    let made = made
        .and_then(std::process::Child::wait_with_output)
        .unwrap();
    assert!(made.status.success());
    refused_under(&state);
    assert_eq!(
        freed(|| release(SERIAL, None, &binder, || u64::MAX)),
        refusal
    );
    let left = std::fs::symlink_metadata(&path).unwrap().file_type();
    assert!(std::os::unix::fs::FileTypeExt::is_fifo(&left));
}

#[test]
fn a_mappings_file_of_the_other_format_is_refused_and_left_in_place() {
    let _quiet = spawn_quiet();
    let scratch = Scratch::new();
    let state = scratch.path().join("state");
    std::fs::create_dir(&state).unwrap();
    let mappings = Record::sample();
    let pair = mappings.pair();
    mappings.write_in_the_other_format(&scratch.held_at(&state));
    let path = mappings_path(&state);
    let lock = locked(&state);
    let before = (std::fs::read(&path).unwrap(), listing(&state));
    let unread = match before.0.starts_with(b"format=3\n") {
        true => "the mappings file: OtherVersion { record: 3, build: 5 }",
        false => "the mappings file: Version",
    };
    let read = held(&lock, pair).unwrap_err();
    assert_eq!(read, unread);
    let admitted = admitted_volume(&lock, pair, SERIAL, None);
    assert_eq!(admitted, Err(Refused::new("mappings")));
    let inputs = inputs(&state);
    let host = made_host(scratch.path(), pair.0, pair.1);
    let probe = probed(&inputs.base(), &host, &lock).unwrap_err();
    assert_eq!(probe, unread);
    drop(lock);
    let binder = Binder::new(host, state.clone());
    let released = freed(|| release(SERIAL, None, &binder, || u64::MAX));
    assert_eq!(
        released,
        Err("release: the mappings file: mappings".to_owned())
    );
    assert_eq!((std::fs::read(&path).unwrap(), listing(&state)), before);
}

#[test]
fn a_bind_request_names_the_volume_alone_and_a_request_for_an_eni_is_refused() {
    let manifest = Record::sample().manifest();
    for serial in [SERIAL, OTHER_SERIAL] {
        assert!(requests_a_volume_alone(serial, &manifest), "{serial}");
    }
    assert_eq!(without_eni(&|_| None), Ok(()));
    let asked = |name: &str| (name == "KESTRIKE_CELL_ENI").then(|| "eni-0abc".into());
    let refused = without_eni(&asked).unwrap_err();
    assert!(refused.starts_with("KESTRIKE_CELL_ENI: "), "{refused}");
    let empty = |name: &str| (name == "KESTRIKE_CELL_ENI").then(std::ffi::OsString::new);
    assert!(without_eni(&empty).is_err());
}

#[test]
fn a_standing_binding_is_reused_only_under_its_recorded_manifest_on_a_matching_host() {
    let _quiet = spawn_quiet();
    let scratch = Scratch::new();
    let state = scratch.path().join("state");
    std::fs::create_dir(&state).unwrap();
    let inputs = inputs(&state);
    let mappings = Record::sample();
    let path = mappings_path(&state);
    mappings.write(&scratch.held_at(&state));
    let pair = mappings.pair();
    let host = made_host(scratch.path(), pair.0, pair.1);
    on_driver(&host, BDF, "vfio-pci");
    let lock = locked(&state);
    let other = mappings.of_another_manifest().manifest();
    assert_eq!(
        reusable(&lock, &host, &other),
        Err("the standing binding records another manifest".to_owned())
    );
    let recorded = mappings.manifest();
    assert_eq!(reusable(&lock, &host, &recorded), Err("Kernel".to_owned()));

    let device = probed(&inputs.base(), &host, &lock).unwrap();
    assert_eq!(device.step, Binding::Reuse);
    let binder = Binder::new(host, state.clone());
    let before = (std::fs::read(&path).unwrap(), listing(&state));
    let mut now = clock();
    let limit: (&mut dyn FnMut() -> Option<u64>, u64) = (&mut now, u64::MAX);
    let bound = bind(&device, &other, &binder, lock, limit, &inputs.base());
    let named = "wc-manifest: the standing binding records another manifest".to_owned();
    assert_eq!(bound, Err((named, Standing::Unrestored)));
    let taken = || OwnerLock::acquire(&state).map_err(|_| "the owner lock".to_owned());
    let lock = freed(taken).unwrap();
    let mut now = clock();
    let limit: (&mut dyn FnMut() -> Option<u64>, u64) = (&mut now, u64::MAX);
    let bound = bind(&device, &recorded, &binder, lock, limit, &inputs.base());
    let named = "wc-manifest: Kernel".to_owned();
    assert_eq!(bound, Err((named, Standing::Unrestored)));
    assert_eq!((std::fs::read(&path).unwrap(), listing(&state)), before);
}

#[test]
fn a_standing_binding_under_its_manifest_on_a_matching_host_is_reused() {
    let _quiet = spawn_quiet();
    let scratch = Scratch::new();
    let state = scratch.path().join("state");
    std::fs::create_dir(&state).unwrap();
    let inputs = inputs(&state);
    let sample = Record::sample();
    let pair = sample.pair();
    let host = made_host(scratch.path(), pair.0, pair.1);
    let mappings = sample.approved_on(&host);
    let path = mappings_path(&state);
    mappings.write(&scratch.held_at(&state));
    on_driver(&host, BDF, "vfio-pci");
    let manifest = mappings.manifest();
    let lock = locked(&state);
    assert_eq!(reusable(&lock, &host, &manifest), Ok(()));
    let unapproved = sample.manifest();
    assert_eq!(
        reusable(&lock, &host, &unapproved),
        Err("the standing binding records another manifest".to_owned())
    );
    let device = probed(&inputs.base(), &host, &lock).unwrap();
    assert_eq!(device.step, Binding::Reuse);
    let binder = Binder::new(host.clone(), state.clone());
    let before = (std::fs::read(&path).unwrap(), listing(&state));
    let mut now = clock();
    let limit: (&mut dyn FnMut() -> Option<u64>, u64) = (&mut now, u64::MAX);
    let bound = bind(&device, &manifest, &binder, lock, limit, &inputs.base());
    assert_eq!(bound.as_ref(), Ok(device.bound.as_ref().unwrap()));
    assert_eq!((std::fs::read(&path).unwrap(), listing(&state)), before);

    for record in [true, false] {
        let parked = state.join(DISCARD);
        let aside = scratch.path().join("aside");
        let held = scratch.held_at(&aside);
        std::fs::create_dir_all(&held).unwrap();
        match record {
            true => {
                (mappings.swapped(OTHER_SERIAL, OTHER_BDF)).write(&held);
                std::fs::rename(mappings_path(&aside), &parked).unwrap();
            }
            false => std::fs::write(&parked, b"an operator's input\n").unwrap(),
        }
        let stood = (before.clone(), std::fs::read(&parked).unwrap());
        let lock = locked(&state);
        let refused = probed(&inputs.base(), &host, &lock).unwrap_err();
        let occupied = format!("the mappings file: {HELD_DISCARD}");
        assert_eq!(refused, occupied, "a record at the discard name: {record}");
        drop(lock);
        let parked_bytes = std::fs::read(&parked).unwrap();
        std::fs::remove_file(&parked).unwrap();
        let left = (std::fs::read(&path).unwrap(), listing(&state));
        assert_eq!((left, parked_bytes), stood);
    }

    let mark = state.join("cell-unstopped");
    std::fs::write(&mark, "").unwrap();
    let lock = locked(&state);
    let unstopped = probed(&inputs.base(), &host, &lock).unwrap_err();
    assert!(unstopped.contains("reboot the host"), "{unstopped}");
    assert_eq!(std::fs::read(&mark).unwrap(), b"");
    assert_eq!(std::fs::read(&path).unwrap(), before.0);
    std::fs::write(&mark, &device.boot).unwrap();
    let mut now = clock();
    let limit: (&mut dyn FnMut() -> Option<u64>, u64) = (&mut now, u64::MAX);
    let under = bind(&device, &manifest, &binder, lock, limit, &inputs.base());
    let unproven =
        "a driver's stop was unproven in this boot: reboot the host before the next bind";
    let refused = Err((unproven.to_owned(), Standing::Unrestored));
    assert_eq!(
        under, refused,
        "the standing bind step under a mark of this boot"
    );
    assert_eq!(std::fs::read(&path).unwrap(), before.0);
    std::fs::remove_file(&mark).unwrap();

    let release = host.proc().join("sys/kernel/osrelease");
    std::fs::write(&release, "6.1.0-other\n").unwrap();
    let lock = locked(&state);
    assert_eq!(reusable(&lock, &host, &manifest), Err("Kernel".to_owned()));
    let mut now = clock();
    let limit: (&mut dyn FnMut() -> Option<u64>, u64) = (&mut now, u64::MAX);
    let bound = bind(&device, &manifest, &binder, lock, limit, &inputs.base());
    let named = "wc-manifest: Kernel".to_owned();
    assert_eq!(bound, Err((named, Standing::Unrestored)));
    let loaded = host.sys().join("module/vfio_pci/srcversion");
    std::fs::write(&release, "6.1.0-wc\n").unwrap();
    std::fs::write(&loaded, "0000\n").unwrap();
    let lock = locked(&state);
    let unloaded = reusable(&lock, &host, &manifest).unwrap_err();
    assert!(unloaded.starts_with("Loaded("), "{unloaded}");
    assert_eq!((std::fs::read(&path).unwrap(), listing(&state)), before);
}

#[test]
fn a_manifest_is_read_once_with_the_digest_of_its_bytes_and_a_missing_one_is_refused() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let scratch = Scratch::new();
    let owner = std::fs::metadata(scratch.path()).unwrap().uid();
    let path = scratch.path().join("manifest");
    assert_eq!(Manifest::read(&path, owner), Err("NotFound".to_owned()));
    let text = format!(
        "kernel=6.1.0-wc\nconfig_sha256={}\npatch=distribution-unpatched\n\
         module=vfio_pci:/lib/modules/6.1.0-wc/extra/vfio-pci.ko:{}:4C1D2E3F4A5B6C7D8E9F0A1\n",
        "aa".repeat(32),
        "bb".repeat(32)
    );
    std::fs::write(&path, &text).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    let read = Manifest::read(&path, owner).unwrap();
    assert_eq!(read.sha256(), sha256_of(text.as_bytes()));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
    assert!(Manifest::read(&path, owner.wrapping_add(1)).is_err());
    for writable in [0o620, 0o602, 0o622] {
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(writable)).unwrap();
        assert!(Manifest::read(&path, owner).is_err(), "{writable:o}");
    }
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(Manifest::read(&path, owner).as_ref(), Ok(&read));
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    std::fs::write(&path, "kernel=6.1.0-wc\n").unwrap();
    let malformed = Manifest::read(&path, owner).unwrap_err();
    assert!(malformed.starts_with("Manifest("), "{malformed}");
    let link = scratch.path().join("link");
    symlink(&path, &link).unwrap();
    assert!(Manifest::read(&link, owner).is_err());
}

#[test]
fn a_missing_manifest_ends_the_run_with_exit_1_its_name_and_no_measure_line() {
    let scratch = Scratch::new();
    let owner = std::os::unix::fs::MetadataExt::uid(&std::fs::metadata(scratch.path()).unwrap());
    let inputs = inputs(scratch.path());
    let unread = Manifest::read(&scratch.path().join("absent"), owner);
    let named = "wc-manifest: NotFound".to_owned();
    for (step, standing) in [
        (Binding::Bind, Standing::None),
        (Binding::Reuse, Standing::Unrestored),
        (Binding::RemoveThenBind, Standing::Stale),
    ] {
        let refused = approved(&unread, step).err();
        assert_eq!(refused, Some((named.clone(), standing)));
    }
    let read = Record::sample().manifest();
    assert!(approved(&Ok(read), Binding::Bind).is_ok());

    let provenance = Provenance {
        wc_manifest_sha256: None,
        ..provenance()
    };
    let unjudged = || -> Result<Vec<String>, Unjudged> { panic!("the judge started") };
    let released = handed_back(Standing::None, |_| panic!("a release ran"));
    let end = ended(
        (&inputs, "ebs"),
        Err(named.clone()),
        released,
        unjudged,
        provenance,
    );
    assert_eq!((end.exit, end.measures.len()), (1, 0));
    assert_eq!(end.record["cut"], named.as_str());
    assert_eq!(end.record["release"], "no bind stood");
    let absent = end.record.get("wc_manifest_sha256");
    assert_eq!(absent, Some(&serde_json::Value::Null));
    let mut out = Vec::new();
    assert_eq!(finished(&inputs, end, true, &mut out), 1);
    let printed = String::from_utf8(out).unwrap();
    assert!(printed.contains("\nRECORD ") && !printed.contains("MEASURE "));
    assert_eq!(
        std::fs::read_dir(scratch.path().join("absent"))
            .err()
            .map(|error| error.kind()),
        Some(std::io::ErrorKind::NotFound)
    );
}

#[test]
fn a_covered_or_malformed_boot_or_instance_entry_gives_no_identity() {
    let _quiet = spawn_quiet();
    let scratch = Scratch::new();
    let state = scratch.path().join("state");
    std::fs::create_dir(&state).unwrap();
    let inputs = inputs(&state);
    let host = made_host(scratch.path(), INSTANCE, BOOT);
    let pair = (INSTANCE.to_owned(), BOOT.to_owned());
    assert_eq!(host.instance_and_boot(), Some(pair));
    assert!(boot_id(BOOT));
    let hyphens = "-".repeat(36);
    let digits = "0".repeat(36);
    let regrouped = "6f2a9a1c0-000-4000-8000-000000000002";
    let longer = format!("{BOOT}0");
    let fewer = "6f2a9a1c-0000-4000-8000";
    let more = format!("{BOOT}-0000");
    assert_eq!(regrouped.len(), BOOT.len());
    for boot in [
        "the boot",
        "",
        &hyphens,
        &digits,
        &BOOT.to_uppercase(),
        regrouped,
        &longer,
        fewer,
        &more,
    ] {
        assert!(!boot_id(boot), "{boot}");
        let host = made_host(scratch.path(), INSTANCE, boot);
        assert_eq!(host.instance_and_boot(), None, "{boot}");
    }
    for instance in [
        "",
        "i-",
        "i-0123",
        "i-0123456789ABCDEF0",
        "0123456789abcdef0",
    ] {
        let host = made_host(scratch.path(), instance, BOOT);
        assert_eq!(host.instance_and_boot(), None, "{instance}");
    }

    let host = made_host(scratch.path(), INSTANCE, BOOT);
    let mappings = Record::sample();
    mappings.write(&scratch.held_at(&state));
    let path = mappings_path(&state);
    super::measure::mark(&state, BOOT).unwrap();
    drop(locked(&state));
    let before = (std::fs::read(&path).unwrap(), listing(&state));
    let random = host.proc().join("sys/kernel/random");
    let board = host.sys().join("devices/virtual/dmi/id");
    let genuine = "/dev/root / xfs rw 0 0\n".to_owned();
    for covered in [&random, &board] {
        let inside = covered.strip_prefix(scratch.path()).unwrap();
        let mounts = format!("{genuine}tmpfs /{} tmpfs rw 0 0\n", inside.display());
        host.mounts(&mounts);
        assert_eq!(host.instance_and_boot(), None, "{}", covered.display());
        let lock = locked(&state);
        let refused = probed(&inputs.base(), &host, &lock).unwrap_err();
        assert_eq!(refused, "the host's identity");
        drop(lock);
        let binder = Binder::new(host.clone(), state.clone());
        let released = freed(|| release(SERIAL, None, &binder, || u64::MAX));
        assert_eq!(released, Err("release: the host's identity".to_owned()));
        assert_eq!((std::fs::read(&path).unwrap(), listing(&state)), before);
    }
    host.mounts(&genuine);
    let pair = (INSTANCE.to_owned(), BOOT.to_owned());
    assert_eq!(host.instance_and_boot(), Some(pair));
    let lock = locked(&state);
    let held_off = probed(&inputs.base(), &host, &lock).unwrap_err();
    assert!(held_off.contains("unproven in this boot"), "{held_off}");
    assert_eq!((std::fs::read(&path).unwrap(), listing(&state)), before);
}

/// A state directory whose record is approved on its host, with the recorded controller and a second EBS controller on the kernel driver, the state in which the product's release restores a device with one override write.
pub(crate) struct Bound {
    scratch: Scratch,
    pub(crate) state: PathBuf,
    state_dir: std::fs::File,
    host: Host,
    pub(crate) mappings: Record,
    pub(crate) recorded: Recorded,
    restored: PathBuf,
    untouched: PathBuf,
}

pub(crate) fn on_driver(host: &Host, bdf: &str, driver: &str) -> PathBuf {
    let pci = host.sys().join("bus/pci/devices").join(bdf);
    let bound = host.sys().join("bus/pci/drivers").join(driver);
    std::fs::create_dir_all(&bound).unwrap();
    std::fs::create_dir_all(&pci).unwrap();
    symlink(&bound, pci.join("driver")).unwrap();
    let attribute = pci.join("driver_override");
    written(attribute.clone(), "(null)\n");
    attribute
}

impl Bound {
    pub(crate) fn on(driver: &str) -> Self {
        Self::under(Scratch::new(), driver)
    }

    /// `under` sets the state directory to mode 0700, which clears an inherited set-group-ID bit, so `release` creates its handoff directory at mode 0700.
    pub(crate) fn under(scratch: Scratch, driver: &str) -> Self {
        let state = scratch.path().join("state");
        super::owner_tests::private(&scratch.held_at(&state));
        let sample = Record::sample();
        let pair = sample.pair();
        let host = made_host(scratch.path(), pair.0, pair.1);
        let mappings = sample.approved_on(&host);
        let state_dir = scratch.state_held().unwrap();
        mappings.write(&super::commands::within(&state_dir));
        let lock = locked(&state);
        let (recorded, current) = held(&lock, pair).unwrap().unwrap();
        assert!(current && recorded.serial() == SERIAL);
        drop(lock);
        planted(&host, "nvme1", recorded.bdf(), SERIAL, EBS);
        planted(&host, "nvme2", OTHER_BDF, OTHER_SERIAL, EBS);
        let restored = on_driver(&host, recorded.bdf(), driver);
        let untouched = on_driver(&host, OTHER_BDF, "nvme");
        Self {
            scratch,
            state,
            state_dir,
            host,
            mappings,
            recorded,
            restored,
            untouched,
        }
    }

    pub(crate) fn binder(&self) -> Binder {
        Binder::new(self.host.clone(), self.state.clone())
    }

    /// `held` returns a path to the state directory through its descriptor.
    pub(crate) fn held(&self) -> PathBuf {
        super::commands::within(&self.state_dir)
    }

    pub(crate) fn held_at(&self, path: &std::path::Path) -> PathBuf {
        let rooted = self.scratch.held_at(path);
        match rooted.strip_prefix(self.scratch.held_at(&self.state)) {
            Ok(below) if below.as_os_str().is_empty() => self.held(),
            Ok(below) => self.held().join(below),
            Err(_) => rooted,
        }
    }

    /// The bytes of a record of the other volume, written at `dir`'s mappings name.
    fn other_at(&self, dir: &std::path::Path) -> Vec<u8> {
        let held = self.held_at(dir);
        std::fs::create_dir_all(&held).unwrap();
        let other = self.mappings.swapped(OTHER_SERIAL, OTHER_BDF);
        other.write(&held);
        std::fs::read(mappings_path(&held)).unwrap()
    }

    /// # Panics
    ///
    /// `renew` panics if the reset reports any lines. When the reset encounters the directory held by `state_dir`, it preserves the directory and reports `<path>: the walk keeps this directory`.
    pub(crate) fn renew(&self, dir: &std::path::Path, made: bool) {
        let left = (self.scratch).renewed_keeping(dir, made, &self.state_dir);
        assert!(
            left.is_empty(),
            "the reset of {} left {left:?}",
            dir.display()
        );
    }

    pub(crate) fn overrides(&self) -> (String, String) {
        let read = |path: &PathBuf| std::fs::read_to_string(path).unwrap();
        (read(&self.restored), read(&self.untouched))
    }

    pub(crate) fn record(&self) -> Option<Vec<u8>> {
        standing_record(&self.state)
    }
}

pub(crate) fn standing_record(state: &std::path::Path) -> Option<Vec<u8>> {
    match super::binding::read_bytes(&mappings_path(state), 1 << 20, |_| true) {
        Ok(record) => Some(record),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => panic!("the mappings record: {error}"),
    }
}

#[test]
fn a_bound_fixture_s_reset_keeps_the_state_directory_it_holds_at_its_name_and_below_a_stand_in() {
    let bound = Bound::on("nvme");
    let state = bound.state.clone();
    let before = listing(&bound.held());
    assert!(
        !before.is_empty(),
        "premise: the held state directory's records"
    );
    let keeps = "the walk keeps this directory";
    let refused = |held_at: &std::path::Path| {
        let reset = std::panic::AssertUnwindSafe(|| bound.renew(&state, false));
        let told = std::panic::catch_unwind(reset);
        let told = told.map_err(|panic| panic.downcast::<String>().ok().map(|text| *text));
        let line = format!("{}: {keeps}", held_at.display());
        let left = format!("the reset of {} left {:?}", state.display(), [line]);
        assert_eq!(told, Err(Some(left)), "the held directory at {held_at:?}");
        assert_eq!(listing(&bound.held()), before, "the held state directory");
    };
    refused(&state);
    super::state::installed(&state, &bound.state_dir).expect("the held directory at its name");
    let aside = state.with_extension("aside");
    std::fs::rename(&state, &aside).unwrap();
    super::owner_tests::private(&state);
    std::fs::rename(&aside, state.join("inner")).unwrap();
    refused(&state.join("inner"));
    std::fs::rename(state.join("inner"), &aside).unwrap();
    std::fs::write(state.join("stand-in"), b"made").unwrap();
    bound.renew(&state, false);
    let gone = std::fs::symlink_metadata(&state).map(drop);
    let gone = gone.map_err(|error| error.kind());
    assert_eq!(
        gone,
        Err(io::ErrorKind::NotFound),
        "the stand-in at the name"
    );
    std::fs::rename(&aside, &state).unwrap();
    let behind = listing(&bound.held());
    assert_eq!(behind, before, "the held state directory behind the reset");
}

pub(crate) const UNRESTORED: &str = "(null)\n";
pub(crate) const RESTORED: &str = "\n";

fn names(entries: &[&str]) -> Vec<std::ffi::OsString> {
    entries.iter().map(std::ffi::OsString::from).collect()
}

fn overrides(restored: &str, untouched: &str) -> (String, String) {
    (restored.to_owned(), untouched.to_owned())
}

/// A scratch root made in a set-group-ID directory inherits the bit. The fixture sets its state directory to mode 0700, so `release` creates its handoff directory at mode 0700 and admits it.
#[test]
fn a_release_under_a_set_group_id_scratch_root_admits_the_handoff_it_creates() {
    let _quiet = spawn_quiet();
    let outer = Scratch::new();
    let parent = outer.path().join("set-group-id");
    super::owner_tests::private(&parent);
    let mode = |dir: &std::path::Path| {
        let meta = std::fs::symlink_metadata(dir).unwrap();
        std::os::unix::fs::MetadataExt::mode(&meta) & 0o7777
    };
    if mode(&parent) & 0o2000 == 0 {
        std::fs::set_permissions(&parent, PermissionsExt::from_mode(0o2700)).unwrap();
    }
    let bound = Bound::under(Scratch::under(&parent), "nvme");
    let root = mode(bound.scratch.path());
    assert_eq!(root, 0o2700, "premise: the scratch root inherits the bit");
    let created = std::rc::Rc::new(std::cell::Cell::new(None));
    let (noted, handoff) = (created.clone(), bound.state.join(HANDOFF));
    let at_the_write = move |reached: Handing| {
        if reached == Handing::Held {
            noted.set(Some(mode(&handoff)));
        }
    };
    let binder = bound.binder();
    let released = handing(at_the_write, || {
        freed(|| binder.release(SERIAL, None, AMPLE))
    });
    assert_eq!(released.as_ref(), Ok(&bound.recorded));
    assert_eq!(created.get(), Some(0o700), "the handoff directory's mode");
    assert_eq!(mode(&bound.state), 0o700, "the state directory's mode");
    assert_eq!(listing(&bound.state), names(&["bind.lock"]));
    assert_eq!(bound.overrides(), overrides(RESTORED, UNRESTORED));
    drop(locked(&bound.state));
}

/// A second cell command finds the owner lock taken at every record step of a release, from the write of the handoff copy behind the admission to the sync behind the removal of the cell's record, so its release and its bind are refused and the record stands as admitted until the release removes it.
#[test]
fn a_second_writer_is_held_out_from_the_release_s_admission_to_the_removal_of_the_record() {
    let _quiet = spawn_quiet();
    let bound = Bound::on("nvme");
    let (binder, second) = (bound.binder(), bound.binder());
    let manifest = bound.mappings.manifest();
    let admitted = bound.record();
    let (state, path) = (bound.state.clone(), mappings_path(&bound.state));
    type Bytes = Option<Vec<u8>>;
    type Refusals = Option<(Result<Recorded, String>, Result<Option<Recorded>, String>)>;
    type Seen = (RecordStep, Refusals, Bytes, Bytes, Bytes);
    let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::<Seen>::new()));
    let noted = seen.clone();
    let observe = move |step: RecordStep| {
        let free = OwnerLock::acquire(&state).is_ok();
        let refused = (!free).then(|| {
            let released = second.release(SERIAL, None, AMPLE);
            let bound = second.bind(OTHER_SERIAL, &manifest, false);
            (released, bound.map_err(|unbound| unbound.why))
        });
        let copy = std::fs::read(mappings_path(&state.join(HANDOFF))).ok();
        let record = std::fs::read(&path).ok();
        let moved = std::fs::read(state.join(DISCARD)).ok();
        noted
            .borrow_mut()
            .push((step, refused, record, copy, moved));
    };
    let release = || freed(|| binder.release(SERIAL, None, AMPLE));
    let (released, reached) = scripted(Vec::new(), Box::new(observe), release);
    assert_eq!(released.as_ref(), Ok(&bound.recorded));
    let seen = seen.take();
    assert_eq!(seen.len(), reached.len());
    for (step, refused, _, _, _) in &seen {
        let Some((released, bound)) = refused else {
            panic!("the owner lock was free at {step:?}");
        };
        let held = Err("release: the owner lock: WouldBlock".to_owned());
        assert_eq!(*released, held, "{step:?}");
        assert!(
            matches!(bound, Err(why) if why.starts_with("Lock(")),
            "{step:?}: {bound:?}"
        );
    }
    let unlinks: Vec<usize> = (seen.iter().enumerate())
        .filter_map(|(at, seen)| (seen.0 == RecordStep::Unlink).then_some(at))
        .collect();
    let &[product, cell] = unlinks.as_slice() else {
        panic!("the product's unlink and the cell's: {reached:?}");
    };
    assert!(product > 0, "{reached:?}");
    let named = |seen: &Seen| seen.2 == admitted && seen.4.is_none();
    assert!(seen[..cell].iter().all(named));
    assert_eq!((&seen[cell].2, &seen[cell].4), (&None, &admitted));
    assert_eq!(seen[product].3, admitted);
    let gone = |seen: &Seen| seen.2.is_none() && seen.3.is_none() && seen.4.is_none();
    assert!(cell + 1 < seen.len() && seen[cell + 1..].iter().all(gone));
    assert_eq!(listing(&bound.state), names(&["bind.lock"]));
    assert_eq!(bound.overrides(), overrides(RESTORED, UNRESTORED));
    drop(locked(&bound.state));
}

/// A record that a writer without the owner lock puts at the mappings name behind the admission is not released: the product restores the admitted volume from the handoff copy, and the release refuses the file by its state and leaves it in place. A record removed behind the admission is refused as unread.
#[test]
fn a_record_put_at_the_mappings_name_behind_the_admission_is_refused_and_stands_unreleased() {
    let _quiet = spawn_quiet();
    for at_the_product_s_unlink in [false, true] {
        let bound = Bound::on("nvme");
        let aside = bound.scratch.path().join("aside");
        let other = bound.other_at(&aside);
        let (staged, target) = (mappings_path(&aside), mappings_path(&bound.state));
        let mut pending = true;
        let observe = move |step: RecordStep| {
            if pending && (!at_the_product_s_unlink || step == RecordStep::Unlink) {
                std::fs::rename(&staged, &target).unwrap();
                pending = false;
            }
        };
        let binder = bound.binder();
        let release = || freed(|| binder.release(SERIAL, None, AMPLE));
        let (released, reached) = scripted(Vec::new(), Box::new(observe), release);
        let replaced = "release: the mappings file: mappings-replaced".to_owned();
        assert_eq!(released, Err(replaced), "{reached:?}");
        assert_eq!(bound.record(), Some(other));
        assert_eq!(listing(&bound.state), names(&["bind.lock", "mappings"]));
        assert_eq!(bound.overrides(), overrides(RESTORED, UNRESTORED));
        let unlinks = (reached.iter()).filter(|(step, _)| *step == RecordStep::Unlink);
        assert_eq!(unlinks.count(), 1, "{reached:?}");
        drop(locked(&bound.state));
    }

    let bound = Bound::on("nvme");
    let (binder, target) = (bound.binder(), mappings_path(&bound.state));
    let observe = move |step: RecordStep| {
        if step == RecordStep::Unlink {
            std::fs::remove_file(&target).unwrap();
        }
    };
    let release = || freed(|| binder.release(SERIAL, None, AMPLE));
    let (released, _) = scripted(Vec::new(), Box::new(observe), release);
    let unread = released.unwrap_err();
    assert!(
        unread.starts_with("release: the mappings file: unread, "),
        "{unread}"
    );
    assert_eq!(listing(&bound.state), names(&["bind.lock"]));
    assert_eq!(bound.overrides(), overrides(RESTORED, UNRESTORED));
}

/// Discard unlinks the admitted record at `DISCARD`. If a writer without the owner lock puts a record at `mappings` at that unlink, the release preserves that record byte for byte.
#[test]
fn a_record_put_at_the_mappings_name_at_the_discard_s_unlink_stands_behind_the_release() {
    let _quiet = spawn_quiet();
    let bound = Bound::on("nvme");
    let aside = bound.scratch.path().join("aside");
    let other = bound.other_at(&aside);
    let (staged, target) = (mappings_path(&aside), mappings_path(&bound.state));
    let mut unlinks = 0;
    let observe = move |step: RecordStep| {
        unlinks += usize::from(step == RecordStep::Unlink);
        if step == RecordStep::Unlink && unlinks == 2 {
            std::fs::rename(&staged, &target).unwrap();
        }
    };
    let binder = bound.binder();
    let release = || freed(|| binder.release(SERIAL, None, AMPLE));
    let (released, reached) = scripted(Vec::new(), Box::new(observe), release);
    assert_eq!(released.as_ref(), Ok(&bound.recorded), "{reached:?}");
    assert_eq!(bound.record(), Some(other));
    assert_eq!(listing(&bound.state), names(&["bind.lock", "mappings"]));
    assert_eq!(bound.overrides(), overrides(RESTORED, UNRESTORED));
    drop(locked(&bound.state));
}

/// A failed discard unlink leaves the admitted record at `DISCARD`. The next owner-lock tenure restores its bytes to `mappings`; the following tenure preserves them, and a later release removes the record.
#[test]
fn a_record_left_at_the_discard_name_returns_to_the_mappings_name_under_the_next_lock_tenure() {
    let _quiet = spawn_quiet();
    let bound = Bound::on("nvme");
    let admitted = bound.record();
    let binder = bound.binder();
    let eio = Scripted::Errno(libc::EIO);
    let failed = vec![
        (RecordStep::Unlink, Scripted::Pass),
        (RecordStep::Unlink, eio),
    ];
    let release = || freed(|| binder.release(SERIAL, None, AMPLE));
    let (released, reached) = scripted(failed, Box::new(|_| {}), release);
    let kind = io::Error::from_raw_os_error(libc::EIO).kind();
    let unremoved = format!("release: the mappings file: {kind:?}");
    assert_eq!(released, Err(unremoved), "{reached:?}");
    let stands = names(&["bind.lock", "mappings"]);
    assert_eq!(listing(&bound.state), stands, "behind the failed unlink");
    assert_eq!(bound.record(), admitted, "behind the failed unlink");
    std::fs::rename(mappings_path(&bound.state), bound.state.join(DISCARD)).unwrap();
    for tenure in 0..2 {
        drop(locked(&bound.state));
        assert_eq!(listing(&bound.state), stands, "tenure {tenure}");
        assert_eq!(bound.record(), admitted, "tenure {tenure}");
    }
    let released = freed(|| binder.release(SERIAL, None, AMPLE));
    assert_eq!(released.as_ref(), Ok(&bound.recorded));
    assert_eq!(listing(&bound.state), names(&["bind.lock"]));
    assert_eq!(bound.overrides(), overrides(RESTORED, UNRESTORED));
}

/// When `DISCARD` and `mappings` hold distinct records, two owner-lock tenures and a refused release preserve both records byte for byte.
#[test]
fn a_record_at_the_discard_name_beside_a_mappings_file_stays_through_two_tenures_and_a_release() {
    let _quiet = spawn_quiet();
    let bound = Bound::on("nvme");
    let admitted = bound.record();
    let aside = bound.scratch.path().join("aside");
    let other = bound.other_at(&aside);
    std::fs::rename(mappings_path(&aside), bound.state.join(DISCARD)).unwrap();
    let stand = |at: &str| {
        let both = names(&["bind.lock", DISCARD, "mappings"]);
        assert_eq!(listing(&bound.state), both, "{at}");
        assert_eq!(bound.record(), admitted, "{at}");
        let moved = std::fs::read(bound.state.join(DISCARD)).unwrap();
        assert_eq!(moved, other, "{at}");
    };
    for tenure in ["the first tenure", "the second tenure"] {
        drop(locked(&bound.state));
        stand(tenure);
    }
    let released = freed(|| bound.binder().release(SERIAL, None, AMPLE));
    let taken = format!("release: the mappings file: {HELD_DISCARD}");
    assert_eq!(released, Err(taken));
    stand("the release");
    assert_eq!(bound.overrides(), overrides(UNRESTORED, UNRESTORED));
}

/// Operator input at `DISCARD` retains its inode and bytes across an owner-lock tenure while the `mappings` path is vacant. After `mappings` returns, `release` rejects the conflict and preserves both files.
#[test]
fn a_file_at_the_discard_name_that_is_no_record_stays_there_through_a_tenure_and_a_release() {
    let _quiet = spawn_quiet();
    let bound = Bound::on("nvme");
    let admitted = bound.record();
    let (named, moved) = (mappings_path(&bound.state), bound.state.join(DISCARD));
    let kept = bound.scratch.path().join("kept");
    std::fs::rename(&named, &kept).unwrap();
    std::fs::write(&moved, b"an operator's input\n").unwrap();
    let identity = || {
        use std::os::unix::fs::MetadataExt;
        let meta = std::fs::symlink_metadata(&moved).unwrap();
        ((meta.dev(), meta.ino()), std::fs::read(&moved).unwrap())
    };
    let stood = identity();
    let lock = locked(&bound.state);
    assert_eq!(listing(&bound.state), names(&["bind.lock", DISCARD]));
    assert_eq!(identity(), stood);
    let parked = format!("the mappings file: no file, and {HELD_DISCARD}");
    assert_eq!(held(&lock, bound.mappings.pair()), Err(parked));
    drop(lock);
    std::fs::rename(&kept, &named).unwrap();
    let released = freed(|| bound.binder().release(SERIAL, None, AMPLE));
    let taken = format!("release: the mappings file: {HELD_DISCARD}");
    assert_eq!(released, Err(taken));
    let both = names(&["bind.lock", DISCARD, "mappings"]);
    assert_eq!(listing(&bound.state), both);
    assert_eq!((identity(), bound.record()), (stood, admitted));
    assert_eq!(bound.overrides(), overrides(UNRESTORED, UNRESTORED));
}

#[test]
fn a_replaced_record_stays_at_the_discard_name_where_a_third_takes_the_mappings_name() {
    let _quiet = spawn_quiet();
    let bound = Bound::on("nvme");
    let aside = bound.scratch.path().join("aside");
    let later = bound.scratch.path().join("later");
    let other = bound.other_at(&aside);
    let held = bound.held_at(&later);
    std::fs::create_dir_all(&held).unwrap();
    (bound.mappings.swapped(THIRD_SERIAL, OTHER_BDF)).write(&held);
    let third = std::fs::read(mappings_path(&held)).unwrap();
    let (staged, target) = (mappings_path(&aside), mappings_path(&bound.state));
    let mut pending = true;
    let observe = move |step: RecordStep| {
        if step == RecordStep::Unlink && std::mem::replace(&mut pending, false) {
            std::fs::rename(&staged, &target).unwrap();
        }
    };
    let (from, to) = (mappings_path(&later), mappings_path(&bound.state));
    let takes = move |reached| {
        if reached == Handing::Moved {
            std::fs::rename(&from, &to).unwrap();
        }
    };
    let binder = bound.binder();
    let release = || freed(|| binder.release(SERIAL, None, AMPLE));
    let (released, reached) = handing(takes, || scripted(Vec::new(), Box::new(observe), release));
    let kept =
        format!("the mappings name holds a later entry, and the entry read stays at {DISCARD}");
    let refused = format!("release: the mappings file: mappings-replaced; {kept}");
    assert_eq!(released, Err(refused), "{reached:?}");
    let both = names(&["bind.lock", DISCARD, "mappings"]);
    assert_eq!(listing(&bound.state), both);
    assert_eq!(std::fs::read(bound.state.join(DISCARD)).unwrap(), other);
    assert_eq!(bound.record(), Some(third));
    assert_eq!(bound.overrides(), overrides(RESTORED, UNRESTORED));
}

#[test]
fn a_file_that_takes_the_discard_name_behind_the_discard_s_read_stands_and_the_release_refuses() {
    let _quiet = spawn_quiet();
    let bound = Bound::on("nvme");
    let moved = bound.state.join(DISCARD);
    let at = moved.clone();
    let takes = move |reached| {
        if reached == Handing::Read {
            std::fs::remove_file(&at).unwrap();
            std::fs::write(&at, b"foreign\n").unwrap();
        }
    };
    let binder = bound.binder();
    let released = handing(takes, || freed(|| binder.release(SERIAL, None, AMPLE)));
    let other =
        format!("release: the mappings file: {DISCARD} holds another entry than the record read");
    assert_eq!(released, Err(other));
    assert_eq!(listing(&bound.state), names(&["bind.lock", DISCARD]));
    assert_eq!(std::fs::read(&moved).unwrap(), b"foreign\n");
    assert_eq!(bound.overrides(), overrides(RESTORED, UNRESTORED));
}

#[test]
fn a_file_that_takes_the_discard_name_behind_a_tenure_s_read_stays_there_and_no_lock_is_given() {
    let _quiet = spawn_quiet();
    let bound = Bound::on("nvme");
    let (named, moved) = (mappings_path(&bound.state), bound.state.join(DISCARD));
    std::fs::rename(&named, &moved).unwrap();
    let at = moved.clone();
    let takes = move |reached| {
        if reached == Handing::Read {
            std::fs::remove_file(&at).unwrap();
            std::fs::write(&at, b"foreign\n").unwrap();
        }
    };
    let refused = handing(takes, || tenured(&bound.state));
    let foreign = format!("another entry took {DISCARD} behind its read");
    assert_eq!(refused, Err(foreign));
    assert_eq!(listing(&bound.state), names(&["bind.lock", DISCARD]));
    assert_eq!(std::fs::read(&moved).unwrap(), b"foreign\n");
    drop(locked(&bound.state));
    assert_eq!(listing(&bound.state), names(&["bind.lock", DISCARD]));
}

#[test]
fn a_replaced_record_s_return_whose_directory_sync_fails_is_refused_with_the_record_at_its_name() {
    if include_str!("binding.rs") == include_str!("binding_start.rs") {
        return;
    }
    let _quiet = spawn_quiet();
    let bound = Bound::on("nvme");
    let aside = bound.scratch.path().join("aside");
    let other = bound.other_at(&aside);
    let (staged, target) = (mappings_path(&aside), mappings_path(&bound.state));
    let mut pending = true;
    let observe = move |step: RecordStep| {
        if step == RecordStep::Unlink && std::mem::replace(&mut pending, false) {
            std::fs::rename(&staged, &target).unwrap();
        }
    };
    let passed = (RecordStep::DirectorySync, Scripted::Pass);
    let unsynced = vec![
        passed,
        passed,
        (RecordStep::DirectorySync, eio_on(&bound.state)),
    ];
    let binder = bound.binder();
    let release = || freed(|| binder.release(SERIAL, None, AMPLE));
    let (released, reached) = scripted(unsynced, Box::new(observe), release);
    let kind = io::Error::from_raw_os_error(libc::EIO).kind();
    let back = format!("the return to the mappings name is unconfirmed: {kind:?}");
    let refused = format!("release: the mappings file: mappings-replaced; {back}");
    assert_eq!(released, Err(refused), "{reached:?}");
    assert_eq!(bound.record(), Some(other));
    assert_eq!(listing(&bound.state), names(&["bind.lock", "mappings"]));
}

#[test]
fn a_file_that_is_no_record_put_at_the_mappings_name_behind_the_admission_returns_there_unread() {
    let _quiet = spawn_quiet();
    let bound = Bound::on("nvme");
    let target = mappings_path(&bound.state);
    let staged = bound.scratch.path().join("staged");
    std::fs::write(&staged, b"no record\n").unwrap();
    let mut pending = true;
    let (from, to) = (staged.clone(), target.clone());
    let observe = move |step: RecordStep| {
        if step == RecordStep::Unlink && std::mem::replace(&mut pending, false) {
            std::fs::rename(&from, &to).unwrap();
        }
    };
    let binder = bound.binder();
    let release = || freed(|| binder.release(SERIAL, None, AMPLE));
    let (released, reached) = scripted(Vec::new(), Box::new(observe), release);
    let unread = released.unwrap_err();
    let named = "release: the mappings file: unread, ";
    assert!(unread.starts_with(named), "{unread}: {reached:?}");
    assert_eq!(listing(&bound.state), names(&["bind.lock", "mappings"]));
    assert_eq!(std::fs::read(&target).unwrap(), b"no record\n");
}

fn tenured(state: &std::path::Path) -> Result<(), String> {
    freed(|| {
        let taken = OwnerLock::acquire(state).map(drop);
        taken.map_err(|error| match error.kind() {
            io::ErrorKind::WouldBlock => "the owner lock".to_owned(),
            _ => error.to_string(),
        })
    })
}

#[test]
fn a_record_that_takes_the_mappings_name_behind_a_return_s_rename_stays_there_and_is_refused() {
    let _quiet = spawn_quiet();
    let replaced = format!("another entry took the mappings name behind the return from {DISCARD}");
    let third_over = |bound: &Bound| {
        let later = bound.scratch.path().join("later");
        let held = bound.held_at(&later);
        std::fs::create_dir_all(&held).unwrap();
        (bound.mappings.swapped(THIRD_SERIAL, OTHER_BDF)).write(&held);
        let third = std::fs::read(mappings_path(&held)).unwrap();
        let (from, to) = (mappings_path(&later), mappings_path(&bound.state));
        let takes = move |reached| {
            if reached == Handing::Returned {
                std::fs::rename(&from, &to).unwrap();
            }
        };
        (third, takes)
    };
    let bound = Bound::on("nvme");
    let (third, takes) = third_over(&bound);
    std::fs::rename(mappings_path(&bound.state), bound.state.join(DISCARD)).unwrap();
    let refused = handing(takes, || tenured(&bound.state));
    assert_eq!(refused, Err(replaced.clone()));
    assert_eq!(listing(&bound.state), names(&["bind.lock", "mappings"]));
    assert_eq!(bound.record(), Some(third));

    let bound = Bound::on("nvme");
    let (third, takes) = third_over(&bound);
    let aside = bound.scratch.path().join("aside");
    bound.other_at(&aside);
    let (staged, target) = (mappings_path(&aside), mappings_path(&bound.state));
    let mut pending = true;
    let observe = move |step: RecordStep| {
        if step == RecordStep::Unlink && std::mem::replace(&mut pending, false) {
            std::fs::rename(&staged, &target).unwrap();
        }
    };
    let binder = bound.binder();
    let release = || freed(|| binder.release(SERIAL, None, AMPLE));
    let (released, reached) = handing(takes, || scripted(Vec::new(), Box::new(observe), release));
    let refused =
        format!("release: the mappings file: mappings-replaced; {replaced} and stands there");
    assert_eq!(released, Err(refused), "{reached:?}");
    assert_eq!(listing(&bound.state), names(&["bind.lock", "mappings"]));
    assert_eq!(bound.record(), Some(third));
}

#[test]
fn a_link_put_at_the_mappings_name_behind_the_admission_returns_there_only_while_the_discard_name_holds_it()
 {
    let _quiet = spawn_quiet();
    for swapped in [false, true] {
        let bound = Bound::on("nvme");
        let (target, moved) = (mappings_path(&bound.state), bound.state.join(DISCARD));
        let aside = bound.scratch.path().join("aside");
        bound.other_at(&aside);
        let staged = bound.scratch.path().join("staged");
        symlink(mappings_path(&aside), &staged).unwrap();
        let mut pending = true;
        let (from, to) = (staged.clone(), target.clone());
        let observe = move |step: RecordStep| {
            if step == RecordStep::Unlink && std::mem::replace(&mut pending, false) {
                std::fs::rename(&from, &to).unwrap();
            }
        };
        let at = moved.clone();
        let takes = move |reached| {
            if swapped && reached == Handing::Read {
                std::fs::remove_file(&at).unwrap();
                std::fs::write(&at, b"foreign\n").unwrap();
            }
        };
        let binder = bound.binder();
        let release = || freed(|| binder.release(SERIAL, None, AMPLE));
        let (released, reached) =
            handing(takes, || scripted(Vec::new(), Box::new(observe), release));
        let refused = released.unwrap_err();
        let unread = "release: the mappings file: unread, ";
        assert!(refused.starts_with(unread), "{refused}: {reached:?}");
        let stands = format!("; another entry took {DISCARD} behind the read and stands there");
        assert_eq!(refused.ends_with(&stands), swapped, "{refused}");
        if swapped {
            assert_eq!(listing(&bound.state), names(&["bind.lock", DISCARD]));
            assert_eq!(std::fs::read(&moved).unwrap(), b"foreign\n");
        } else {
            assert_eq!(listing(&bound.state), names(&["bind.lock", "mappings"]));
            assert!(std::fs::symlink_metadata(&target).unwrap().is_symlink());
        }
    }
}

#[test]
fn a_parked_record_that_the_binder_s_reader_refuses_stays_at_the_discard_name_through_a_tenure() {
    use std::os::unix::fs::MetadataExt;
    if include_str!("binding.rs") == include_str!("binding_start.rs") {
        return;
    }
    let _quiet = spawn_quiet();
    let bound = Bound::on("nvme");
    let (named, moved) = (mappings_path(&bound.state), bound.state.join(DISCARD));
    bound.mappings.with_eni().write(&bound.held());
    let text = std::fs::read_to_string(&named).unwrap();
    let group = |line| match str::starts_with(line, "eni.mac=") {
        true => "eni.mac=01:00:5e:90:10:01",
        false => line,
    };
    let group: Vec<&str> = text.lines().map(group).collect();
    std::fs::write(&named, format!("{}\n", group.join("\n"))).unwrap();
    let lock = locked(&bound.state);
    let strict = held(&lock, bound.mappings.pair()).unwrap_err();
    assert!(strict.contains("eni.mac"), "{strict}");
    drop(lock);
    let structural = super::binding::stop_serial(&bound.state);
    let eni = Err("the mappings file records an ENI".to_owned());
    assert_eq!(structural, eni);
    std::fs::rename(&named, &moved).unwrap();
    let identity = || {
        let meta = std::fs::symlink_metadata(&moved).unwrap();
        ((meta.dev(), meta.ino()), std::fs::read(&moved).unwrap())
    };
    let stood = identity();
    assert_eq!(tenured(&bound.state), Ok(()));
    assert_eq!(listing(&bound.state), names(&["bind.lock", DISCARD]));
    assert_eq!(identity(), stood);
}

#[test]
fn an_entry_at_the_discard_name_that_is_no_regular_file_stays_there_through_a_tenure() {
    use std::os::unix::fs::MetadataExt;
    let _quiet = spawn_quiet();
    for kind in ["a link to a record", "a directory", "a fifo"] {
        let bound = Bound::on("nvme");
        let (named, moved) = (mappings_path(&bound.state), bound.state.join(DISCARD));
        let aside = bound.scratch.path().join("aside");
        std::fs::create_dir(&aside).unwrap();
        std::fs::rename(&named, mappings_path(&aside)).unwrap();
        match kind {
            "a link to a record" => symlink(mappings_path(&aside), &moved).unwrap(),
            "a directory" => std::fs::create_dir(&moved).unwrap(),
            _ => fifo(&moved),
        }
        let identity = || {
            let meta = std::fs::symlink_metadata(&moved).unwrap();
            (meta.dev(), meta.ino(), meta.mode())
        };
        let stood = identity();
        assert_eq!(tenured(&bound.state), Ok(()), "{kind}");
        let parked = names(&["bind.lock", DISCARD]);
        assert_eq!(listing(&bound.state), parked, "{kind}");
        assert_eq!(identity(), stood, "{kind}");
        let lock = locked(&bound.state);
        let refused = format!("the mappings file: no file, and {HELD_DISCARD}");
        assert_eq!(held(&lock, bound.mappings.pair()), Err(refused), "{kind}");
    }
}

#[test]
fn a_parked_record_past_the_record_bound_stays_at_the_discard_name_and_one_inside_it_returns() {
    let _quiet = spawn_quiet();
    for (pad, returns) in [(1usize << 19, true), (4usize << 20, false)] {
        let bound = Bound::on("nvme");
        let (named, moved) = (mappings_path(&bound.state), bound.state.join(DISCARD));
        let text = std::fs::read_to_string(&named).unwrap();
        let long = |line: &str| match line.starts_with("wc.kernel=") {
            true => format!("{line}{}", "k".repeat(pad)),
            false => line.to_owned(),
        };
        let lines: Vec<String> = text.lines().map(long).collect();
        std::fs::remove_file(&named).unwrap();
        std::fs::write(&moved, format!("{}\n", lines.join("\n"))).unwrap();
        assert_eq!(tenured(&bound.state), Ok(()), "{pad}");
        let stands = if returns { "mappings" } else { DISCARD };
        let left = names(&["bind.lock", stands]);
        assert_eq!(listing(&bound.state), left, "{pad}");
    }
}

#[test]
fn a_file_put_at_the_discard_name_at_the_discard_s_own_unlink_is_removed_and_the_release_passes() {
    let _quiet = spawn_quiet();
    let bound = Bound::on("nvme");
    let admitted = bound.record();
    let (moved, kept) = (bound.state.join(DISCARD), bound.scratch.path().join("kept"));
    let (at, aside) = (moved.clone(), kept.clone());
    let mut unlinks = 0;
    let observe = move |step: RecordStep| {
        unlinks += usize::from(step == RecordStep::Unlink);
        if step == RecordStep::Unlink && unlinks == 2 {
            std::fs::rename(&at, &aside).unwrap();
            std::fs::write(&at, b"foreign\n").unwrap();
        }
    };
    let binder = bound.binder();
    let release = || freed(|| binder.release(SERIAL, None, AMPLE));
    let (released, reached) = scripted(Vec::new(), Box::new(observe), release);
    assert_eq!(released.as_ref(), Ok(&bound.recorded), "{reached:?}");
    assert_eq!(listing(&bound.state), names(&["bind.lock"]));
    assert_eq!(std::fs::read(&kept).ok(), admitted);
}

#[test]
fn a_reader_without_the_owner_lock_reads_a_record_that_one_rename_moves_between_its_two_names() {
    let bound = Bound::on("nvme");
    let state = bound.state.as_path();
    let (named, moved) = (mappings_path(state), state.join(DISCARD));
    let record = bound.record();
    for (from, to) in [(&named, &moved), (&moved, &named)] {
        let calls = std::cell::Cell::new(0);
        let read = |path: &std::path::Path| {
            if calls.replace(calls.get() + 1) == 0 {
                std::fs::rename(from, to).unwrap();
            }
            match std::fs::read(path) {
                Ok(bytes) => Ok(Some(bytes)),
                Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
                Err(error) => Err(error.to_string()),
            }
        };
        let found = super::binding::unlocked(state, read);
        assert_eq!(found, Ok(record.clone()), "to {}", to.display());
        assert!(calls.get() >= 1);
    }
}

#[test]
fn a_reader_without_the_owner_lock_gives_a_record_of_the_other_format_one_answer_at_either_name() {
    use super::binding::{exercise_serial, recorded_serial, stop_serial};
    let bound = Bound::on("nvme");
    let state = bound.state.as_path();
    let (named, moved) = (mappings_path(state), state.join(DISCARD));
    let reads = || {
        [
            stop_serial(state),
            recorded_serial(state),
            exercise_serial(state),
        ]
    };
    let other = bound.mappings.swapped(OTHER_SERIAL, OTHER_BDF);
    for (record, serial) in [(&bound.mappings, SERIAL), (&other, OTHER_SERIAL)] {
        record.write_in_the_other_format(&bound.held());
        let at_mappings = reads();
        assert_eq!(at_mappings[0], Ok(Some(serial.to_owned())));
        std::fs::rename(&named, &moved).unwrap();
        assert_eq!(reads(), at_mappings, "{serial} at the discard name");
        std::fs::remove_file(&moved).unwrap();
    }
}

/// A release that the product refuses, or whose handoff copy is not written, leaves the record, the device and the state directory as they stood and frees the owner lock. A failed unlink of the copy keeps the record behind the restore, and a failed sync behind that unlink removes it, as the product's release does with its own record.
#[test]
fn a_refused_release_leaves_the_record_in_place_the_handoff_removed_and_the_owner_lock_free() {
    let _quiet = spawn_quiet();
    let bound = Bound::on("uio_pci_generic");
    let before = (bound.record(), listing(&bound.state));
    let refused = freed(|| bound.binder().release(SERIAL, None, AMPLE)).unwrap_err();
    assert!(refused.starts_with("release: NotRecorded("), "{refused}");
    assert_eq!((bound.record(), listing(&bound.state)), before);
    assert_eq!(bound.overrides(), overrides(UNRESTORED, UNRESTORED));
    drop(locked(&bound.state));

    let failing = |outcomes: Vec<(RecordStep, Scripted)>| {
        let bound = Bound::on("nvme");
        let binder = bound.binder();
        let release = || freed(|| binder.release(SERIAL, None, AMPLE));
        let (released, _) = scripted(outcomes, Box::new(|_| {}), release);
        drop(locked(&bound.state));
        let left = (bound.record() == before.0, listing(&bound.state));
        (released.unwrap_err(), left, bound.overrides())
    };
    let denied = Scripted::Errno(libc::EACCES);
    let (refused, left, devices) = failing(vec![(RecordStep::Rename, denied)]);
    assert_eq!(refused, "release: the handoff directory: PermissionDenied");
    assert_eq!(left, (true, before.1.clone()));
    assert_eq!(devices, overrides(UNRESTORED, UNRESTORED));

    let foreign = Bound::on("nvme");
    let kept = foreign.state.join(HANDOFF).join("kept");
    let entered = move |step: RecordStep| {
        if step == RecordStep::Rename {
            std::fs::write(&kept, "").unwrap();
        }
    };
    let binder = foreign.binder();
    let release = || freed(|| binder.release(SERIAL, None, AMPLE));
    let unwritten = vec![(RecordStep::Rename, denied)];
    let (released, _) = scripted(unwritten, Box::new(entered), release);
    let standing =
        "release: the handoff directory: PermissionDenied, and its removal: DirectoryNotEmpty";
    assert_eq!(released, Err(standing.to_owned()));
    assert_eq!(foreign.record(), before.0);
    let left = match include_str!("binding.rs") == include_str!("binding_start.rs") {
        true => names(&["kept", "mappings.tmp"]),
        false => names(&["kept"]),
    };
    assert_eq!(listing(&foreign.state.join(HANDOFF)), left);
    assert_eq!(foreign.overrides(), overrides(UNRESTORED, UNRESTORED));

    let (refused, left, devices) = failing(vec![(RecordStep::Unlink, denied)]);
    assert!(
        refused.starts_with("release: mappings failed: "),
        "{refused}"
    );
    assert_eq!(left, (true, before.1.clone()));
    assert_eq!(devices, overrides(RESTORED, UNRESTORED));

    let sync = RecordStep::DirectorySync;
    let unsynced = vec![(sync, Scripted::Pass), (sync, Scripted::Errno(libc::EIO))];
    let (refused, left, devices) = failing(unsynced);
    assert!(
        refused.starts_with("release: mappings failed: "),
        "{refused}"
    );
    assert_eq!(left, (false, names(&["bind.lock"])));
    assert_eq!(devices, overrides(RESTORED, UNRESTORED));
}

/// A run cut inside the product's release leaves the handoff directory beside the standing record and frees the owner lock. The next release removes that directory with whatever copy it holds and releases the record it admits itself. A handoff name that holds another entry, or that is no directory, refuses the release with every file in place. An entry that enters the directory during the product's release stays, and the release names the directory behind the restore and the record's removal.
#[test]
fn a_handoff_directory_of_a_cut_run_is_removed_by_the_next_release_and_a_foreign_one_refuses_it() {
    let _quiet = spawn_quiet();
    let bound = Bound::on("nvme");
    let handoff = bound.state.join(HANDOFF);
    let admitted = bound.record();
    let binder = bound.binder();
    let cut = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let at_the_unlink = |step| assert!(step != RecordStep::Unlink, "the run is cut");
        let release = || freed(|| binder.release(SERIAL, None, AMPLE));
        scripted(Vec::new(), Box::new(at_the_unlink), release)
    }));
    assert!(cut.is_err());
    SCRIPT.with(|slot| slot.borrow_mut().take());
    drop(locked(&bound.state));
    assert_eq!(listing(&handoff), names(&["bind.lock", "mappings"]));
    assert_eq!(std::fs::read(mappings_path(&handoff)).ok(), admitted);
    assert_eq!(bound.record(), admitted);
    assert_eq!(bound.overrides(), overrides(RESTORED, UNRESTORED));

    std::fs::write(&bound.restored, UNRESTORED).unwrap();
    bound.other_at(&handoff);
    written(handoff.join("mappings.tmp"), "");
    let released = freed(|| binder.release(SERIAL, None, AMPLE));
    assert_eq!(released.as_ref(), Ok(&bound.recorded));
    assert_eq!(listing(&bound.state), names(&["bind.lock"]));
    assert_eq!(bound.overrides(), overrides(RESTORED, UNRESTORED));

    let bound = Bound::on("nvme");
    let (handoff, binder) = (bound.state.join(HANDOFF), bound.binder());
    std::fs::create_dir(&handoff).unwrap();
    let mode = |mode| std::fs::set_permissions(&handoff, PermissionsExt::from_mode(mode)).unwrap();
    mode(0o700);
    let foreign = bound.other_at(&handoff);
    let others = ["bind.lock", "kept", "mappings.tmp"];
    for name in others {
        written(handoff.join(name), name);
    }
    let before = (bound.record(), listing(&bound.state));
    let stands = |refusal: &str, entries: &[&str]| {
        let refused = freed(|| binder.release(SERIAL, None, AMPLE));
        assert_eq!(
            refused,
            Err(format!("release: the handoff directory: {refusal}"))
        );
        assert_eq!((bound.record(), listing(&bound.state)), before);
        assert_eq!(listing(&handoff), names(entries), "{refusal}");
        assert_eq!(std::fs::read(mappings_path(&handoff)).unwrap(), foreign);
        let lock = std::fs::read(handoff.join("bind.lock")).unwrap();
        assert_eq!(lock, b"bind.lock", "{refusal}");
        assert_eq!(bound.overrides(), overrides(UNRESTORED, UNRESTORED));
        drop(locked(&bound.state));
    };
    let all = ["bind.lock", "kept", "mappings", "mappings.tmp"];
    stands("DirectoryNotEmpty", &all);
    std::fs::remove_file(handoff.join("kept")).unwrap();
    std::fs::remove_file(handoff.join("mappings.tmp")).unwrap();
    std::fs::create_dir(handoff.join("mappings.tmp")).unwrap();
    let own = ["bind.lock", "mappings", "mappings.tmp"];
    stands("IsADirectory", &own);
    std::fs::remove_dir(handoff.join("mappings.tmp")).unwrap();
    written(handoff.join("mappings.tmp"), "");
    mode(0o750);
    stands("PermissionDenied", &own);
    mode(0o700);
    let state = std::fs::File::open(&bound.state).unwrap();
    let held = handoff_opened(&state).unwrap().expect("the handoff stands");
    let cleared = |mounted: Result<bool, io::ErrorKind>| {
        let mounted = |_: &std::fs::File| mounted.map_err(io::Error::from);
        let kind = handoff_cleared_with(&state, &held, &mounted).map_err(|error| error.kind());
        assert_eq!(listing(&handoff), names(&own), "{kind:?}");
        kind
    };
    assert_eq!(cleared(Ok(true)), Err(io::ErrorKind::ResourceBusy));
    let unread = io::ErrorKind::Unsupported;
    assert_eq!(cleared(Err(unread)), Err(unread));
    let unmounted = handoff_cleared_with(&state, &held, &|_| Ok(false));
    assert!(unmounted.is_ok() && !handoff.exists(), "{unmounted:?}");
    drop((held, state));

    let aside = bound.scratch.path().join("aside");
    let other = bound.other_at(&aside);
    symlink(&aside, &handoff).unwrap();
    let refused = freed(|| binder.release(SERIAL, None, AMPLE));
    let linked = "release: the handoff directory: NotADirectory".to_owned();
    assert_eq!(refused, Err(linked));
    assert!(std::fs::symlink_metadata(&handoff).unwrap().is_symlink());
    assert_eq!(std::fs::read(mappings_path(&aside)).unwrap(), other);
    assert_eq!((bound.record(), listing(&bound.state)), before);
    assert_eq!(bound.overrides(), overrides(UNRESTORED, UNRESTORED));
    drop(locked(&bound.state));

    std::fs::remove_file(&handoff).unwrap();
    let kept = handoff.join("kept");
    let entered = move |step: RecordStep| {
        if step == RecordStep::Unlink && !kept.exists() {
            std::fs::write(&kept, "").unwrap();
        }
    };
    let release = || freed(|| binder.release(SERIAL, None, AMPLE));
    let (released, _) = scripted(Vec::new(), Box::new(entered), release);
    let standing =
        "release: the handoff directory behind the product's release: DirectoryNotEmpty".to_owned();
    assert_eq!(released, Err(standing));
    assert_eq!(bound.record(), None);
    assert_eq!(listing(&handoff), names(&["bind.lock", "kept"]));
    assert_eq!(bound.overrides(), overrides(RESTORED, UNRESTORED));
    drop(locked(&bound.state));
}

fn handing<T>(hook: impl FnMut(Handing) + 'static, act: impl FnOnce() -> T) -> T {
    HANDING.set(Some(Box::new(hook)));
    let value = act();
    HANDING.set(None);
    value
}

#[test]
fn a_handoff_swapped_between_its_create_and_the_write_keeps_the_release_in_the_created_directory() {
    let _quiet = spawn_quiet();
    let swapped_at = |point: Handing| {
        let bound = Bound::on("nvme");
        let (handoff, binder) = (bound.state.join(HANDOFF), bound.binder());
        let (aside, created) = (
            bound.scratch.path().join("aside"),
            bound.scratch.path().join("created"),
        );
        let other = bound.other_at(&aside);
        let (name, target, moved) = (handoff.clone(), aside.clone(), created.clone());
        let swap = move |reached: Handing| {
            if reached == point && !moved.exists() {
                std::fs::rename(&name, &moved).unwrap();
                symlink(&target, &name).unwrap();
            }
        };
        let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let (noted, copy, linked) = (seen.clone(), mappings_path(&created), aside.clone());
        let observe = move |step: RecordStep| {
            let held = std::fs::read(&copy).ok();
            noted.borrow_mut().push((step, held, listing(&linked)));
        };
        let release = || freed(|| binder.release(SERIAL, None, AMPLE));
        let (released, _) = handing(swap, || scripted(Vec::new(), Box::new(observe), release));
        assert!(std::fs::symlink_metadata(&handoff).unwrap().is_symlink());
        assert_eq!(std::fs::read(mappings_path(&aside)).unwrap(), other);
        assert_eq!(listing(&aside), names(&["mappings"]), "{point:?}");
        assert_eq!(listing(&created), names(&[]), "{point:?}");
        drop(locked(&bound.state));
        (bound, released, seen.take())
    };

    let (bound, released, seen) = swapped_at(Handing::Held);
    let left = "release: the handoff directory behind the product's release: AlreadyExists";
    assert_eq!(released, Err(left.to_owned()));
    assert!(!seen.is_empty());
    let untouched = |seen: &(_, _, Vec<std::ffi::OsString>)| seen.2 == names(&["mappings"]);
    assert!(seen.iter().all(untouched), "{seen:?}");
    let unlinks = (seen.iter()).filter(|seen| seen.0 == RecordStep::Unlink);
    let copies: Vec<bool> = unlinks.map(|seen| seen.1.is_some()).collect();
    assert_eq!(copies, [true, false], "the product's unlink and the cell's");
    assert_eq!(bound.record(), None);
    assert_eq!(listing(&bound.state), names(&["bind.lock", HANDOFF]));
    assert_eq!(bound.overrides(), overrides(RESTORED, UNRESTORED));

    let (bound, released, seen) = swapped_at(Handing::Created);
    let linked = "release: the handoff directory: NotADirectory";
    assert_eq!(released, Err(linked.to_owned()));
    assert_eq!(seen.len(), 0, "a record step ran: {seen:?}");
    assert!(bound.record().is_some());
    let stands = names(&["bind.lock", HANDOFF, "mappings"]);
    assert_eq!(listing(&bound.state), stands);
    assert_eq!(bound.overrides(), overrides(UNRESTORED, UNRESTORED));
}

#[test]
fn a_directory_that_replaces_the_created_handoff_ahead_of_its_open_is_held_only_while_it_is_empty()
{
    let _quiet = spawn_quiet();
    for with_a_record in [true, false] {
        let bound = Bound::on("nvme");
        let (handoff, binder) = (bound.state.join(HANDOFF), bound.binder());
        let (aside, created) = (
            bound.scratch.path().join("aside"),
            bound.scratch.path().join("created"),
        );
        std::fs::create_dir(&aside).unwrap();
        std::fs::set_permissions(&aside, PermissionsExt::from_mode(0o700)).unwrap();
        let other = with_a_record.then(|| bound.other_at(&aside));
        let (name, replacement, moved) = (handoff.clone(), aside.clone(), created.clone());
        let swap = move |reached: Handing| {
            if reached == Handing::Created && !moved.exists() {
                std::fs::rename(&name, &moved).unwrap();
                std::fs::rename(&replacement, &name).unwrap();
            }
        };
        let release = || freed(|| binder.release(SERIAL, None, AMPLE));
        let (released, reached) = handing(swap, || scripted(Vec::new(), Box::new(|_| {}), release));
        assert_eq!(listing(&created), names(&[]), "{with_a_record}");
        match other {
            Some(other) => {
                let refused = "release: the handoff directory: DirectoryNotEmpty";
                assert_eq!(released, Err(refused.to_owned()));
                assert_eq!(reached, Vec::new(), "a record step ran");
                assert_eq!(std::fs::read(mappings_path(&handoff)).unwrap(), other);
                assert_eq!(listing(&handoff), names(&["mappings"]));
                assert!(bound.record().is_some());
                assert_eq!(bound.overrides(), overrides(UNRESTORED, UNRESTORED));
            }
            None => {
                assert_eq!(released.as_ref(), Ok(&bound.recorded));
                assert_eq!(listing(&bound.state), names(&["bind.lock"]));
                assert_eq!(bound.record(), None);
                assert_eq!(bound.overrides(), overrides(RESTORED, UNRESTORED));
            }
        }
        drop(locked(&bound.state));
    }
}

#[test]
fn a_handoff_that_another_user_owns_or_that_others_can_write_is_refused_ahead_of_any_write() {
    use std::os::unix::fs::MetadataExt;
    let _quiet = spawn_quiet();
    for shared in [0o770, 0o720, 0o702, 0o777, 0o750, 0o500] {
        let bound = Bound::on("nvme");
        let (handoff, binder) = (bound.state.join(HANDOFF), bound.binder());
        let before = bound.record();
        let name = handoff.clone();
        let widen = move |reached: Handing| {
            if reached == Handing::Created {
                let mode = PermissionsExt::from_mode(shared);
                std::fs::set_permissions(&name, mode).unwrap();
            }
        };
        let release = || freed(|| binder.release(SERIAL, None, AMPLE));
        let (released, reached) =
            handing(widen, || scripted(Vec::new(), Box::new(|_| {}), release));
        let refused = "release: the handoff directory: PermissionDenied";
        assert_eq!(released, Err(refused.to_owned()), "{shared:o}");
        assert_eq!(reached, Vec::new(), "{shared:o}: a record step ran");
        assert_eq!(listing(&handoff), names(&[]), "{shared:o}");
        assert!(before.is_some() && bound.record() == before, "{shared:o}");
        assert_eq!(bound.overrides(), overrides(UNRESTORED, UNRESTORED));
        drop(locked(&bound.state));
    }

    let scratch = Scratch::new();
    let made = scratch.path().join("made");
    std::fs::create_dir(&made).unwrap();
    let mode = |mode| std::fs::set_permissions(&made, PermissionsExt::from_mode(mode)).unwrap();
    let meta = || std::fs::metadata(&made).unwrap();
    mode(0o700);
    let user = meta().uid();
    assert!(private_to(&meta(), user));
    match user {
        0 => eprintln!("skipped: the row of another owner: root owns the case's directory"),
        user => {
            let other = if user == 1 { 2 } else { 1 };
            assert!(!private_to(&meta(), other), "another owner");
        }
    }
    for (bits, private) in [(0o755, true), (0o500, true), (0o720, false), (0o702, false)] {
        mode(bits);
        assert_eq!(private_to(&meta(), user), private, "{bits:o}");
    }
}

#[test]
fn the_cleanup_leaves_an_entry_that_took_the_handoff_s_name_and_empties_the_held_directory() {
    let _quiet = spawn_quiet();
    for planted in ["a handoff", "empty", "a link", "nothing"] {
        let bound = Bound::on("nvme");
        let (handoff, binder) = (bound.state.join(HANDOFF), bound.binder());
        let (aside, created) = (
            bound.scratch.path().join("aside"),
            bound.scratch.path().join("created"),
        );
        let other = bound.other_at(&aside);
        written(aside.join("bind.lock"), "kept");
        std::fs::create_dir(bound.scratch.path().join("empty")).unwrap();
        let empty = bound.scratch.path().join("empty");
        let (name, moved, full, bare) = (handoff.clone(), created.clone(), aside.clone(), empty);
        let mut unlinks = 0;
        let swap = move |step: RecordStep| {
            unlinks += usize::from(step == RecordStep::Unlink);
            if unlinks != 2 || moved.exists() {
                return;
            }
            std::fs::rename(&name, &moved).unwrap();
            match planted {
                "a handoff" => std::fs::rename(&full, &name).unwrap(),
                "empty" => std::fs::rename(&bare, &name).unwrap(),
                "a link" => symlink(&full, &name).unwrap(),
                _ => {}
            }
        };
        let release = || freed(|| binder.release(SERIAL, None, AMPLE));
        let (released, _) = scripted(Vec::new(), Box::new(swap), release);
        let kind = match planted {
            "nothing" => "NotFound",
            _ => "AlreadyExists",
        };
        let left = format!("release: the handoff directory behind the product's release: {kind}");
        assert_eq!(released, Err(left), "{planted}");
        assert_eq!(listing(&created), names(&[]), "{planted}");
        assert_eq!(bound.record(), None, "{planted}");
        assert_eq!(bound.overrides(), overrides(RESTORED, UNRESTORED));
        let kept = names(&["bind.lock", "mappings"]);
        match planted {
            "a handoff" => {
                assert_eq!(listing(&handoff), kept, "{planted}");
                assert_eq!(std::fs::read(mappings_path(&handoff)).unwrap(), other);
                assert_eq!(std::fs::read(handoff.join("bind.lock")).unwrap(), b"kept");
            }
            "empty" => {
                assert!(std::fs::symlink_metadata(&handoff).unwrap().is_dir());
                assert_eq!(listing(&handoff), names(&[]), "{planted}");
            }
            "a link" => {
                assert!(std::fs::symlink_metadata(&handoff).unwrap().is_symlink());
                assert_eq!(listing(&aside), kept, "{planted}");
                assert_eq!(std::fs::read(mappings_path(&aside)).unwrap(), other);
            }
            _ => assert!(std::fs::symlink_metadata(&handoff).is_err(), "{planted}"),
        }
        drop(locked(&bound.state));
    }
}

const UNSHARE: [&str; 3] = ["--user", "--map-root-user", "--mount"];
const LENT: &str = "KESTRIKE_CELL_CASE_NAMESPACE_ROOT";
const LENT_TO: &str = "a handoff on another mount";

const PROBE: std::time::Duration = std::time::Duration::from_secs(60);

/// `unexecutable` retries with `MFD_CLOEXEC` alone on `EINVAL` for compatibility with kernels that reject `MFD_NOEXEC_SEAL`.
fn unexecutable(
    mut create: impl FnMut(libc::c_uint) -> io::Result<std::fs::File>,
) -> io::Result<std::fs::File> {
    match create(libc::MFD_CLOEXEC | libc::MFD_NOEXEC_SEAL) {
        Err(error) if error.raw_os_error() == Some(libc::EINVAL) => create(libc::MFD_CLOEXEC),
        created => created,
    }
}

/// `namespaced` returns `Err` with a skip reason if `probe` exits with status 1 or fails to start with `NotFound` or `PermissionDenied`.
///
/// # Panics
///
/// `namespaced` panics if `probe` is still running at `limit`, ends with any other unsuccessful status, or fails to start with any other error.
fn namespaced(mut probe: std::process::Command, limit: std::time::Duration) -> Result<(), String> {
    use super::units::Ran;
    use std::os::unix::fs::FileExt;
    let erred = unexecutable(super::tools::anonymous).unwrap();
    probe.stderr(erred.try_clone().unwrap());
    let said = || {
        let mut bytes = [0u8; 4096];
        match erred.read_at(&mut bytes, 0) {
            Ok(read) => String::from_utf8_lossy(&bytes[..read]).trim().to_owned(),
            Err(error) => format!("its error stream is unread: {:?}", error.kind()),
        }
    };
    let absent = |why: &str| {
        [": NotFound", ": PermissionDenied"]
            .iter()
            .any(|kind| why.ends_with(kind))
    };
    match super::units_tests::ran_within("the unshare probe", probe, false, limit) {
        Ok((status, _)) if status.success() => Ok(()),
        Ok((status, _)) if status.code() == Some(1) => {
            Err(format!("unshare refuses its namespaces: {}", said()))
        }
        Ok((status, _)) => panic!("the unshare probe: {status}: {}", said()),
        Err(Ran::Unstarted(why)) if absent(&why) => Err(format!("unshare does not start: {why}")),
        Err(ran) => panic!("{}", String::from(ran)),
    }
}

/// `unshare` starts a child for case `id` in its own user and mount namespaces. The child runs `body`. If the `unshare` probe fails or `body` returns `Err(premise)`, the parent prints `skipped: <what>: <premise>` to stderr and the test passes. For the caller whose `what` is `LENT_TO`, and for no other, the parent makes a root of its own and lends its path to the child under `LENT`, since the crate's rule admits no scratch base inside the user namespace; it keeps the root until `in_namespaces` returns or panics, behind the return of `finish` where the child was started.
/// Once the probe has passed, the parent of that caller makes the root through `Scratch::new`, which in the head's tree panics with the selection's refusal where the selection refuses. The parent of any other caller makes no root, runs no selection and adds no `LENT` to its child's environment.
pub(super) fn in_namespaces(id: &str, what: &str, body: impl FnOnce() -> Result<(), String>) {
    use crate::exact_child::{Outcome, entered, is_child, report};
    let caller = std::thread::current();
    assert_eq!(
        caller.name(),
        Some(id),
        "the test on this thread declares another ID"
    );
    let passed = format!("passed {id}");
    if is_child(id) {
        report(&entered(id));
        match body() {
            Ok(()) => report(&passed),
            Err(premise) => report(&format!("skipped {premise}")),
        }
        return;
    }
    assert_eq!(super::tools::children_awaited(), Ok(()));
    let skipped = |premise: &str| eprintln!("skipped: {what}: {premise}");
    let mut probe = std::process::Command::new("unshare");
    probe.args(UNSHARE).arg("true");
    if let Err(premise) = namespaced(probe, PROBE) {
        return skipped(&premise);
    }
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    let lent = (what == LENT_TO).then(Scratch::new);
    let env = lent.as_ref().map(|lent| (LENT, lent.path().as_os_str()));
    let env = super::tools_tests::child_env(env.as_slice());
    let child =
        crate::exact_child::ExactChild::spawn_under("unshare", &UNSHARE, id, env.as_slice());
    let child = child.unwrap_or_else(|error| panic!("spawn {id} under unshare: {error}"));
    let outcome = child.finish(deadline);
    match &outcome {
        Outcome::Completed { reports } if reports.contains(&passed) => {}
        Outcome::Completed { reports } => {
            let premise = reports
                .iter()
                .find_map(|line| line.strip_prefix("skipped "));
            skipped(premise.unwrap_or_else(|| panic!("{id} in a namespace child: {outcome:?}")));
        }
        _ => panic!("{id} in a namespace child: {outcome:?}"),
    }
}

#[test]
fn the_namespace_helper_refuses_an_id_its_calling_thread_does_not_carry() {
    const NAME: &str = concat!(
        "storage::device::spdk::hardware_tests::cell::binding_tests::",
        "the_namespace_helper_refuses_an_id_its_calling_thread_does_not_carry",
    );
    let unentered = || -> Result<(), String> { panic!("the body runs in a child of the case") };
    let misnamed = std::thread::Builder::new().name("another-case".to_owned());
    let ended = std::thread::scope(|scope| {
        let call = || in_namespaces(NAME, "a misnamed caller", unentered);
        misnamed.spawn_scoped(scope, call).unwrap().join()
    });
    let refused = ended.map_err(|panic| panic.downcast::<String>().ok().map(|text| *text));
    let refused = refused.err().flatten().unwrap_or_default();
    let another = "the test on this thread declares another ID";
    assert!(refused.contains(another), "the helper's end: {refused:?}");
}

#[test]
fn the_namespace_probe_ends_at_its_limit_and_skips_for_a_refusal_or_an_absent_program_alone() {
    use std::process::Command;
    use std::time::Duration;
    const NAME: &str = concat!(
        "storage::device::spdk::hardware_tests::cell::binding_tests::",
        "the_namespace_probe_ends_at_its_limit_and_skips_for_a_refusal_or_an_absent_program_alone",
    );
    const ROOTLESS: &str = "KESTRIKE_CELL_CASE_PROBE_ROOTLESS";
    const ABSENT: &str = "/kestrike-cell-case/absent";
    assert_eq!(super::tools::children_awaited(), Ok(()));
    let ended = |probe: Command, limit: Duration| {
        let limited = std::panic::AssertUnwindSafe(|| namespaced(probe, limit));
        let ended = std::panic::catch_unwind(limited);
        ended.map_err(|panic| panic.downcast::<String>().ok().map(|text| *text))
    };
    let shell = |script: &str| {
        let mut shell = Command::new("sh");
        shell.args(["-c", script]);
        shell
    };
    let mut stalled = Command::new("sleep");
    stalled.arg("30");
    let unfinished = Err(Some(
        "the unshare probe: unfinished at the limit".to_owned(),
    ));
    let limit = Duration::from_secs(1);
    let started = std::rc::Rc::new(std::cell::Cell::new(None));
    let hooked = started.clone();
    let hook = move || hooked.set(Some(std::time::Instant::now()));
    super::units::SPAWN_GUARDED.set(Some(Box::new(hook)));
    let limited = ended(stalled, limit);
    let ran = started.get().map(|started| started.elapsed());
    assert_eq!(limited, unfinished, "a probe that outlasts its limit");
    assert!(
        ran.is_some_and(|ran| ran < Duration::from_secs(10)),
        "the limited probe's time behind its start hook, with a sleeper of 30 s: {ran:?}"
    );
    let signalled = ended(shell("kill -9 $$"), PROBE);
    let killed = Err(Some("the unshare probe: signal: 9 (SIGKILL): ".to_owned()));
    assert_eq!(signalled, killed, "a probe that a signal ends");
    let other = ended(shell("echo unknown >&2; exit 2"), PROBE);
    let second = Err(Some(
        "the unshare probe: exit status: 2: unknown".to_owned(),
    ));
    assert_eq!(other, second, "a probe that exits 2");
    let refusing = shell("echo no namespace >&2; exit 1");
    let refused = Err("unshare refuses its namespaces: no namespace".to_owned());
    assert_eq!(namespaced(refusing, PROBE), refused, "a probe that exits 1");
    let absent = Command::new("/kestrike-cell-case/absent/unshare");
    let unstarted = Err("unshare does not start: the unshare probe: NotFound".to_owned());
    assert_eq!(namespaced(absent, PROBE), unstarted, "an absent program");
    let admitted = namespaced(Command::new("true"), PROBE);
    assert_eq!(admitted, Ok(()), "a probe that exits 0");
    if std::env::var_os(ROOTLESS).is_some() {
        let temporary = std::env::var_os("TMPDIR").map(PathBuf::from);
        let found = temporary.as_deref().map(std::fs::symlink_metadata);
        let found = found.map(|found| found.map(drop).map_err(|error| error.kind()));
        assert_eq!(
            (std::env::var_os("HOME"), temporary, found),
            (
                None,
                Some(PathBuf::from(ABSENT)),
                Some(Err(io::ErrorKind::NotFound))
            ),
            "premise: the marked process has no home, and its temporary directory's path names no entry"
        );
        return;
    }
    let scratch = Scratch::new();
    let said = scratch.path().join("stderr");
    let mut rootless = super::tools_tests::launcher(NAME, &said);
    rootless.env(ROOTLESS, "1").env_remove("HOME");
    rootless.env("TMPDIR", ABSENT);
    let limit = super::tools_tests::CHILD_WAIT;
    let ran = super::units_tests::ran_within(NAME, rootless, true, limit);
    let said = super::tools_tests::error_stream(&said);
    let (status, printed) = ran.unwrap_or_else(|ran| panic!("{}\n{said}", String::from(ran)));
    let passed = status.success() && printed.contains("test result: ok. 1 passed; 0 failed");
    assert!(
        passed,
        "the probe's rows with no temporary directory and no home: {status:?}\n{printed}\n{said}"
    );
}

#[test]
fn the_probe_s_error_stream_is_requested_once_more_without_the_seal_flag_behind_einval_alone() {
    const SEALED: libc::c_uint = libc::MFD_CLOEXEC | libc::MFD_NOEXEC_SEAL;
    type Row = (
        Option<i32>,
        &'static [libc::c_uint],
        Result<(), Option<i32>>,
    );
    let rows: [Row; 3] = [
        (None, &[SEALED], Ok(())),
        (Some(libc::EINVAL), &[SEALED, libc::MFD_CLOEXEC], Ok(())),
        (Some(libc::EACCES), &[SEALED], Err(Some(libc::EACCES))),
    ];
    for (refused, asked, made) in rows {
        let mut calls = Vec::new();
        let create = |flags: libc::c_uint| {
            calls.push(flags);
            match refused.filter(|_| calls.len() == 1) {
                Some(code) => Err(io::Error::from_raw_os_error(code)),
                None => std::fs::File::open("/dev/null"),
            }
        };
        let found = unexecutable(create).map(drop);
        let found = found.map_err(|error| error.raw_os_error());
        assert_eq!(
            (found, calls.as_slice()),
            (made, asked),
            "a first request refused with {refused:?}"
        );
    }
}

#[test]
fn a_handoff_on_another_mount_than_the_state_directory_is_refused_ahead_of_any_write() {
    let id = concat!(
        "storage::device::spdk::hardware_tests::cell::binding_tests::",
        "a_handoff_on_another_mount_than_the_state_directory_is_refused_ahead_of_any_write",
    );
    let what = LENT_TO;
    in_namespaces(id, what, a_mounted_handoff_is_refused);
}

fn a_mounted_handoff_is_refused() -> Result<(), String> {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::MetadataExt;
    let _quiet = spawn_quiet();
    let lent = std::env::var_os(LENT).expect("the parent lends its child a root");
    let bound = Bound::under(Scratch::under(std::path::Path::new(&lent)), "nvme");
    let (under, lent) = (bound.scratch.path().parent(), std::path::Path::new(&lent));
    assert_eq!(under, Some(lent), "the fixture stands under the lent root");
    let (handoff, binder) = (bound.state.join(HANDOFF), bound.binder());
    let aside = bound.scratch.path().join("aside");
    std::fs::create_dir(&aside).unwrap();
    std::fs::set_permissions(&aside, PermissionsExt::from_mode(0o700)).unwrap();
    let inode = |path: &PathBuf| std::fs::metadata(path).unwrap().ino();
    let before = bound.record();
    let path = |path: &PathBuf| std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
    let (source, over) = (path(&aside), path(&handoff));
    let bound_over = std::rc::Rc::new(std::cell::Cell::new(None));
    let (done, target) = (bound_over.clone(), over.clone());
    let bind = move |reached: Handing| {
        if reached == Handing::Created {
            let (kind, data) = (std::ptr::null(), std::ptr::null());
            // SAFETY: `source` and `target` are NUL-terminated and outlive the call, and a bind mount accepts null type and data pointers.
            let result =
                unsafe { libc::mount(source.as_ptr(), target.as_ptr(), kind, libc::MS_BIND, data) };
            done.set(Some((result == 0, io::Error::last_os_error().kind())));
        }
    };
    let release = || binder.release(SERIAL, None, AMPLE);
    let (released, reached) = handing(bind, || scripted(Vec::new(), Box::new(|_| {}), release));
    match bound_over.get() {
        Some((true, _)) => {}
        Some((false, io::ErrorKind::PermissionDenied)) => {
            return Err("the namespace refuses a bind mount".to_owned());
        }
        Some((false, kind)) => panic!("the bind mount failed: {kind:?}"),
        None => panic!("the release reached no create: {released:?}"),
    }
    let refused = "release: the handoff directory: ResourceBusy";
    assert_eq!(released, Err(refused.to_owned()));
    assert_eq!(reached, Vec::new(), "a record step ran");
    assert_eq!(
        inode(&handoff),
        inode(&aside),
        "the mount stands at the name"
    );
    // SAFETY: `over` is NUL-terminated and outlives the call.
    let unmounted = unsafe { libc::umount2(over.as_ptr(), libc::MNT_DETACH) };
    assert_eq!(unmounted, 0, "umount: {}", io::Error::last_os_error());
    assert_ne!(inode(&handoff), inode(&aside));
    assert_eq!(listing(&handoff), names(&[]));
    assert_eq!(listing(&aside), names(&[]));
    assert!(before.is_some() && bound.record() == before);
    let stands = names(&["bind.lock", HANDOFF, "mappings"]);
    assert_eq!(listing(&bound.state), stands);
    assert_eq!(bound.overrides(), overrides(UNRESTORED, UNRESTORED));
    drop(locked(&bound.state));
    Ok(())
}

/// Both forms release through one text. The product's release is called once in each file, on the handoff directory, between the admission and the removal of the cell's record, and the owner lock taken ahead of the admission is the one both of those read through.
#[test]
fn the_release_of_either_form_runs_the_product_s_release_on_the_handoff_under_one_lock_tenure() {
    let release = |source| between(source, "    pub(crate) fn release(\n", "\n    }\n}\n");
    let helpers = |source| between(source, "fn admitted_record(\n", "\npub(crate) fn reusable(");
    let (built, start) = (include_str!("binding.rs"), include_str!("binding_start.rs"));
    assert_eq!(release(built), release(start));
    assert_eq!(helpers(built), helpers(start));
    let cleared = |source| between(source, "pub(crate) fn cleared(", "\n}\n");
    assert_eq!(cleared(built), cleared(start));
    assert!(cleared(built).contains("discarded(lock, stale.whole())"));
    assert!(!cleared(built).contains("record_discarded("));
    let discard = |source| between(source, "fn record_discarded(", "\n}\n");
    let held = "Mappings::discard_in(lock.0.directory(), DISCARD.as_ref())";
    let by_path = "Mappings::discard(&lock.0.state_dir().join(DISCARD))";
    assert!(discard(start).contains(by_path));
    assert!(built == start || discard(built).contains(held));
    let order = [
        "let lock = OwnerLock::acquire(&self.state_dir)",
        "self.release_under(lock, serial, whole, left)",
        "pub(crate) fn release_under(\n        &self,\n        lock: OwnerLock,",
        "let state = held_state(&lock);",
        "if !fs::canonicalize(&self.state_dir).is_ok_and(|own| own == lock.0.state_dir()) {",
        "handing(Handing::Checked);",
        "marked(&state, &boot)",
        "admitted_record(&lock, (&instance, &boot), serial, whole)",
        "let live = (self.host.shown(serial))",
        "if live.is_some_and(|live| !live.sits_at(&admitted)) {",
        "discard_vacant(&lock)",
        "let handoff = handed(&lock, &record)",
        "let dir = handoff.anchored();",
        "let copy = bind::mappings_path(&dir);",
        "let restoring = Restoring::of(&self.host, &admitted, left)",
        "self.product_at(dir.clone(), restoring).release(&[])",
        "fs::symlink_metadata(&copy)",
        "discarded(&lock, &record)",
        "handoff_cleared(&handoff)",
    ];
    for source in [built, start] {
        let release = release(source);
        let mut rest = release;
        for step in order {
            let at = rest.find(step).unwrap_or_else(|| panic!("{step}"));
            rest = &rest[at + step.len()..];
        }
        assert_eq!(release.matches("let lock").count(), 1);
        let saved = "the check is the release's one read of the lock's saved path";
        assert_eq!(release.matches("lock.0.state_dir()").count(), 1, "{saved}");
        let named = "the acquire and the check name the release's state paths";
        assert_eq!(release.matches("state_dir").count(), 3, "{named}");
        let fields = "the check is the release's one access to the lock's fields";
        assert_eq!(release.matches("lock.0.").count(), 1, "{fields}");
        let hooked = "the hook at `Checked` is the release's one hook call";
        assert_eq!(release.matches("handing(").count(), 1, "{hooked}");
        assert_eq!(release.matches("drop(").count(), 0);
        assert_eq!(source.matches(".release(&[])").count(), 1);
        assert_eq!(source.matches("bind::Binder {").count(), 1);
        assert_eq!(source.matches("product_at(").count(), 2);
        assert_eq!(source.matches("fn product_at<K: Kernel>(").count(), 1);
        assert_eq!(
            source
                .matches("product_at(self.state_dir.clone(), SysfsKernel)).bind(")
                .count(),
            1
        );
        let helpers = helpers(source);
        let writers = [
            "record_discarded(lock)",
            ".write(&bind::mappings_path(&handoff.anchored()))",
        ];
        for writer in writers {
            assert_eq!(helpers.matches(writer).count(), 1, "{writer}");
        }
        assert_eq!(helpers.matches(".write(").count(), 1);
        let held = [
            ".open(held_state(lock))?;",
            ".create(descriptor_path(&state).join(HANDOFF))?;",
            "let dir = handoff_opened(&state)?.ok_or(io::ErrorKind::NotFound)?;",
            "handoff_admitted(&state, &dir)?;",
            "Ok(Handoff { state, dir })",
        ];
        let mut rest = between(helpers, "fn handoff_held(", "\n}\n");
        for step in held {
            let at = rest.find(step).unwrap_or_else(|| panic!("{step}"));
            rest = &rest[at + step.len()..];
        }
        assert_eq!(helpers.matches("held_state(lock)").count(), 3);
        let unnamed = "the helpers take the state directory from the lock";
        assert_eq!(helpers.matches("state_dir").count(), 0, "{unnamed}");
        let reads = "the helpers read the lock through the admission's record read";
        assert_eq!(helpers.matches("lock.0.mappings()").count(), 1, "{reads}");
        assert_eq!(helpers.matches("lock.0.").count(), 1, "{reads}");
        assert_eq!(helpers.matches(".join(HANDOFF)").count(), 3);
        assert_eq!(
            helpers
                .matches("descriptor_path(state).join(HANDOFF)")
                .count(),
            2
        );
        assert_eq!(
            source
                .matches("nvme.original_driver != KERNEL_DRIVER")
                .count(),
            1
        );
        let discard = [
            "let (named, moved) = (bind::mappings_path(&dir), dir.join(DISCARD));",
            "match state::aside(&named, &moved) {",
            "handing(Handing::Moved);",
            "let read = parked(&moved);",
            "handing(Handing::Read);",
            "Ok((held, Ok(standing))) if standing == *record => match names(&moved, &held) {",
            "Ok(true) => match record_discarded(lock) {",
            "let left = match back(&held, &moved, &named) {",
        ];
        let mut rest = between(helpers, "fn discarded(", "\n}\n");
        for step in discard {
            let at = rest.find(step).unwrap_or_else(|| panic!("{step}"));
            rest = &rest[at + step.len()..];
        }
        assert_eq!(helpers.matches("state::aside(").count(), 2);
        let returns = between(helpers, "fn back(", "\n}\n");
        let checked = [
            "match names(moved, held) {",
            "Ok(false) => return Back::Foreign,",
            "match state::aside(moved, named) {",
            "match names(named, held) {",
            "Ok(false) => return Back::Replaced,",
            "match Mappings::sync_directory_of(named) {",
        ];
        let mut rest = returns;
        for step in checked {
            let at = rest.find(step).unwrap_or_else(|| panic!("{step}"));
            rest = &rest[at + step.len()..];
        }
    }
}

#[test]
fn a_bind_that_moved_the_controller_is_released_by_the_record_it_wrote_and_not_the_stale_one() {
    let _quiet = spawn_quiet();
    let bound = Bound::on("nvme");
    let binder = bound.binder();
    let stale = moved(&bound.recorded, "0000:00:1d.0");
    let admitted = Device {
        serial: SERIAL.to_owned(),
        namespace: "nvme1n1".to_owned(),
        size: stale.capacity(),
        step: Binding::RemoveThenBind,
        resolved: Some(controller_of(&stale, (stale.nsid(), stale.capacity()))),
        bound: Some(stale),
        boot: BOOT.to_owned(),
    };
    let (why, standing) = as_admitted(&admitted, bound.recorded.clone()).unwrap_err();
    assert_eq!(
        standing,
        Standing::Misbound(Box::new(bound.recorded.clone()))
    );
    let before = (bound.record(), listing(&bound.state));

    let label = |released: Result<Recorded, String>| released.map(|_| "released".to_owned());
    let by_stale = handed_back(standing.clone(), |_| {
        label(freed(|| {
            binder.release(SERIAL, admitted.bound.as_ref(), AMPLE)
        }))
    });
    let refusal = "release: the mappings file: mappings-volume";
    assert_eq!(by_stale, Err(refusal.to_owned()));
    assert_eq!(bound.overrides(), overrides(UNRESTORED, UNRESTORED));
    assert_eq!((bound.record(), listing(&bound.state)), before);
    let unjudged = || -> Result<Vec<String>, Unjudged> { panic!("the judge started") };
    let inputs = inputs(&bound.state);
    let end = ended((&inputs, "ebs"), Err(why), by_stale, unjudged, provenance());
    assert_eq!((end.exit, end.measures.len()), (1, 0));
    assert_eq!(end.record["release"], refusal);
    assert!(end.record["kernel_read"].is_null());

    assert_eq!(held_to(admitted.step, admitted.bound.as_ref(), None), None);
    let cleanup = |wrote: Option<&Recorded>| {
        let whole = held_to(admitted.step, admitted.bound.as_ref(), wrote);
        assert_eq!(whole, Some(&bound.recorded));
        label(freed(|| binder.release(SERIAL, whole, AMPLE)))
    };
    planted(&bound.host, "nvme3", "0000:00:1d.0", SERIAL, EBS);
    let third = on_driver(&bound.host, "0000:00:1d.0", "nvme");
    bound
        .mappings
        .swapped(SERIAL, "0000:00:1d.0")
        .write(&bound.held());
    let replaced = (bound.record(), listing(&bound.state));
    assert_ne!(replaced, before);
    let by_other = handed_back(standing.clone(), cleanup);
    assert_eq!(by_other, Err(refusal.to_owned()));
    assert_eq!((bound.record(), listing(&bound.state)), replaced);
    assert_eq!(std::fs::read_to_string(&third).unwrap(), UNRESTORED);
    assert_eq!(bound.overrides(), overrides(UNRESTORED, UNRESTORED));
    drop(locked(&bound.state));

    bound.mappings.write(&bound.held());
    let twice = handed_back(standing.clone(), cleanup);
    let duplicate = "release: the admitted serial: Duplicate";
    assert_eq!(twice, Err(duplicate.to_owned()));
    assert_eq!(bound.overrides(), overrides(UNRESTORED, UNRESTORED));
    drop(locked(&bound.state));
    stated(&bound.host, "nvme3", THIRD_SERIAL);
    let by_wrote = handed_back(standing, cleanup);
    assert_eq!(by_wrote, Ok("released".to_owned()));
    assert_eq!(bound.overrides(), overrides(RESTORED, UNRESTORED));
    assert_eq!(bound.record(), None);
    drop(locked(&bound.state));
}

#[test]
fn a_record_left_over_a_restored_controller_is_refused_at_the_admission_and_removed_by_the_next_release()
 {
    let _quiet = spawn_quiet();
    let bound = Bound::on("nvme");
    let (handoff, binder) = (bound.state.join(HANDOFF), bound.binder());
    let admitted = bound.record();
    let unlinks = std::rc::Rc::new(std::cell::Cell::new(0));
    let counted = unlinks.clone();
    let at_the_record = move |step| {
        if step == RecordStep::Unlink {
            counted.set(counted.get() + 1);
            assert!(counted.get() < 2, "the run is cut");
        }
    };
    let cut = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let release = || freed(|| binder.release(SERIAL, None, AMPLE));
        scripted(Vec::new(), Box::new(at_the_record), release)
    }));
    assert!(cut.is_err() && unlinks.get() == 2);
    SCRIPT.with(|slot| slot.borrow_mut().take());
    drop(locked(&bound.state));
    assert_eq!(listing(&handoff), names(&["bind.lock"]));
    assert_eq!(bound.record(), admitted);
    assert_eq!(bound.overrides(), overrides(RESTORED, UNRESTORED));

    let before = listing(&bound.state);
    let inputs = named(&inputs(&bound.state), "nvme1n1");
    let lock = locked(&bound.state);
    let refused = probed(&inputs.base(), &bound.host, &lock);
    drop(lock);
    let live = "nvme1n1 is a live node beside the bound volume";
    assert_eq!(refused, Err(live.to_owned()));
    let renumbered = named(&inputs, "nvme7n1");
    let lock = locked(&bound.state);
    let refused = probed(&renumbered.base(), &bound.host, &lock);
    drop(lock);
    let off = format!(
        "the recorded controller {} is off vfio-pci beside the bound volume",
        bound.recorded.bdf()
    );
    assert_eq!(refused, Err(off));
    assert_eq!((bound.record(), listing(&bound.state)), (admitted, before));

    let released = freed(|| binder.release(SERIAL, None, AMPLE));
    assert_eq!(released.as_ref(), Ok(&bound.recorded));
    assert_eq!(listing(&bound.state), names(&["bind.lock"]));
    assert_eq!(bound.overrides(), overrides(RESTORED, UNRESTORED));
    drop(locked(&bound.state));
}

#[test]
fn a_release_refuses_a_record_with_an_eni_and_removes_a_fifo_a_cut_run_left_at_the_handoff_copy() {
    let _quiet = spawn_quiet();
    let bound = Bound::on("nvme");
    let binder = bound.binder();
    bound.mappings.with_eni().write(&bound.held());
    let before = (bound.record(), listing(&bound.state));
    let refused = freed(|| binder.release(SERIAL, None, AMPLE));
    let refusal = "release: the mappings file: mappings";
    assert_eq!(refused, Err(refusal.to_owned()));
    assert_eq!((bound.record(), listing(&bound.state)), before);
    assert_eq!(bound.overrides(), overrides(UNRESTORED, UNRESTORED));

    bound.mappings.write(&bound.held());
    let handoff = bound.state.join(HANDOFF);
    std::fs::create_dir(&handoff).unwrap();
    std::fs::set_permissions(&handoff, PermissionsExt::from_mode(0o700)).unwrap();
    let name = mappings_path(&handoff)
        .into_os_string()
        .into_encoded_bytes();
    let name = std::ffi::CString::new(name).unwrap();
    // SAFETY: `name` is a NUL-terminated string that outlives the call.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    let released = freed(|| binder.release(SERIAL, None, AMPLE));
    assert_eq!(released.as_ref(), Ok(&bound.recorded));
    assert_eq!(bound.overrides(), overrides(RESTORED, UNRESTORED));
    assert_eq!(bound.record(), None);
    assert!(!handoff.exists());
    drop(locked(&bound.state));
}

#[test]
fn a_record_that_restores_to_another_driver_than_the_kernel_s_is_refused_and_stands_unreleased() {
    let _quiet = spawn_quiet();
    let refusal = "the mappings file records another original driver than nvme".to_owned();
    for check in [Check::Current, Check::Boot] {
        let forged = Record::sample().restored_to("vfio-pci");
        assert_eq!(forged.standing(check), Err(refusal.clone()));
    }
    let bound = Bound::on("vfio-pci");
    bound.mappings.restored_to("vfio-pci").write(&bound.held());
    let before = (bound.record(), listing(&bound.state));
    let lock = locked(&bound.state);
    assert_eq!(held(&lock, bound.mappings.pair()), Err(refusal));
    drop(lock);
    let refused = freed(|| bound.binder().release(SERIAL, None, AMPLE));
    assert_eq!(
        refused,
        Err("release: the mappings file: mappings".to_owned())
    );
    assert_eq!((bound.record(), listing(&bound.state)), before);
    assert_eq!(bound.overrides(), overrides(UNRESTORED, UNRESTORED));
    drop(locked(&bound.state));
}

#[test]
fn a_release_under_a_stop_mark_of_this_boot_is_refused_with_the_mark_the_record_and_the_device_as_they_stood()
 {
    let _quiet = spawn_quiet();
    let bound = Bound::on("nvme");
    let binder = bound.binder();
    let (_, boot) = bound.mappings.pair();
    let marker = bound.state.join("cell-unstopped");
    let rows = [
        (boot, "release: a driver's stop was unproven in this boot"),
        (
            "a mark of no boot",
            "release: cell-unstopped holds no boot's id",
        ),
    ];
    for (mark, refusal) in rows {
        std::fs::write(&marker, mark).unwrap();
        let before = (bound.record(), listing(&bound.state));
        let refused = freed(|| binder.release(SERIAL, Some(&bound.recorded), AMPLE)).unwrap_err();
        assert!(refused.starts_with(refusal), "{refused}");
        assert!(refused.contains("reboot the host before the next bind"));
        assert_eq!((bound.record(), listing(&bound.state)), before, "{mark}");
        assert_eq!(std::fs::read(&marker).unwrap(), mark.as_bytes());
        assert_eq!(bound.overrides(), overrides(UNRESTORED, UNRESTORED));
        drop(locked(&bound.state));
    }
    assert_ne!(boot, BOOT);
    std::fs::write(&marker, BOOT).unwrap();
    let released = freed(|| binder.release(SERIAL, Some(&bound.recorded), AMPLE));
    assert_eq!(released.as_ref(), Ok(&bound.recorded));
    assert_eq!(std::fs::read(&marker).unwrap(), BOOT.as_bytes());
    assert_eq!(
        listing(&bound.state),
        names(&["bind.lock", "cell-unstopped"])
    );
    assert_eq!(bound.overrides(), overrides(RESTORED, UNRESTORED));
    drop(locked(&bound.state));
}

/// A release reads the stop mark in the directory its owner lock holds and refuses, ahead of any read, a lock of another directory than its binder's, with the record, the device and both directories as they stood. A binder made of a held directory's spelling, as the owner makes its own, stays in that directory once the configured path names another one: under the lock of the held directory the mark there refuses the release, and a lock taken at the configured path is of another directory.
#[test]
fn a_release_reads_the_stop_mark_of_the_directory_its_lock_holds_and_refuses_a_lock_of_another() {
    let _quiet = spawn_quiet();
    let bound = Bound::on("nvme");
    let (_, boot) = bound.mappings.pair();
    let other = bound.state.with_file_name("other");
    super::owner_tests::private(&other);
    drop(locked(&other));
    std::fs::write(other.join("cell-unstopped"), boot).unwrap();
    let stood = || {
        let dirs = (listing(&bound.state), listing(&other));
        (bound.record(), dirs, bound.overrides())
    };
    let before = stood();
    let another = "release: the owner lock is of another state directory".to_owned();
    let configured = bound.binder();
    for whole in [None, Some(&bound.recorded)] {
        let released = configured.release_under(locked(&other), SERIAL, whole, AMPLE);
        assert_eq!(released, Err(another.clone()));
        assert_eq!(stood(), before);
    }

    let held = std::fs::File::open(&bound.state).unwrap();
    let spelled = super::commands::pinned(&held);
    let owner = Binder::new(bound.host.clone(), spelled.clone());
    std::fs::write(bound.state.join("cell-unstopped"), boot).unwrap();
    let aside = bound.state.with_file_name("aside");
    std::fs::rename(&bound.state, &aside).unwrap();
    super::owner_tests::private(&bound.state);
    let lock = locked(&spelled);
    assert_eq!(lock.0.state_dir(), std::fs::canonicalize(&aside).unwrap());
    let marked = owner
        .release_under(lock, SERIAL, Some(&bound.recorded), AMPLE)
        .unwrap_err();
    let unproven = "release: a driver's stop was unproven in this boot";
    assert!(marked.starts_with(unproven), "{marked}");
    let at_path = owner.release_under(locked(&bound.state), SERIAL, Some(&bound.recorded), AMPLE);
    assert_eq!(at_path, Err(another), "a lock taken at the configured path");
    let record = std::fs::read(mappings_path(&aside)).ok();
    assert_eq!(record, before.0, "the record in the held directory");
    assert_eq!(bound.overrides(), before.2);
}

/// After the configured state path is replaced, a current-boot `cell-unstopped` mark in the locked directory causes `release_under` to reject the release and leave the replacement directory empty.
#[test]
fn a_release_under_a_lock_whose_directory_left_the_configured_path_reads_the_locked_directory_s_mark()
 {
    if include_str!("binding.rs") == include_str!("binding_start.rs") {
        eprintln!("skipped: the start form reads the mark by the lock's state path");
        return;
    }
    let _quiet = spawn_quiet();
    let bound = Bound::on("nvme");
    let (_, boot) = bound.mappings.pair();
    let (record, overrides) = (bound.record(), bound.overrides());
    let lock = locked(&bound.state);
    let aside = bound.state.with_file_name("aside");
    std::fs::rename(&bound.state, &aside).unwrap();
    super::owner_tests::private(&bound.state);
    std::fs::write(aside.join("cell-unstopped"), boot).unwrap();
    let released = bound
        .binder()
        .release_under(lock, SERIAL, Some(&bound.recorded), AMPLE);
    let refused = released.unwrap_err();
    let unproven = "release: a driver's stop was unproven in this boot";
    let another = "release: the owner lock is of another state directory";
    assert!(
        refused.starts_with(unproven) || refused == another,
        "{refused}"
    );
    assert_eq!(std::fs::read(mappings_path(&aside)).ok(), record);
    assert_eq!(
        listing(&bound.state),
        names(&[]),
        "the directory at the path"
    );
    assert_eq!(bound.overrides(), overrides);
}

/// After the state-path check, `release` uses the locked directory for the stop-mark read, handoff operations, and record removal. A replacement at the state path retains its entries and contents.
#[test]
fn a_state_path_re_pointed_behind_the_release_s_check_hands_off_and_releases_in_the_locked_directory()
 {
    if include_str!("binding.rs") == include_str!("binding_start.rs") {
        eprintln!("skipped: the start form hands off and reads the mark by the lock's state path");
        return;
    }
    let _quiet = spawn_quiet();
    re_pointed_at_the_write();
    re_pointed_at_the_unlink_with_its_sync_failing();
    re_pointed_to_a_link_ahead_of_the_mark();
    re_pointed_ahead_of_the_clear(true, false);
    re_pointed_ahead_of_the_clear(false, false);
    re_pointed_ahead_of_the_clear(false, true);
    re_pointed_at_a_refused_write();
    re_pointed_at_a_failed_unlink();
    re_pointed_at_a_failed_unlink_of_an_unread_copy();
    vacated(Handing::Checked, false);
    vacated(Handing::Checked, true);
    vacated(Handing::Created, false);
}

fn re_point(
    state: &std::path::Path,
    aside: &std::path::Path,
    put: impl Fn(&std::path::Path) + 'static,
) -> impl FnMut() + 'static {
    let (state, aside) = (state.to_owned(), aside.to_owned());
    move || {
        if !aside.exists() {
            std::fs::rename(&state, &aside).unwrap();
            put(&state);
        }
    }
}

fn released_in(bound: &Bound, aside: &std::path::Path) {
    assert_eq!(
        listing(aside),
        names(&["bind.lock"]),
        "the locked directory"
    );
    assert_eq!(bound.overrides(), overrides(RESTORED, UNRESTORED));
    drop(locked(aside));
}

fn clearable(bound: &Bound, dir: &std::path::Path) -> Vec<u8> {
    let copy = bound.other_at(dir);
    std::fs::set_permissions(dir, PermissionsExt::from_mode(0o700)).unwrap();
    copy
}

const STAGED: &str = "a staging file planted at the path\n";
const EIO_AT_MAPPINGS: &str =
    "release: mappings failed: Input/output error (os error 5); device now ";

fn re_pointed_at_the_write() {
    let bound = Bound::on("nvme");
    let aside = bound.state.with_file_name("aside");
    let mut moved = re_point(&bound.state, &aside, super::owner_tests::private);
    let at_the_write = move |reached: Handing| {
        if reached == Handing::Held {
            moved();
        }
    };
    let binder = bound.binder();
    let released = handing(at_the_write, || {
        freed(|| binder.release(SERIAL, None, AMPLE))
    });
    assert_eq!(released.as_ref(), Ok(&bound.recorded));
    let at_the_path = listing(&bound.state);
    assert_eq!(at_the_path, names(&[]), "the directory at the path");
    released_in(&bound, &aside);
}

fn re_pointed_at_the_unlink_with_its_sync_failing() {
    let bound = Bound::on("nvme");
    let aside = bound.state.with_file_name("aside");
    let planted = bound.scratch.path().join("planted");
    let other = clearable(&bound, &planted.join(HANDOFF));
    let mut moved = re_point(&bound.state, &aside, move |path| {
        std::fs::rename(&planted, path).unwrap();
    });
    let at_the_unlink = move |step: RecordStep| {
        if step == RecordStep::Unlink {
            moved();
        }
    };
    let sync = RecordStep::DirectorySync;
    let handoff = bound.state.join(HANDOFF);
    let failing = std::rc::Rc::new(std::cell::Cell::new(None));
    let scripted_for = failing.clone();
    let at_the_write = move |reached: Handing| {
        if reached == Handing::Held {
            let failing = eio_on(&handoff);
            scripted_for.set(Some(failing));
            let unsynced = [(sync, Scripted::Pass), (sync, failing)];
            SCRIPT.with_borrow_mut(|script| {
                let script = script.as_mut().expect("the row's script");
                script.outcomes.extend(unsynced);
            });
        }
    };
    let binder = bound.binder();
    let release = || freed(|| binder.release(SERIAL, None, AMPLE));
    let run = || scripted(Vec::new(), Box::new(at_the_unlink), release);
    let (released, reached) = handing(at_the_write, run);
    let refused = released.as_ref().err();
    assert!(
        refused.is_some_and(|refused| refused.starts_with(EIO_AT_MAPPINGS)),
        "the failed sync of the handoff directory: {released:?}"
    );
    let unlinks: Vec<usize> = (reached.iter().enumerate())
        .filter_map(|(at, (step, _))| (*step == RecordStep::Unlink).then_some(at))
        .collect();
    let &[product, cell] = unlinks.as_slice() else {
        panic!("the product's unlink and the cell's: {reached:?}");
    };
    let failing = failing.get().expect("the outcome scripted at the write");
    let unsynced = (reached.iter()).position(|entry| *entry == (sync, Some(failing)));
    assert!(
        unsynced.is_some_and(|at| product < at && at < cell),
        "the handoff directory's failed sync behind the product's unlink: {reached:?}"
    );
    let at_the_path = listing(&bound.state);
    assert_eq!(at_the_path, names(&[HANDOFF]), "the directory at the path");
    let copy = std::fs::read(mappings_path(&bound.state.join(HANDOFF))).unwrap();
    assert_eq!(copy, other, "the copy planted at the path");
    assert_eq!(listing(&bound.state.join(HANDOFF)), names(&["mappings"]));
    released_in(&bound, &aside);
}

fn re_pointed_to_a_link_ahead_of_the_mark() {
    let bound = Bound::on("nvme");
    let (_, boot) = bound.mappings.pair();
    std::fs::write(bound.state.join("cell-unstopped"), boot).unwrap();
    let stale = clearable(&bound, &bound.state.join(HANDOFF));
    let aside = bound.state.with_file_name("aside");
    let linked = bound.scratch.path().join("linked");
    super::owner_tests::private(&linked);
    let (listed, record, devices) = (listing(&bound.state), bound.record(), bound.overrides());
    let target = linked.clone();
    let mut moved = re_point(&bound.state, &aside, move |path| {
        symlink(&target, path).unwrap();
    });
    let at_the_mark = move |reached: Handing| {
        if reached == Handing::Checked {
            moved();
        }
    };
    let binder = bound.binder();
    let release = || freed(|| binder.release(SERIAL, Some(&bound.recorded), AMPLE));
    let run = || scripted(Vec::new(), Box::new(|_| {}), release);
    let (released, reached) = handing(at_the_mark, run);
    let refused = released.unwrap_err();
    let unproven = "release: a driver's stop was unproven in this boot";
    assert!(refused.starts_with(unproven), "{refused}");
    assert_eq!(reached, Vec::new(), "a record step ran");
    assert!(aside.is_dir(), "the re-point ahead of the mark");
    assert_eq!(listing(&aside), listed, "the locked directory");
    assert_eq!(std::fs::read(mappings_path(&aside)).ok(), record);
    assert_eq!(
        std::fs::read(aside.join("cell-unstopped")).unwrap(),
        boot.as_bytes()
    );
    let handoff = aside.join(HANDOFF);
    assert_eq!(listing(&handoff), names(&["mappings"]), "the stale handoff");
    let copy = std::fs::read(mappings_path(&handoff)).unwrap();
    assert_eq!(copy, stale, "the stale handoff's copy");
    assert!(
        std::fs::symlink_metadata(&bound.state)
            .unwrap()
            .is_symlink()
    );
    assert_eq!(listing(&linked), names(&[]), "the directory the path links");
    assert_eq!(bound.overrides(), devices);
}

fn re_pointed_ahead_of_the_clear(stale: bool, admitted: bool) {
    let bound = Bound::on("nvme");
    let (_, boot) = bound.mappings.pair();
    if stale {
        clearable(&bound, &bound.state.join(HANDOFF));
    }
    let aside = bound.state.with_file_name("aside");
    let planted = bound.scratch.path().join("planted");
    super::owner_tests::private(&planted);
    std::fs::write(planted.join("cell-unstopped"), boot).unwrap();
    let record = match admitted {
        true => {
            bound.mappings.write(&planted);
            std::fs::read(mappings_path(&planted)).unwrap()
        }
        false => bound.other_at(&planted),
    };
    let equal = bound.record().as_ref() == Some(&record);
    assert_eq!(equal, admitted, "premise: the record planted at the path");
    let other = clearable(&bound, &planted.join(HANDOFF));
    let mut moved = re_point(&bound.state, &aside, move |path| {
        std::fs::rename(&planted, path).unwrap();
    });
    let ahead_of_the_clear = move |reached: Handing| {
        if reached == Handing::Checked {
            moved();
        }
    };
    let binder = bound.binder();
    let released = handing(ahead_of_the_clear, || {
        freed(|| binder.release(SERIAL, None, AMPLE))
    });
    let row = format!("stale {stale}, admitted {admitted}");
    assert_eq!(released.as_ref(), Ok(&bound.recorded), "{row}");
    let at_the_path = listing(&bound.state);
    let kept = names(&[HANDOFF, "cell-unstopped", "mappings"]);
    assert_eq!(at_the_path, kept, "at the path, {row}");
    assert_eq!(
        bound.record(),
        Some(record),
        "the record planted at the path, {row}"
    );
    let copy = std::fs::read(mappings_path(&bound.state.join(HANDOFF))).unwrap();
    assert_eq!(copy, other, "the copy planted at the path");
    assert_eq!(listing(&bound.state.join(HANDOFF)), names(&["mappings"]));
    let mark = std::fs::read(bound.state.join("cell-unstopped")).unwrap();
    assert_eq!(mark, boot.as_bytes(), "the mark planted at the path");
    released_in(&bound, &aside);
}

fn re_pointed_at_a_refused_write() {
    let bound = Bound::on("nvme");
    let (record, devices) = (bound.record(), bound.overrides());
    let aside = bound.state.with_file_name("aside");
    let planted = bound.scratch.path().join("planted");
    super::owner_tests::private(&planted);
    let other = clearable(&bound, &planted.join(HANDOFF));
    written(planted.join(HANDOFF).join("mappings.tmp"), STAGED);
    let mut moved = re_point(&bound.state, &aside, move |path| {
        std::fs::rename(&planted, path).unwrap();
    });
    let at_the_write = move |reached: Handing| {
        if reached == Handing::Held {
            moved();
        }
    };
    let denied = (RecordStep::Rename, Scripted::Errno(libc::EACCES));
    let binder = bound.binder();
    let release = || freed(|| binder.release(SERIAL, None, AMPLE));
    let run = || scripted(vec![denied], Box::new(|_| {}), release);
    let (released, reached) = handing(at_the_write, run);
    let unwritten = "release: the handoff directory: PermissionDenied";
    assert_eq!(released, Err(unwritten.to_owned()));
    let refused = (denied.0, Some(denied.1));
    assert!(
        reached.contains(&refused),
        "the refused rename: {reached:?}"
    );
    assert!(aside.is_dir(), "the re-point at the write");
    let locked_names = names(&["bind.lock", "mappings"]);
    assert_eq!(listing(&aside), locked_names, "the locked directory");
    assert_eq!(std::fs::read(mappings_path(&aside)).ok(), record);
    let at_the_path = listing(&bound.state);
    assert_eq!(at_the_path, names(&[HANDOFF]), "the directory at the path");
    let entries = names(&["mappings", "mappings.tmp"]);
    let planted = listing(&bound.state.join(HANDOFF));
    assert_eq!(planted, entries, "the handoff planted at the path");
    let copy = std::fs::read(mappings_path(&bound.state.join(HANDOFF))).unwrap();
    assert_eq!(copy, other, "the copy planted at the path");
    let staged = std::fs::read(bound.state.join(HANDOFF).join("mappings.tmp")).unwrap();
    assert_eq!(staged, STAGED.as_bytes(), "the staging file at the path");
    assert_eq!(bound.overrides(), devices);
    drop(locked(&aside));
}

fn re_pointed_at_a_failed_unlink() {
    let bound = Bound::on("nvme");
    let record = bound.record();
    let aside = bound.state.with_file_name("aside");
    let mut moved = re_point(&bound.state, &aside, super::owner_tests::private);
    let copied = std::rc::Rc::new(std::cell::Cell::new(false));
    let (seen, copy) = (copied.clone(), mappings_path(&aside.join(HANDOFF)));
    let at_the_unlink = move |step: RecordStep| {
        if step == RecordStep::Unlink {
            moved();
            seen.set(copy.is_file());
        }
    };
    let failed = (RecordStep::Unlink, Scripted::Errno(libc::EIO));
    let binder = bound.binder();
    let release = || freed(|| binder.release(SERIAL, None, AMPLE));
    let (released, reached) = scripted(vec![failed], Box::new(at_the_unlink), release);
    let refused = released.unwrap_err();
    assert!(refused.starts_with(EIO_AT_MAPPINGS), "{refused}");
    let unlinked = (failed.0, Some(failed.1));
    assert!(
        reached.contains(&unlinked),
        "the failed unlink: {reached:?}"
    );
    assert!(
        copied.get(),
        "the copy in the locked directory at the unlink"
    );
    let locked_names = names(&["bind.lock", "mappings"]);
    assert_eq!(listing(&aside), locked_names, "the locked directory");
    assert_eq!(std::fs::read(mappings_path(&aside)).ok(), record);
    let at_the_path = listing(&bound.state);
    assert_eq!(at_the_path, names(&[]), "the directory at the path");
    assert_eq!(bound.overrides(), overrides(RESTORED, UNRESTORED));
    drop(locked(&aside));
}

/// `Reopened` sets its directory to mode 0700 on drop, so the scratch cleanup can list and remove a directory that an unwinding row left at mode 0o000.
struct Reopened(PathBuf);

impl Drop for Reopened {
    fn drop(&mut self) {
        let reopened = std::fs::set_permissions(&self.0, PermissionsExt::from_mode(0o700));
        if let Err(error) = reopened.as_ref()
            && error.kind() != io::ErrorKind::NotFound
        {
            use std::io::Write;
            let at = self.0.display();
            let _ = writeln!(io::stderr(), "the reopen of {at}: {error}");
        }
    }
}

/// `closed_directories_refuse_lookups` returns whether this process's lookup in a mode-0o000 directory fails with `PermissionDenied`. A process of any UID can bypass the directory's search permission check when its effective `CAP_DAC_READ_SEARCH` or `CAP_DAC_OVERRIDE` covers the directory.
fn closed_directories_refuse_lookups() -> bool {
    let scratch = Scratch::new();
    let closed = scratch.path().join("closed");
    super::owner_tests::private(&closed);
    super::owner_tests::put(&closed.join("entry"), b"").unwrap();
    let _reopened = Reopened(closed.clone());
    std::fs::set_permissions(&closed, PermissionsExt::from_mode(0o000)).unwrap();
    match std::fs::symlink_metadata(closed.join("entry")) {
        Ok(_) => false,
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => true,
        Err(error) => panic!("the lookup in a directory of mode 0o000: {error}"),
    }
}

fn re_pointed_at_a_failed_unlink_of_an_unread_copy() {
    unread_copy(|_| {});
}

/// At the unlink, the row's hook sets the handoff directory to mode 0o000, then calls `closed` with its path.
fn unread_copy(closed: impl Fn(&std::path::Path) + 'static) {
    if !closed_directories_refuse_lookups() {
        eprintln!(
            "not run: the unread copy's row; this process searches a directory of mode 0o000, so its lookup of the copy succeeds"
        );
        return;
    }
    let bound = Bound::on("nvme");
    let record = bound.record();
    let aside = bound.state.with_file_name("aside");
    let handoff = aside.join(HANDOFF);
    let _reopened = Reopened(handoff.clone());
    let mut moved = re_point(&bound.state, &aside, super::owner_tests::private);
    let looked = std::rc::Rc::new(std::cell::Cell::new(None));
    let (seen, shut) = (looked.clone(), handoff.clone());
    let at_the_unlink = move |step: RecordStep| {
        if step == RecordStep::Unlink {
            moved();
            std::fs::set_permissions(&shut, PermissionsExt::from_mode(0o000)).unwrap();
            let copy = std::fs::symlink_metadata(mappings_path(&shut));
            seen.set(Some(copy.map(drop).map_err(|error| error.kind())));
            closed(&shut);
        }
    };
    let failed = (RecordStep::Unlink, Scripted::Errno(libc::EIO));
    let binder = bound.binder();
    let release = || freed(|| binder.release(SERIAL, None, AMPLE));
    let (released, reached) = scripted(vec![failed], Box::new(at_the_unlink), release);
    std::fs::set_permissions(&handoff, PermissionsExt::from_mode(0o700)).unwrap();
    assert_eq!(
        looked.get(),
        Some(Err(io::ErrorKind::PermissionDenied)),
        "the lookup of the copy in the closed handoff directory at the unlink"
    );
    let refused = released.unwrap_err();
    assert!(refused.starts_with(EIO_AT_MAPPINGS), "{refused}");
    let closed = "; the handoff directory behind the product's release: PermissionDenied";
    assert!(refused.ends_with(closed), "{refused}");
    let unlinks: Vec<_> = (reached.iter())
        .filter(|(step, _)| *step == RecordStep::Unlink)
        .collect();
    assert_eq!(
        unlinks,
        [&(failed.0, Some(failed.1))],
        "the product's failed unlink alone: {reached:?}"
    );
    let locked_names = names(&["bind.lock", HANDOFF, "mappings"]);
    assert_eq!(listing(&aside), locked_names, "the locked directory");
    assert_eq!(std::fs::read(mappings_path(&aside)).ok(), record);
    let held = names(&["bind.lock", "mappings"]);
    assert_eq!(listing(&handoff), held, "the handoff directory");
    let copy = std::fs::read(mappings_path(&handoff)).ok();
    assert_eq!(copy, record, "the copy in the locked directory");
    let at_the_path = listing(&bound.state);
    assert_eq!(at_the_path, names(&[]), "the directory at the path");
    assert_eq!(bound.overrides(), overrides(RESTORED, UNRESTORED));
    drop(locked(&aside));
}

/// If the `unread_copy` callback panics with the handoff directory closed, `unread_copy` reopens the directory during unwinding so fixture cleanup can remove the scratch root.
#[test]
fn the_unread_copy_s_row_reopens_its_handoff_directory_when_it_unwinds() {
    if !closed_directories_refuse_lookups() {
        eprintln!("not run: this process searches a directory of mode 0o000");
        return;
    }
    let _quiet = spawn_quiet();
    let closed = std::rc::Rc::new(std::cell::RefCell::new(None));
    let noted = closed.clone();
    let row = std::panic::AssertUnwindSafe(move || {
        unread_copy(move |handoff| {
            *noted.borrow_mut() = Some(handoff.to_owned());
            panic!("the row unwinds with its handoff directory closed");
        })
    });
    let unwound = std::panic::catch_unwind(row);
    assert!(unwound.is_err(), "premise: the row unwound");
    let handoff = closed.take().expect("premise: the row closed its handoff");
    let root = handoff.parent().and_then(|aside| aside.parent()).unwrap();
    let left = std::fs::symlink_metadata(root).map(drop);
    assert_eq!(
        left.map_err(|error| error.kind()),
        Err(io::ErrorKind::NotFound),
        "the scratch root behind the unwound row"
    );
}

fn vacated(at: Handing, marked: bool) {
    let bound = Bound::on("nvme");
    let (_, boot) = bound.mappings.pair();
    if marked {
        std::fs::write(bound.state.join("cell-unstopped"), boot).unwrap();
    }
    let stood = marked.then(|| (listing(&bound.state), bound.record(), bound.overrides()));
    let aside = bound.state.with_file_name("aside");
    let mut moved = re_point(&bound.state, &aside, |_| {});
    let vacated = move |reached: Handing| {
        if reached == at {
            moved();
        }
    };
    let binder = bound.binder();
    let released = handing(vacated, || freed(|| binder.release(SERIAL, None, AMPLE)));
    assert!(aside.is_dir(), "the re-point at {at:?}");
    let at_the_path = std::fs::symlink_metadata(&bound.state).map(|_| ());
    let at_the_path = at_the_path.map_err(|error| error.kind());
    assert_eq!(at_the_path, Err(io::ErrorKind::NotFound), "the path");
    if !marked {
        assert_eq!(released.as_ref(), Ok(&bound.recorded));
        released_in(&bound, &aside);
        return;
    }
    let unproven = "release: a driver's stop was unproven in this boot";
    let refused = released.as_ref().err();
    assert!(
        refused.is_some_and(|refused| refused.starts_with(unproven)),
        "the locked directory's mark: {released:?}"
    );
    let record = std::fs::read(mappings_path(&aside)).ok();
    let held = (listing(&aside), record, bound.overrides());
    assert_eq!(Some(held), stood, "the locked directory");
    let mark = std::fs::read(aside.join("cell-unstopped")).unwrap();
    assert_eq!(mark, boot.as_bytes(), "the locked directory's mark");
    drop(locked(&aside));
}

#[test]
fn a_reader_without_the_owner_lock_takes_a_record_parked_at_the_discard_name_while_the_mappings_name_is_free()
 {
    use super::binding::{exercise_serial, recorded_serial, stop_serial};
    let bound = Bound::on("nvme");
    let state = bound.state.as_path();
    let (named, moved) = (mappings_path(state), state.join(DISCARD));
    let reads = || {
        [
            stop_serial(state),
            recorded_serial(state),
            exercise_serial(state),
        ]
    };
    let all = |read: Option<&str>| [(); 3].map(|()| Ok(read.map(str::to_owned)));
    assert_eq!(
        reads(),
        all(Some(SERIAL)),
        "the record at the mappings name"
    );
    std::fs::rename(&named, &moved).unwrap();
    assert_eq!(
        reads(),
        all(Some(SERIAL)),
        "the record at the discard name alone"
    );
    let kept = bound.scratch.path().join("kept");
    std::fs::rename(&moved, &kept).unwrap();
    std::fs::write(&moved, b"no record\n").unwrap();
    assert_eq!(
        reads(),
        all(None),
        "a file that is no record at the discard name"
    );
    std::fs::rename(&kept, &moved).unwrap();
    let aside = bound.scratch.path().join("aside");
    bound.other_at(&aside);
    std::fs::rename(mappings_path(&aside), &named).unwrap();
    assert_eq!(reads(), all(Some(OTHER_SERIAL)), "a record at each name");
    std::fs::remove_file(&named).unwrap();
    if let Some(other) = bound.mappings.of_another_kind() {
        other.write(&bound.held_at(&aside));
        std::fs::rename(mappings_path(&aside), &moved).unwrap();
        let refused = Err("the mappings file records a device of another kind".to_owned());
        assert_eq!(
            stop_serial(state),
            refused,
            "a record of another kind at the discard name"
        );
    }
}

#[test]
fn recorded_serial_reads_a_record_of_format_3_and_of_this_form_s_writer_and_refuses_a_broken_one() {
    let scratch = Scratch::new();
    let state = scratch.path();
    let read = || super::binding::recorded_serial(state);
    assert_eq!(read(), Ok(None));
    Record::sample().write(&scratch.anchored());
    assert_eq!(read(), Ok(Some(SERIAL.to_owned())));
    let format_3 = [
        "format=3",
        "instance=i-0123456789abcdef0",
        "boot=6f2a9a1c-0000-4000-8000-000000000001",
        "wc.kernel=6.1.0-wc",
        &format!("wc.config_sha256={}", "aa".repeat(32)),
        "wc.patch=wc-1",
        &format!(
            "wc.modules=vfio_pci:/lib/modules/6.1.0-wc/extra/vfio-pci.ko:{}:4C1D2E3F4A5B6C7D8E9F0A1",
            "bb".repeat(32)
        ),
        "nvme.volume=vol-0123456789abcdef0",
        "nvme.bdf=0000:00:1f.0",
        "nvme.nsid=1",
        "nvme.sector_size=512",
        "nvme.capacity=68719476736",
        "nvme.original_driver=nvme",
        "nvme.original_override=",
    ]
    .map(|line| format!("{line}\n"))
    .concat();
    let path = mappings_path(&scratch.anchored());
    std::fs::write(&path, &format_3).unwrap();
    assert_eq!(read(), Ok(Some(SERIAL.to_owned())));
    let module = format!(
        "vfio_pci:/lib/modules/6.1.0-wc/extra/vfio-pci.ko:{}:4C1D2E3F4A5B6C7D8E9F0A1",
        "bb".repeat(32)
    );
    let listed = format!("wc.modules={module}\n");
    let two = format!(
        "wc.modules={module};{}\n",
        module.replace("vfio_pci:", "vfio:")
    );
    for modules in ["wc.modules=\n", two.as_str()] {
        std::fs::write(&path, format_3.replace(&listed, modules)).unwrap();
        assert_eq!(read(), Ok(Some(SERIAL.to_owned())), "{modules}");
    }
    let base = super::exercise_tests::base(state);
    let identity = super::record::identity(&base, SERIAL, "nvme1n1");
    super::state::publish(
        &scratch.anchored(),
        super::record::IDENTITY,
        identity.as_bytes(),
    )
    .unwrap();
    let held = || super::exercise::serial_held(state, &base);
    std::fs::write(&path, &format_3).unwrap();
    assert_eq!(held().as_deref(), Ok(SERIAL));
    let unsigned = module.replace(":4C1D2E3F4A5B6C7D8E9F0A1", "");
    let dashed = module.replace("vfio_pci:", "vfio-pci:");
    let trailed = format!("{module};");
    let drivers = ["vfio-pci", "Nvme", "nvme0", "nvm", "nvme-"];
    let refused = [unsigned.as_str(), dashed.as_str(), trailed.as_str()]
        .map(|modules| ("wc.modules", module.as_str(), modules))
        .into_iter()
        .chain(drivers.map(|driver| ("nvme.original_driver", "nvme", driver)));
    for (key, valid, value) in refused {
        let text = format_3.replace(&format!("{key}={valid}\n"), &format!("{key}={value}\n"));
        assert_ne!(text, format_3, "{key}={value}");
        std::fs::write(&path, &text).unwrap();
        let refusal = Record::refusal_of_format_3(key, value);
        assert_eq!(read(), Err(refusal.clone()), "{key}={value}");
        assert_eq!(held(), Err(refusal), "{key}={value}");
    }
    let broken = [
        format_3.replace(":4C1D2E3F4A5B6C7D8E9F0A1", ""),
        format_3.replace("wc.modules=vfio_pci:", "wc.modules=vfio-pci:"),
        format_3.replace(&listed, &format!("wc.modules={module};\n")),
        format_3.replace("nvme.original_driver=nvme", "nvme.original_driver=vfio-pci"),
        format!("{format_3}nvme.bdf=0000:00:1e.0\n"),
        format!("{format_3}nvme.serial={SERIAL}\n"),
        format_3.replace("nvme.capacity=68719476736\n", ""),
        format_3.replace("vol-0123456789abcdef0", "vol-x"),
        format!("{format_3}eni.id=eni-0123456789abcdef0\n"),
        format_3.replace("nvme.nsid=1", "nvme.nsid=one"),
        format_3.replace("nvme.bdf=0000:00:1f.0", "nvme.bdf=0000:00:1F.0"),
        format_3.replace("nvme.original_driver=nvme", "nvme.original_driver="),
        format_3.replace("instance=i-0123456789abcdef0\n", ""),
        format_3.replace("nvme.capacity=68719476736", "nvme.capacity=68719476736=0"),
        format_3.replace("instance=i-0123456789abcdef0", "instance=i-xyz"),
        format_3.replace("boot=6f2a9a1c-0000-4000-8000-000000000001", "boot="),
        format_3.replace(
            "boot=6f2a9a1c-0000-4000-8000-000000000001",
            "boot=6f2a9a1c-0000-4000-8000-00000000000",
        ),
        format_3.replace(
            "boot=6f2a9a1c-0000-4000-8000-000000000001",
            "boot=6F2A9A1C-0000-4000-8000-000000000001",
        ),
    ];
    for text in broken {
        std::fs::write(&path, &text).unwrap();
        assert!(read().is_err(), "{text}");
    }
    Record::sample().with_eni().write(&scratch.anchored());
    assert!(read().is_err(), "a record with a volume and an ENI");
    Record::sample()
        .with_eni()
        .without_volume()
        .write(&scratch.anchored());
    assert!(read().is_err(), "a record with no volume");
    let refusal = |why: &str| Err(format!("the mappings file records {why}"));
    if let Some(forged) = Record::sample().restated(OTHER_SERIAL) {
        forged.write(&scratch.anchored());
        assert_eq!(read(), refusal("a serial of another volume ID"));
    }
    if let Some(local) = Record::sample().of_another_kind() {
        local.write(&scratch.anchored());
        assert_eq!(read(), refusal("a device of another kind"));
    }
    Record::sample()
        .restored_to("vfio-pci")
        .write(&scratch.anchored());
    assert_eq!(read(), refusal("another original driver than nvme"));
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    assert!(read().is_err(), "a directory at the record's path");
}

/// The start form converts a format 5 record to the format 3 text of its format 4 twin, byte for byte.
#[test]
fn a_format_5_record_converts_to_the_format_3_text_of_its_format_4_twin() {
    let head = include_str!("binding.rs") != include_str!("binding_start.rs");
    assert_eq!(Record::in_format_3("").is_none(), head, "the start form");
    if head {
        return;
    }
    let scratch = Scratch::new();
    let path = mappings_path(&scratch.anchored());
    let converted = |text: &str| Record::in_format_3(text).unwrap();
    let twin = |record: Record| {
        record.write(&scratch.anchored());
        let three = std::fs::read_to_string(&path).unwrap();
        record.write_in_the_other_format(&scratch.anchored());
        let four = std::fs::read_to_string(&path).unwrap();
        assert!(four.starts_with("format=4\n"), "{four}");
        assert_eq!(converted(&four).as_ref(), Some(&three), "the twin");
        (four, three)
    };
    let marked = |four: &str, volume: Option<&str>, eni: Option<&str>| {
        let five = four.replacen("format=4\n", "format=5\n", 1);
        let at = five.find("\neni.").map_or(five.len(), |feed| feed + 1);
        let (ahead, behind) = five.split_at(at);
        let line = |key: &str, mark: Option<&str>| {
            mark.map_or_else(String::new, |mark| format!("{key}={mark}\n"))
        };
        let (volume, eni) = (line("nvme.mark", volume), line("eni.mark", eni));
        format!("{ahead}{volume}{behind}{eni}")
    };
    let (four, three) = twin(Record::sample().with_eni());
    let five = marked(&four, Some("4711"), Some("4712"));
    let lines = |text: &str| text.lines().count();
    assert_eq!(lines(&five), lines(&four) + 2, "{five}");
    assert_eq!(lines(&four), lines(&three) + 3, "{four}");
    assert_eq!(converted(&five), Some(three.clone()), "both marks");
    let ended = five.replace('\n', "\r\n");
    assert_eq!(
        converted(&ended),
        Some(three.replace('\n', "\r\n")),
        "CR LF endings"
    );
    let open = five.strip_suffix('\n').unwrap();
    assert_eq!(converted(open), Some(three.clone()), "no last line feed");
    for mark in ["0", "18446744073709551615"] {
        let five = marked(&four, Some(mark), Some(mark));
        assert_eq!(converted(&five), Some(three.clone()), "{mark}");
    }
    let unformed = [
        "",
        "04711",
        "+4711",
        "-1",
        "0x1f",
        " 4711",
        "4711 ",
        "4711\r\r",
        "47=11",
        "18446744073709551616",
    ];
    for mark in unformed {
        let volume = marked(&four, Some(mark), Some("4712"));
        assert_eq!(converted(&volume), None, "nvme.mark={mark:?}");
        let eni = marked(&four, Some("4711"), Some(mark));
        assert_eq!(converted(&eni), None, "eni.mark={mark:?}");
    }
    let refused = [
        ("a second nvme.mark", format!("{five}nvme.mark=4711\n")),
        ("a second eni.mark", format!("{five}eni.mark=4712\n")),
        ("no nvme.mark", marked(&four, None, Some("4712"))),
        ("no eni.mark", marked(&four, Some("4711"), None)),
        ("no mark", marked(&four, None, None)),
        (
            "both marks in format 4",
            five.replacen("format=5\n", "format=4\n", 1),
        ),
        ("nvme.mark in format 4", format!("{four}nvme.mark=4711\n")),
        ("eni.mark in format 4", format!("{four}eni.mark=4712\n")),
        (
            "a format line of 6",
            five.replacen("format=5\n", "format=6\n", 1),
        ),
        ("a bare CR at the text's end", format!("{open}\r")),
    ];
    for (what, text) in refused {
        assert_ne!(text, five, "{what}");
        assert_eq!(converted(&text), None, "{what}");
    }
    let (four, three) = twin(Record::sample());
    let alone = marked(&four, Some("4711"), None);
    assert_eq!(converted(&alone), Some(three), "a volume alone");
    let stray = marked(&four, Some("4711"), Some("4712"));
    assert_eq!(converted(&stray), None, "a volume alone with eni.mark");
    assert_eq!(converted(&marked(&four, None, None)), None, "no nvme.mark");
    let (four, three) = twin(Record::sample().with_eni().without_volume());
    let alone = marked(&four, None, Some("4712"));
    assert_eq!(converted(&alone), Some(three), "an ENI alone");
    let stray = marked(&four, Some("4711"), Some("4712"));
    assert_eq!(converted(&stray), None, "an ENI alone with nvme.mark");
    assert_eq!(converted(&marked(&four, None, None)), None, "no eni.mark");
}

/// `recorded_serial` checks the stored boot ID's form. It refuses an empty or malformed ID with the record's bytes in place, and returns the stored serial for a well-formed ID of an earlier boot.
#[test]
fn recorded_serial_refuses_a_record_whose_stored_boot_id_is_empty_or_malformed() {
    use super::commands::Owner;
    let scratch = Scratch::new();
    let state = scratch.path();
    let path = mappings_path(&scratch.anchored());
    let binder = Binder::new(Host::system(), state.to_owned());
    let base = super::exercise_tests::base(state);
    let identity = super::record::identity(&base, SERIAL, "nvme1n1");
    super::state::publish(
        &scratch.anchored(),
        super::record::IDENTITY,
        identity.as_bytes(),
    )
    .unwrap();
    let why = "the mappings record: a stored boot ID that is empty or malformed";
    let refused = Err(why.to_owned());
    let damaged = [
        "",
        "6f2a9a1c-0000-4000-8000-00000000000",
        "6F2A9A1C-0000-4000-8000-000000000009",
        "6f2a9a1c000040008000000000000009",
    ];
    for boot in damaged {
        Record::sample().write(&scratch.anchored());
        rebooted(&scratch.anchored(), boot);
        let before = std::fs::read(&path).unwrap();
        assert_eq!(super::binding::recorded_serial(state), refused, "{boot:?}");
        assert_eq!(binder.recorded_serial(), refused, "{boot:?}");
        let held = super::exercise::serial_held(state, &base);
        assert_eq!(held.as_ref().map_err(String::as_str), Err(why), "{boot:?}");
        assert_eq!(std::fs::read(&path).unwrap(), before, "{boot:?}");
    }
    Record::sample().write(&scratch.anchored());
    rebooted(&scratch.anchored(), "6f2a9a1c-0000-4000-8000-000000000009");
    let read = super::binding::recorded_serial(state);
    assert_eq!(read, Ok(Some(SERIAL.to_owned())), "an earlier boot");

    let why = "the mappings record: a stored instance ID that is empty or malformed";
    let refused = Err(why.to_owned());
    for instance in ["", "i-xyz", "i-0123456789ABCDEF0", "0123456789abcdef0"] {
        Record::sample().write(&scratch.anchored());
        restated(&path, "instance", instance);
        let before = std::fs::read(&path).unwrap();
        assert_eq!(
            super::binding::recorded_serial(state),
            refused,
            "{instance:?}"
        );
        assert_eq!(binder.recorded_serial(), refused, "{instance:?}");
        let held = super::exercise::serial_held(state, &base);
        assert_eq!(
            held.as_ref().map_err(String::as_str),
            Err(why),
            "{instance:?}"
        );
        assert_eq!(std::fs::read(&path).unwrap(), before, "{instance:?}");
    }
    Record::sample().write(&scratch.anchored());
    restated(&path, "instance", "i-0123456789abcdef1");
    let read = super::binding::recorded_serial(state);
    assert_eq!(read, Ok(Some(SERIAL.to_owned())), "another host's instance");
}

pub(crate) fn restated(path: &std::path::Path, field: &str, value: &str) {
    let text = std::fs::read_to_string(path).unwrap();
    let own = |line: &str| line.split_once('=').is_some_and(|(name, _)| name == field);
    let stood: Vec<&str> = text.lines().filter(|line| own(line)).collect();
    let restated = format!("{field}={value}");
    assert_eq!(stood.len(), 1, "{field}: {text}");
    assert_ne!(stood[0], restated, "{field}");
    let lines = text.lines().map(|line| match own(line) {
        true => restated.as_str(),
        false => line,
    });
    let lines: Vec<&str> = lines.collect();
    std::fs::write(path, format!("{}\n", lines.join("\n"))).unwrap();
}

#[test]
fn a_handoff_copy_replaced_or_removed_ahead_of_the_product_s_read_keeps_the_record_and_restores_nothing_by_the_copy()
 {
    #[derive(Clone, Copy)]
    enum Swap {
        Directory,
        Copy,
        Fields(&'static [(&'static str, &'static str)]),
    }
    let _quiet = spawn_quiet();
    let elsewhere = "release: override failed: the write names another address than the record's";
    let unfit = "release: override failed: the override does not fit the driver link of the recorded address";
    let forged = match include_str!("binding.rs") == include_str!("binding_start.rs") {
        true => unfit,
        false => "release: Mappings(Format(\"original_driver\"))",
    };
    let rows = [
        (
            "the directory removed",
            Swap::Directory,
            "release: Lock(",
            "nvme",
        ),
        ("the copy removed", Swap::Copy, "release: Mappings(", "nvme"),
        (
            "another address",
            Swap::Fields(&[("nvme.bdf", OTHER_BDF)]),
            elsewhere,
            "nvme",
        ),
        (
            "another address under the recorded address as its override",
            Swap::Fields(&[("nvme.bdf", OTHER_BDF), ("nvme.original_override", BDF)]),
            elsewhere,
            "nvme",
        ),
        (
            "another override",
            Swap::Fields(&[("nvme.original_override", "pci-stub")]),
            unfit,
            "nvme",
        ),
        (
            "another original driver, which holds the function",
            Swap::Fields(&[("nvme.original_driver", "uio_pci_generic")]),
            forged,
            "uio_pci_generic",
        ),
        (
            "another original driver, which holds the function, with the kernel driver's name as its override",
            Swap::Fields(&[
                ("nvme.original_driver", "uio_pci_generic"),
                ("nvme.original_override", "nvme"),
            ]),
            forged,
            "uio_pci_generic",
        ),
    ];
    for (row, swap, why, driver) in rows {
        let bound = Bound::on(driver);
        let (handoff, binder) = (bound.state.join(HANDOFF), bound.binder());
        let aside = bound.scratch.path().join("aside");
        let staged = mappings_path(&aside);
        if let Swap::Fields(fields) = swap {
            std::fs::create_dir(bound.held_at(&aside)).unwrap();
            bound.mappings.write(&bound.held_at(&aside));
            for (field, value) in fields {
                restated(&mappings_path(&bound.held_at(&aside)), field, value);
            }
        }
        let links = [&bound.restored, &bound.untouched].map(|path| path.with_file_name("driver"));
        let stood = || {
            let links = links.each_ref().map(|link| std::fs::read_link(link).ok());
            (bound.record(), listing(&bound.state), links)
        };
        let before = stood();
        let mut pending = true;
        let swapped = move |step: RecordStep| {
            let copy = mappings_path(&handoff);
            if pending && step == RecordStep::DirectorySync && copy.exists() {
                match swap {
                    Swap::Directory => std::fs::remove_dir_all(&handoff).unwrap(),
                    Swap::Copy => std::fs::remove_file(&copy).unwrap(),
                    Swap::Fields(_) => std::fs::rename(&staged, &copy).unwrap(),
                }
                pending = false;
            }
        };
        let release = || freed(|| binder.release(SERIAL, None, AMPLE));
        let (released, _) = scripted(Vec::new(), Box::new(swapped), release);
        let refused = released.expect_err(row);
        assert!(refused.starts_with(why), "{row}: {refused}");
        assert_eq!(stood(), before, "{row}");
        assert_eq!(
            bound.overrides(),
            overrides(UNRESTORED, UNRESTORED),
            "{row}"
        );
        drop(locked(&bound.state));
        std::fs::remove_file(&links[0]).unwrap();
        symlink(bound.host.sys().join("bus/pci/drivers/nvme"), &links[0]).unwrap();
        let released = freed(|| binder.release(SERIAL, None, AMPLE));
        assert_eq!(released.as_ref(), Ok(&bound.recorded), "{row}");
        assert_eq!(bound.record(), None, "{row}");
        assert_eq!(bound.overrides(), overrides(RESTORED, UNRESTORED), "{row}");
        drop(locked(&bound.state));
    }

    let moved = Bound::on("vfio-pci");
    let record = moved.record();
    let refused = through_a_release_from_vfio(&moved, "pci-stub").unwrap_err();
    assert_eq!(refused.kind(), io::ErrorKind::InvalidData);
    assert_eq!(format!("release: override failed: {refused}"), unfit);
    assert_eq!(moved.overrides(), overrides(RESTORED, UNRESTORED));
    let link = std::fs::read_link(moved.restored.with_file_name("driver")).unwrap();
    assert_eq!(link.file_name(), Some("nvme".as_ref()));
    assert!(record.is_some() && moved.record() == record);
}

#[test]
fn a_record_whose_serial_names_another_volume_than_its_volume_id_is_refused_at_every_step() {
    let _quiet = spawn_quiet();
    let Some(forged) = Record::sample().restated(OTHER_SERIAL) else {
        return;
    };
    let refusal = "the mappings file records a serial of another volume ID".to_owned();
    for check in [Check::Current, Check::Boot] {
        assert_eq!(forged.standing(check), Err(refusal.clone()));
    }
    let bound = Bound::on("nvme");
    let forged = bound.mappings.restated(OTHER_SERIAL).unwrap();
    forged.write(&bound.held());
    let before = (bound.record(), listing(&bound.state));
    let inputs = named(&inputs(&bound.state), "nvme2n1");
    let lock = locked(&bound.state);
    assert_eq!(held(&lock, forged.pair()), Err(refusal.clone()));
    let unattached = admitted_volume(&lock, forged.pair(), OTHER_SERIAL, None);
    assert_eq!(unattached, Err(Refused::new("mappings")));
    assert_eq!(
        probed(&inputs.base(), &bound.host, &lock),
        Err(refusal.clone())
    );
    drop(lock);
    let binder = bound.binder();
    for serial in [SERIAL, OTHER_SERIAL] {
        let unreleased = freed(|| binder.release(serial, None, AMPLE));
        let unadmitted = "release: the mappings file: mappings".to_owned();
        assert_eq!(unreleased, Err(unadmitted), "{serial}");
    }
    assert_eq!((bound.record(), listing(&bound.state)), before);
    assert_eq!(bound.overrides(), overrides(UNRESTORED, UNRESTORED));

    let later = made_host(bound.scratch.path(), forged.pair().0, BOOT);
    assert_ne!(forged.pair().1, BOOT);
    let lock = locked(&bound.state);
    assert_eq!(probed(&inputs.base(), &later, &lock), Err(refusal));
    drop(lock);
    assert_eq!((bound.record(), listing(&bound.state)), before);
}

/// A valid boot ID from another boot marks the record stale and permits `RemoveThenBind` on the kernel driver. An empty or malformed ID invalidates the record: read, probe, admission, and release reject it and preserve the record bytes, state directory listing, driver link, and both overrides.
#[test]
fn a_record_of_a_malformed_or_empty_boot_id_is_refused_and_stands_with_its_volume_unmoved() {
    let _quiet = spawn_quiet();
    let bound = Bound::on("nvme");
    let pair = bound.mappings.pair();
    let base = named(&inputs(&bound.state), "nvme1n1").base();
    let binder = bound.binder();
    let link = bound.restored.with_file_name("driver");
    let unmoved = || {
        let driver = std::fs::read_link(&link).unwrap();
        let state = (bound.record(), listing(&bound.state));
        (state, driver, bound.overrides())
    };
    let damaged = [
        "",
        "6f2a9a1c-0000-4000-8000-00000000000",
        "6F2A9A1C-0000-4000-8000-000000000009",
        "6f2a9a1c000040008000000000000009",
    ];
    for boot in damaged {
        bound.mappings.write(&bound.held());
        rebooted(&bound.held(), boot);
        let before = unmoved();
        let lock = locked(&bound.state);
        let unread = held(&lock, pair).unwrap_err();
        let unformed = "the mappings file: a stored boot ID that is empty or malformed";
        assert_eq!(unread, unformed, "{boot:?}");
        assert_eq!(probed(&base, &bound.host, &lock), Err(unread), "{boot:?}");
        let admitted = admitted_volume(&lock, pair, SERIAL, None);
        assert_eq!(admitted, Err(Refused::new("mappings")), "{boot:?}");
        drop(lock);
        let released = freed(|| binder.release(SERIAL, None, AMPLE));
        let refused = "release: the mappings file: mappings".to_owned();
        assert_eq!(released, Err(refused), "{boot:?}");
        assert_eq!(unmoved(), before, "{boot:?}");
    }
    bound.mappings.write(&bound.held());
    rebooted(&bound.held(), "6f2a9a1c-0000-4000-8000-000000000009");
    let lock = locked(&bound.state);
    assert!(matches!(held(&lock, pair), Ok(Some((_, false)))));
    let step = probed(&base, &bound.host, &lock).map(|device| device.step);
    assert_eq!(step, Ok(Binding::RemoveThenBind));
}

#[test]
fn a_release_leaves_the_override_of_a_controller_on_the_kernel_driver_that_is_not_the_recorded_volume()
 {
    let _quiet = spawn_quiet();
    let padded = |serial: &str| format!("{serial:<20}\n");
    let (first, second) = ("class/nvme/nvme1/serial", "class/nvme/nvme2/serial");
    let held_back = "release: override failed: the recorded address holds another volume";
    let elsewhere = "release: the admitted serial resolves at another address or namespace";
    let twice = "release: the admitted serial: Duplicate";
    let rows = [
        (
            "another volume",
            held_back,
            vec![(first, padded(THIRD_SERIAL))],
        ),
        (
            "the volume elsewhere",
            elsewhere,
            vec![(first, padded(OTHER_SERIAL)), (second, padded(SERIAL))],
        ),
        ("two controllers", twice, vec![(second, padded(SERIAL))]),
        (
            "another number",
            elsewhere,
            vec![("class/nvme/nvme1/nvme1n1/nsid", "2\n".to_owned())],
        ),
        (
            "another size",
            elsewhere,
            vec![("class/nvme/nvme1/nvme1n1/size", "8\n".to_owned())],
        ),
    ];
    for (row, why, attributes) in rows {
        let bound = Bound::on("nvme");
        let binder = bound.binder();
        let sys = bound.host.sys();
        let kept: Vec<(PathBuf, String)> = (attributes.iter())
            .map(|(path, _)| {
                let path = sys.join(path);
                let text = std::fs::read_to_string(&path).unwrap();
                (path, text)
            })
            .collect();
        for (path, text) in &attributes {
            std::fs::write(sys.join(path), text).unwrap();
        }
        let before = (bound.record(), listing(&bound.state));
        let refused = freed(|| binder.release(SERIAL, Some(&bound.recorded), AMPLE)).unwrap_err();
        assert!(refused.starts_with(why), "{row}: {refused}");
        assert_eq!((bound.record(), listing(&bound.state)), before, "{row}");
        let unwritten = overrides(UNRESTORED, UNRESTORED);
        assert_eq!(bound.overrides(), unwritten, "{row}");
        drop(locked(&bound.state));

        for (path, text) in kept {
            std::fs::write(path, text).unwrap();
        }
        let released = freed(|| binder.release(SERIAL, Some(&bound.recorded), AMPLE));
        assert_eq!(released.as_ref(), Ok(&bound.recorded), "{row}");
        assert_eq!(bound.overrides(), overrides(RESTORED, UNRESTORED));
        assert_eq!(bound.record(), None, "{row}");
    }
}

/// When the recorded PCI function uses `vfio-pci` or is unbound, a conflicting address, zero namespaces, or duplicate controllers block release and preserve the record bytes, state directory entries, driver links, and driver overrides. With no controller listed for the serial (`NotFound`), release proceeds to the VFIO group check or driver restoration, respectively.
#[test]
fn a_release_is_refused_where_the_admitted_serial_shows_at_another_address_than_the_record_s() {
    let _quiet = spawn_quiet();
    for driver in [Some("vfio-pci"), None] {
        let bound = Bound::on(driver.unwrap_or("nvme"));
        let binder = bound.binder();
        let links = [&bound.restored, &bound.untouched].map(|path| path.with_file_name("driver"));
        if driver.is_none() {
            std::fs::remove_file(&links[0]).unwrap();
        }
        let class = bound.host.sys().join("class/nvme");
        std::fs::remove_dir_all(class.join("nvme1")).unwrap();
        stated(&bound.host, "nvme2", SERIAL);
        let shown = bound.host.resolved(SERIAL).unwrap();
        assert_eq!(shown.bdf(), OTHER_BDF);
        let stood = || {
            let links = links.each_ref().map(|link| std::fs::read_link(link).ok());
            let state = (bound.record(), listing(&bound.state));
            (state, links, bound.overrides())
        };
        let refused_as = |why: &str| {
            let before = stood();
            for whole in [None, Some(&bound.recorded)] {
                let released = freed(|| binder.release(SERIAL, whole, AMPLE));
                assert_eq!(released, Err(why.to_owned()), "{driver:?}");
                assert_eq!(stood(), before, "{driver:?}: {why}");
            }
        };
        let before = stood();
        refused_as("release: the admitted serial resolves at another address or namespace");
        let kept = bound.host.sys().join("kept");
        std::fs::rename(class.join("nvme2/nvme2n1"), &kept).unwrap();
        refused_as("release: the admitted serial: Namespaces(0)");
        std::fs::rename(&kept, class.join("nvme2/nvme2n1")).unwrap();
        planted(&bound.host, "nvme3", "0000:00:1d.0", SERIAL, EBS);
        refused_as("release: the admitted serial: Duplicate");
        std::fs::remove_dir_all(class.join("nvme3")).unwrap();
        if include_str!("binding.rs") != include_str!("binding_start.rs") {
            let aside = bound.host.sys().join("aside");
            std::fs::rename(&class, &aside).unwrap();
            std::fs::write(&class, "").unwrap();
            refused_as("release: the admitted serial: Unverifiable(\"controllers\")");
            std::fs::remove_file(&class).unwrap();
            std::fs::rename(&aside, &class).unwrap();
        }

        std::fs::remove_dir_all(class.join("nvme2")).unwrap();
        assert_eq!(bound.host.resolved(SERIAL), Err("NotFound".to_owned()));
        let refused = freed(|| binder.release(SERIAL, Some(&bound.recorded), AMPLE)).unwrap_err();
        let unfit = "release: override failed: the override does not fit the driver link of the recorded address";
        let (reached, restored) = match driver {
            Some(_) => ("release: VfioGroup(", UNRESTORED),
            None => (unfit, "nvme"),
        };
        assert!(refused.starts_with(reached), "{driver:?}: {refused}");
        let after = stood();
        assert_eq!(after.0, before.0, "{driver:?}");
        assert_eq!(after.2, overrides(restored, UNRESTORED), "{driver:?}");
    }
}

#[test]
fn a_release_writes_the_admitted_record_s_saved_override_and_its_guard_passes_no_other_value() {
    let _quiet = spawn_quiet();
    let bound = Bound::on("nvme");
    restated(
        &mappings_path(&bound.held()),
        "nvme.original_override",
        "pci-stub",
    );
    let lock = locked(&bound.state);
    let (saved, current) = held(&lock, bound.mappings.pair()).unwrap().unwrap();
    assert!(current && saved != bound.recorded);
    drop(lock);
    let guard = Restoring::of(&bound.host, &saved, AMPLE);
    for value in [RESTORED, "nvme", "pci-stubs"] {
        let refused = guard.written(&bound.restored, value).unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{value:?}");
        assert_eq!(
            bound.overrides(),
            overrides(UNRESTORED, UNRESTORED),
            "{value:?}"
        );
    }
    let binder = bound.binder();
    let released = freed(|| binder.release(SERIAL, None, AMPLE));
    assert_eq!(released.as_ref(), Ok(&saved));
    assert_eq!(bound.record(), None);
    assert_eq!(bound.overrides(), overrides("pci-stub", UNRESTORED));
    drop(locked(&bound.state));
}

fn through_a_release_from_vfio(moved: &Bound, last: &str) -> io::Result<()> {
    let guard = bound_by(moved, SysfsKernel, AMPLE);
    assert_eq!(moved.overrides(), overrides("nvme", UNRESTORED));
    guard.written(&moved.restored, last)
}

fn unbound_by_its_guard<'m, K: Kernel>(
    moved: &'m Bound,
    kernel: K,
    left: Left<'m>,
) -> (Restoring<'m, K>, PathBuf, PathBuf) {
    let drivers = moved.host.sys().join("bus/pci/drivers");
    let link = moved.restored.with_file_name("driver");
    let guard = Restoring::through(&moved.host, &moved.recorded, kernel, left);
    let unbind = drivers.join("vfio-pci/unbind");
    guard.written(&unbind, moved.recorded.bdf()).unwrap();
    std::fs::remove_file(&link).unwrap();
    (guard, link, drivers.join("nvme/bind"))
}

fn bound_by<'m, K: Kernel>(moved: &'m Bound, kernel: K, left: Left<'m>) -> Restoring<'m, K> {
    let (guard, link, bind) = unbound_by_its_guard(moved, kernel, left);
    guard.written(&moved.restored, "nvme").unwrap();
    guard.written(&bind, moved.recorded.bdf()).unwrap();
    symlink("../../../../bus/pci/drivers/nvme", &link).unwrap();
    guard
}

/// After its own `vfio-pci` unbind, the guard rejects `pci-stub` and restores by the admitted record only while the `driver` link is absent and its bind is pending. The guard writes the saved override only after the link identifies `nvme`. In the first row the FIFO reader creates the link before it opens `nvme/bind`, so the guard sees `nvme` when its bind write returns.
#[test]
fn a_driver_substituted_behind_the_guard_s_own_unbind_is_refused_behind_the_admitted_record_s_restore()
 {
    let unfit = "the override does not fit the driver link of the recorded address";
    let untaken = format!(
        "{unfit}; the kernel driver's bind behind the guard's unbind does not show on the driver link, and the saved override stays unwritten"
    );
    let unshown = format!(
        "{unfit}; the recorded address does not show the admitted volume inside the 100 ms its caller had left behind the release's own bind, in 100 ms of waiting: the last read answered no controller of the admitted serial, and the saved override stays unwritten"
    );
    let refusal = |refused: io::Error| (refused.kind(), refused.to_string());
    let unfit = (io::ErrorKind::InvalidData, unfit.to_owned());
    let absent = |path: &PathBuf| {
        let read = std::fs::symlink_metadata(path).map(drop);
        read.map_err(|error| error.kind()) == Err(io::ErrorKind::NotFound)
    };

    let moved = Bound::on("vfio-pci");
    let (record, bdf) = (moved.record(), moved.recorded.bdf());
    let (guard, link, _) = unbound_by_its_guard(&moved, SysfsKernel, AMPLE);
    let (refused, taken) = beside_a_kernel_bind(&moved, || {
        guard.written(&moved.restored, "pci-stub").unwrap_err()
    });
    assert_eq!(refusal(refused), unfit);
    assert_eq!(taken.as_deref(), Some(bdf), "the bind's one write");
    let shown = std::fs::read_link(&link).unwrap();
    assert_eq!(shown.file_name(), Some("nvme".as_ref()));
    assert_eq!(moved.overrides(), overrides(RESTORED, UNRESTORED));
    assert!(record.is_some() && moved.record() == record);

    let moved = Bound::on("vfio-pci");
    stated(&moved.host, "nvme1", THIRD_SERIAL);
    let (record, bdf) = (moved.record(), moved.recorded.bdf());
    let counted = Settled::new(&|_| {}, &UNREAD);
    let (guard, link, _) = unbound_by_its_guard(&moved, &counted, BRIEF);
    let (refused, taken) = beside_a_kernel_bind(&moved, || {
        guard.written(&moved.restored, "pci-stub").unwrap_err()
    });
    assert_eq!(refusal(refused), (io::ErrorKind::InvalidData, unshown));
    assert_eq!(taken.as_deref(), Some(bdf), "the bind's one write");
    let shown = std::fs::read_link(&link).unwrap();
    assert_eq!(shown.file_name(), Some("nvme".as_ref()));
    assert_eq!(moved.overrides(), overrides("nvme", UNRESTORED));
    assert!(record.is_some() && moved.record() == record);

    let moved = Bound::on("vfio-pci");
    let (record, bdf) = (moved.record(), moved.recorded.bdf());
    let (guard, link, bind) = unbound_by_its_guard(&moved, SysfsKernel, AMPLE);
    let refused = guard.written(&moved.restored, "pci-stub").unwrap_err();
    assert_eq!(refusal(refused), (io::ErrorKind::InvalidData, untaken));
    assert_eq!(std::fs::read_to_string(&bind).unwrap(), bdf);
    assert!(absent(&link), "the bind does not show on the link");
    assert_eq!(moved.overrides(), overrides("nvme", UNRESTORED));
    assert!(record.is_some() && moved.record() == record);

    let moved = Bound::on("vfio-pci");
    let (guard, link, bind) = unbound_by_its_guard(&moved, SysfsKernel, AMPLE);
    guard.written(&moved.restored, "nvme").unwrap();
    guard.written(&bind, moved.recorded.bdf()).unwrap();
    std::fs::write(&bind, "").unwrap();
    let refused = guard.written(&moved.restored, RESTORED).unwrap_err();
    assert_eq!(refusal(refused), unfit, "behind the guard's own bind");
    assert_eq!(std::fs::read_to_string(&bind).unwrap(), "");
    assert!(absent(&link));
    assert_eq!(moved.overrides(), overrides("nvme", UNRESTORED));

    let moved = Bound::on("vfio-pci");
    let (guard, link, bind) = unbound_by_its_guard(&moved, SysfsKernel, AMPLE);
    std::fs::write(&link, "").unwrap();
    let refused = guard.written(&moved.restored, "pci-stub").unwrap_err();
    assert_eq!(refusal(refused), unfit, "a link that cannot be read");
    assert!(absent(&bind));
    assert_eq!(moved.overrides(), overrides(UNRESTORED, UNRESTORED));

    let moved = Bound::on("vfio-pci");
    let link = moved.restored.with_file_name("driver");
    let bind = moved.host.sys().join("bus/pci/drivers/nvme/bind");
    std::fs::remove_file(&link).unwrap();
    let guard = Restoring::of(&moved.host, &moved.recorded, AMPLE);
    let refused = guard.written(&moved.restored, "pci-stub").unwrap_err();
    assert_eq!(refusal(refused), unfit, "unbound ahead of the guard");
    assert!(absent(&bind) && absent(&link));
    assert_eq!(moved.overrides(), overrides(UNRESTORED, UNRESTORED));
}

#[test]
fn the_release_s_writes_reach_the_recorded_address_alone_and_its_override_takes_the_record_s_values()
 {
    let bound = Bound::on("nvme");
    let bdf = bound.recorded.bdf();
    let drivers = bound.host.sys().join("bus/pci/drivers");
    let (bind, unbind) = (drivers.join("nvme/bind"), drivers.join("vfio-pci/unbind"));
    stated(&bound.host, "nvme1", THIRD_SERIAL);

    let moved = Bound::on("vfio-pci");
    through_a_release_from_vfio(&moved, RESTORED).unwrap();
    assert_eq!(moved.overrides(), overrides(RESTORED, UNRESTORED));

    let counted = Settled::new(&|_| {}, &UNREAD);
    let found = Restoring::through(&bound.host, &bound.recorded, &counted, BRIEF);
    let refused = found.written(&bound.restored, "\n").unwrap_err();
    assert_eq!(refused.kind(), io::ErrorKind::InvalidData);
    let address = "the write names another address than the record's";
    let file = "the write names another control file than the release's two";
    let elsewhere = [
        (&bound.untouched, RESTORED, address),
        (&bound.untouched, bdf, address),
        (&bind, OTHER_BDF, address),
        (&unbind, OTHER_BDF, address),
        (&drivers.join("nvme/unbind"), bdf, file),
        (&drivers.join("vfio-pci/bind"), bdf, file),
    ];
    for (path, value, why) in elsewhere {
        let refused = found.written(path, value).unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::InvalidInput, "{path:?}");
        assert_eq!(refused.to_string(), why, "{path:?}");
        assert!(!path.exists() || path == &bound.untouched, "{path:?}");
    }
    assert!(found.written(&bound.restored, RESTORED).is_err());
    assert_eq!(bound.overrides(), overrides(UNRESTORED, UNRESTORED));
    std::fs::create_dir_all(unbind.parent().unwrap()).unwrap();
    found.written(&unbind, bdf).unwrap();
    assert_eq!(std::fs::read_to_string(&unbind).unwrap(), bdf);
    found.written(&bind, bdf).unwrap();
    assert_eq!(std::fs::read_to_string(&bind).unwrap(), bdf);
    let record = bound.record();
    let unfit = "the override does not fit the driver link of the recorded address";
    let unshown = "the recorded address does not show the admitted volume inside the 100 ms its caller had left behind the release's own bind, in 100 ms of waiting: the last read answered no controller of the admitted serial";
    let unwritten = format!("{unfit}; {unshown}, and the saved override stays unwritten");
    for (value, why) in [
        ("nvme", unwritten.as_str()),
        ("pci-stub", unwritten.as_str()),
        (UNRESTORED, unwritten.as_str()),
        (RESTORED, unshown),
    ] {
        let refused = found.written(&bound.restored, value).unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{value:?}");
        assert_eq!(refused.to_string(), why, "{value:?}");
        assert_eq!(
            bound.overrides(),
            overrides(UNRESTORED, UNRESTORED),
            "{value:?}"
        );
    }
    assert!(record.is_some() && bound.record() == record);
    let settles = counted.settles.get();
    assert_eq!(settles, 2, "the first refusal's two polls fill the 100 ms");

    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Link {
        Absent,
        On(&'static str),
        Unreadable,
    }
    let driver = bound.restored.with_file_name("driver");
    let states = [
        Link::On("vfio-pci"),
        Link::On("uio_pci_generic"),
        Link::Unreadable,
        Link::Absent,
    ];
    for standing in states {
        std::fs::write(&bound.restored, UNRESTORED).unwrap();
        std::fs::remove_file(&driver).unwrap();
        match standing {
            Link::Absent => {}
            Link::On(name) => {
                std::fs::create_dir_all(drivers.join(name)).unwrap();
                symlink(format!("../../../../bus/pci/drivers/{name}"), &driver).unwrap();
            }
            Link::Unreadable => std::fs::write(&driver, "").unwrap(),
        }
        let fresh = Restoring::of(&bound.host, &bound.recorded, AMPLE);
        let refused = |value: &str| {
            let row = format!("{standing:?} {value:?}");
            let refused = fresh.written(&bound.restored, value).expect_err(&row);
            assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{standing:?}");
            assert_eq!(refused.to_string(), unfit, "{standing:?} {value:?}");
        };
        [RESTORED, "pci-stub"].into_iter().for_each(refused);
        if standing != Link::Absent {
            refused("nvme");
        }
        assert_eq!(
            bound.overrides(),
            overrides(UNRESTORED, UNRESTORED),
            "{standing:?}"
        );
        if standing == Link::Absent {
            fresh.written(&bound.restored, "nvme").unwrap();
            assert_eq!(bound.overrides(), overrides("nvme", UNRESTORED));
            fresh.written(&bind, bdf).unwrap();
            ["nvme", RESTORED].into_iter().for_each(refused);
            assert_eq!(bound.overrides(), overrides("nvme", UNRESTORED));
            symlink("../../../../bus/pci/drivers/nvme", &driver).unwrap();
        }
    }
    std::fs::remove_file(&driver).unwrap();
    symlink("../../../../bus/pci/drivers/nvme", &driver).unwrap();
    let fresh = Restoring::of(&bound.host, &bound.recorded, AMPLE);
    assert!(fresh.written(&bound.restored, RESTORED).is_err());
    stated(&bound.host, "nvme1", SERIAL);
    fresh.written(&bound.restored, RESTORED).unwrap();
    assert_eq!(std::fs::read_to_string(&bound.restored).unwrap(), RESTORED);

    let another = "the recorded address holds another volume than the recorded one";
    let held_back = |row: &str| {
        std::fs::write(&bound.restored, UNRESTORED).unwrap();
        let found = Restoring::of(&bound.host, &bound.recorded, AMPLE);
        let refused = found.written(&bound.restored, RESTORED).expect_err(row);
        assert_eq!(refused.to_string(), another, "{row}");
        assert_eq!(
            bound.overrides(),
            overrides(UNRESTORED, UNRESTORED),
            "{row}"
        );
    };
    let namespace = bound.host.sys().join("class/nvme/nvme1/nvme1n1");
    for (attribute, other) in [("nsid", "2\n"), ("size", "8\n")] {
        let kept = std::fs::read_to_string(namespace.join(attribute)).unwrap();
        std::fs::write(namespace.join(attribute), other).unwrap();
        held_back(attribute);
        std::fs::write(namespace.join(attribute), kept).unwrap();
    }
    stated(&bound.host, "nvme1", THIRD_SERIAL);
    planted(&bound.host, "nvme3", "0000:00:1d.0", SERIAL, EBS);
    let shown = bound.host.resolved(SERIAL).unwrap();
    assert_eq!(shown.bdf(), "0000:00:1d.0");
    held_back("the serial at another address");
    std::fs::remove_dir_all(bound.host.sys().join("class/nvme/nvme3")).unwrap();
    stated(&bound.host, "nvme1", SERIAL);
    let found = Restoring::of(&bound.host, &bound.recorded, AMPLE);
    found.written(&bound.restored, RESTORED).unwrap();
    assert_eq!(bound.overrides(), overrides(RESTORED, UNRESTORED));
}

/// `UNREAD` supplies a zero-microsecond read offset for `Settled`.
static UNREAD: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub(crate) struct Settled<'s> {
    opened: std::time::Instant,
    waited: std::cell::Cell<std::time::Duration>,
    settles: std::cell::Cell<u32>,
    readings: std::cell::Cell<u32>,
    read_us: &'s std::sync::atomic::AtomicU64,
    settled: &'s dyn Fn(u32),
}

impl<'s> Settled<'s> {
    pub(crate) fn new(settled: &'s dyn Fn(u32), read_us: &'s std::sync::atomic::AtomicU64) -> Self {
        Self {
            opened: std::time::Instant::now(),
            waited: std::cell::Cell::new(std::time::Duration::ZERO),
            settles: std::cell::Cell::new(0),
            readings: std::cell::Cell::new(0),
            read_us,
            settled,
        }
    }
}

impl Kernel for &Settled<'_> {
    fn write(&self, path: &std::path::Path, value: &str) -> io::Result<()> {
        SysfsKernel.write(path, value)
    }

    fn start<'k>(&'k self, program: &str, args: &[&str]) -> io::Result<Box<dyn Started + 'k>> {
        SysfsKernel.start(program, args)
    }

    fn solicit(&self, netdev: &str, hop: std::net::Ipv4Addr) -> io::Result<()> {
        SysfsKernel.solicit(netdev, hop)
    }

    fn settle(&self, interval: std::time::Duration) {
        self.waited.set(self.waited.get().saturating_add(interval));
        self.settles.set(self.settles.get().saturating_add(1));
        (self.settled)(self.settles.get());
    }

    fn now(&self) -> std::time::Instant {
        let readings = self.readings.get().saturating_add(1);
        self.readings.set(readings);
        assert!(
            readings <= 1_000,
            "a wait with no end: {readings} readings of the clock"
        );
        let ordering = std::sync::atomic::Ordering::SeqCst;
        let read = std::time::Duration::from_micros(self.read_us.load(ordering));
        let since = self.waited.get().saturating_add(read);
        (self.opened.checked_add(since)).expect("a reading inside the clock's range")
    }

    fn open_group(&self, path: &std::path::Path) -> io::Result<std::fs::File> {
        SysfsKernel.open_group(path)
    }

    fn group_status(&self, group: &std::fs::File) -> io::Result<u32> {
        SysfsKernel.group_status(group)
    }

    super::binding::head_form! {
        fn start_listing<'k>(
            &'k self,
            program: &str,
            args: &[&str],
            stdout: Option<usize>,
        ) -> io::Result<Box<dyn Started + 'k>> {
            SysfsKernel.start_listing(program, args, stdout)
        }

        fn start_settled_listing<'k>(
            &'k self,
            program: &str,
            args: &[&str],
            census: Option<Box<super::binding::Census<'k>>>,
        ) -> io::Result<Box<dyn Started + 'k>> {
            SysfsKernel.start_settled_listing(program, args, census)
        }

        fn open_device(&self, node: &std::path::Path, claim: bool) -> io::Result<std::fs::File> {
            SysfsKernel.open_device(node, claim)
        }

        fn device_geometry(&self, device: &std::fs::File) -> io::Result<(u32, u64)> {
            SysfsKernel.device_geometry(device)
        }

        fn block_size(&self, device: &std::fs::File) -> io::Result<u32> {
            SysfsKernel.block_size(device)
        }

        fn set_block_size(&self, device: &std::fs::File, size: u32) -> io::Result<()> {
            SysfsKernel.set_block_size(device, size)
        }

        fn sync_device(&self, device: &std::fs::File) -> io::Result<()> {
            SysfsKernel.sync_device(device)
        }
    }
}

pub(crate) fn beside_a_kernel_bind<T>(
    bound: &Bound,
    act: impl FnOnce() -> T,
) -> (T, Option<String>) {
    beside_a_kernel_bind_told(bound, None, act)
}

fn beside_a_kernel_bind_told<T>(
    bound: &Bound,
    kept: Option<std::sync::mpsc::Sender<()>>,
    act: impl FnOnce() -> T,
) -> (T, Option<String>) {
    use std::io::Read;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};
    const CAPTURED: usize = 4096;
    struct Returned<'r>(&'r AtomicBool);
    impl Drop for Returned<'_> {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }
    let (restored, link) = (&bound.restored, bound.restored.with_file_name("driver"));
    let bind = bound.host.sys().join("bus/pci/drivers/nvme/bind");
    fifo(&bind);
    let returned = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let kernel = scope.spawn(|| {
            let began = Instant::now();
            let ended =
                || returned.load(Ordering::SeqCst) || began.elapsed() > Duration::from_secs(60);
            let named = || std::fs::read_to_string(restored).is_ok_and(|held| held == "nvme");
            while !named() && !ended() {
                std::thread::sleep(Duration::from_millis(1));
            }
            let linked = match named() {
                true => symlink("../../../../bus/pci/drivers/nvme", &link),
                false => Ok(()),
            };
            let mut fifo = opened_or_ended(&bind);
            let (mut kept, mut taken, mut failed) = (kept, Vec::new(), None);
            let mut overflowed = false;
            loop {
                let last = returned.load(Ordering::SeqCst);
                let mut chunk = [0u8; 64];
                match fifo.read(&mut chunk) {
                    Ok(0) if last => break,
                    Ok(0) if !taken.is_empty() => {
                        if let Some(kept) = kept.take() {
                            kept.send(()).ok();
                        }
                    }
                    Ok(read) if taken.len().saturating_add(read) > CAPTURED => {
                        overflowed = true;
                        if last {
                            break;
                        }
                    }
                    Ok(read) => taken.extend_from_slice(&chunk[..read]),
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock && last => break,
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                    Err(error) => {
                        failed.get_or_insert(error);
                        if last {
                            break;
                        }
                    }
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            let unlinked = |error: io::Error| {
                let kind = error.kind();
                format!("the driver link to the kernel driver: {kind:?}")
            };
            linked.map_err(unlinked)?;
            if let Some(error) = failed {
                return Err(format!("the bind file's read: {error}"));
            }
            if overflowed {
                return Err(format!("the bind file took more than {CAPTURED} bytes"));
            }
            match String::from_utf8(taken) {
                Ok(taken) => Ok(Some(taken).filter(|taken| !taken.is_empty())),
                Err(error) => Err(format!("the bind file's bytes are invalid UTF-8: {error}")),
            }
        });
        let acted = {
            let _returned = Returned(&returned);
            act()
        };
        let taken = kernel.join();
        let taken = taken.unwrap_or_else(|unwound| std::panic::resume_unwind(unwound));
        (acted, taken.unwrap_or_else(|why| panic!("{why}")))
    })
}

fn opened_or_ended(bind: &std::path::Path) -> std::fs::File {
    use std::os::unix::fs::OpenOptionsExt;
    use std::time::{Duration, Instant};
    let began = Instant::now();
    loop {
        let mut open = std::fs::OpenOptions::new();
        match open.read(true).custom_flags(libc::O_NONBLOCK).open(bind) {
            Ok(fifo) => return fifo,
            Err(error) if began.elapsed() >= Duration::from_secs(1) => {
                use std::io::Write;
                let bind = bind.display();
                let _ = writeln!(
                    io::stderr(),
                    "the reader of {bind} could not open it: {error}"
                );
                std::process::abort();
            }
            Err(_) => std::thread::sleep(Duration::from_millis(10)),
        }
    }
}

fn writer_of(path: &std::path::Path) -> std::fs::File {
    writer_within(path, std::time::Duration::from_secs(10))
}

fn writer_within(path: &std::path::Path, bound: std::time::Duration) -> std::fs::File {
    use std::os::unix::fs::OpenOptionsExt;
    use std::time::Instant;
    let began = Instant::now();
    loop {
        let mut open = std::fs::OpenOptions::new();
        match open.write(true).custom_flags(libc::O_NONBLOCK).open(path) {
            Ok(writer) => {
                use std::os::unix::fs::FileTypeExt;
                let kind = writer.metadata().map(|held| held.file_type().is_fifo());
                assert!(kind.is_ok_and(|fifo| fifo), "{} is no FIFO", path.display());
                return writer;
            }
            Err(error) if error.raw_os_error() == Some(libc::ENXIO) && began.elapsed() < bound => {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            Err(error) => {
                use std::io::Write;
                let path = path.display();
                let _ = match error.raw_os_error() {
                    Some(libc::ENXIO) => {
                        writeln!(io::stderr(), "no reader opened {path} within {bound:?}")
                    }
                    _ => writeln!(
                        io::stderr(),
                        "the writer of {path} could not open it: {error}"
                    ),
                };
                std::process::abort();
            }
        }
    }
}

fn replaced(path: &std::path::Path, text: &str) -> io::Result<()> {
    let staged = path.with_file_name("replaced.staged");
    super::owner_tests::put(&staged, text.as_bytes())?;
    std::fs::rename(&staged, path)
}

#[test]
fn the_bind_file_s_reader_holds_its_descriptor_until_its_act_ends_and_takes_each_bind_write() {
    const ID: &str = concat!(
        "storage::device::spdk::hardware_tests::cell::binding_tests::",
        "the_bind_file_s_reader_holds_its_descriptor_until_its_act_ends_and_takes_each_bind_write",
    );
    super::tools_tests::in_a_child_this_process_reaps(ID, bind_reader_rows);
}

fn bind_reader_rows() {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    use std::time::Duration;
    let unbound = || {
        let bound = Bound::on("vfio-pci");
        std::fs::remove_file(bound.restored.with_file_name("driver")).unwrap();
        let bind = bound.host.sys().join("bus/pci/drivers/nvme/bind");
        (bound, bind)
    };

    let (bound, bind) = unbound();
    let bdf = bound.recorded.bdf();
    let (kept, told) = std::sync::mpsc::channel();
    let (second, taken) = beside_a_kernel_bind_told(&bound, Some(kept), || {
        std::fs::write(&bound.restored, "nvme").unwrap();
        std::fs::write(&bind, bdf).unwrap();
        let told = told.recv_timeout(Duration::from_secs(10));
        let told = told.map_err(|error| io::Error::other(format!("the reader's message: {error}")));
        let mut again = std::fs::OpenOptions::new();
        let again =
            told.and_then(|()| again.write(true).custom_flags(libc::O_NONBLOCK).open(&bind));
        again.and_then(|mut file| file.write_all(OTHER_BDF.as_bytes()))
    });
    let row = "a bind write behind the reader's read of the first writer's close finds the reader";
    assert!(second.is_ok(), "{row}: {second:?}");
    assert_eq!(taken, Some(format!("{bdf}{OTHER_BDF}")), "{row}");
    let shown = std::fs::read_link(bound.restored.with_file_name("driver")).unwrap();
    assert_eq!(shown.file_name(), Some("nvme".as_ref()));

    let (bound, _) = unbound();
    let named = || std::fs::write(&bound.restored, "nvme").unwrap();
    let ((), taken) = beside_a_kernel_bind(&bound, named);
    assert_eq!(taken, None, "an act that writes no bind");

    let failed = |act: &dyn Fn(&Bound, &std::path::Path), row: &str| {
        let (bound, bind) = unbound();
        let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            beside_a_kernel_bind(&bound, || act(&bound, &bind))
        }));
        let failed = failed.expect_err(row);
        let failed = failed.downcast_ref::<String>().cloned();
        failed.unwrap_or_else(|| panic!("{row}: the helper's own words"))
    };
    let unreadable = failed(
        &|bound, bind| {
            std::fs::write(&bound.restored, "nvme").unwrap();
            std::fs::write(bind, [0xff, 0xfe]).unwrap();
        },
        "a bind write of invalid UTF-8",
    );
    let words = "the bind file's bytes are invalid UTF-8: ";
    assert!(unreadable.starts_with(words), "{unreadable}");
    let overflowed = failed(
        &|bound, bind| {
            std::fs::write(&bound.restored, "nvme").unwrap();
            std::fs::write(bind, [b'0'; 8192]).unwrap();
        },
        "a bind write past the capture's bound",
    );
    assert_eq!(overflowed, "the bind file took more than 4096 bytes");
    let past = failed(
        &|bound, bind| {
            std::fs::write(&bound.restored, "nvme").unwrap();
            std::fs::write(bind, [b'0'; 4097]).unwrap();
        },
        "a bind write one byte past the capture's bound",
    );
    assert_eq!(past, overflowed);
    let (bound, bind) = unbound();
    let ((), taken) = beside_a_kernel_bind(&bound, || {
        std::fs::write(&bound.restored, "nvme").unwrap();
        std::fs::write(&bind, [b'0'; 4096]).unwrap();
    });
    let whole = "0".repeat(4096);
    assert_eq!(taken, Some(whole), "a bind write at the capture's bound");
    let unread = failed(
        &|_, bind| {
            std::fs::remove_file(bind).unwrap();
            std::fs::create_dir(bind).unwrap();
        },
        "a bind file that the act makes a directory",
    );
    let directory = io::Error::from_raw_os_error(libc::EISDIR);
    assert_eq!(unread, format!("the bind file's read: {directory}"));

    struct Unwound;
    let ended_within = |linked: bool| {
        let (began, begin) = std::sync::mpsc::channel();
        let (ended, end) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            let bound = Bound::on("vfio-pci");
            let bind = bound.host.sys().join("bus/pci/drivers/nvme/bind");
            if !linked {
                std::fs::remove_file(bound.restored.with_file_name("driver")).unwrap();
            }
            let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                beside_a_kernel_bind(&bound, || {
                    began.send(()).unwrap();
                    if !linked {
                        std::panic::panic_any(Unwound);
                    }
                    std::fs::write(&bound.restored, "nvme").unwrap();
                    std::fs::write(&bind, bound.recorded.bdf()).unwrap();
                })
            }));
            ended.send((bound, unwound.err())).unwrap();
        });
        let begun = begin.recv_timeout(Duration::from_secs(30));
        assert_eq!(begun, Ok(()), "{linked}: the act starts");
        let (bound, unwound) = (end.recv_timeout(Duration::from_secs(30)))
            .unwrap_or_else(|_| panic!("{linked}: the helper's call ends within 30 s of its act"));
        drop(bound);
        worker.join().unwrap();
        unwound.unwrap_or_else(|| panic!("{linked}: the helper's call unwinds"))
    };
    let unwound = ended_within(false);
    assert!(
        unwound.is::<Unwound>(),
        "the act's own unwind ends the reader"
    );
    let refused = ended_within(true);
    let refused = refused.downcast_ref::<String>().map(String::as_str);
    assert_eq!(
        refused,
        Some("the driver link to the kernel driver: AlreadyExists"),
        "a driver link left in place fails the helper behind its act"
    );
}

#[test]
fn a_writer_of_a_path_that_holds_no_fifo_panics_with_the_path() {
    let scratch = Scratch::new();
    let regular = scratch.path().join("regular");
    super::owner_tests::put(&regular, b"").unwrap();
    let opened = std::panic::catch_unwind(|| writer_of(&regular));
    let opened = opened.expect_err("a writer of a regular file");
    let opened = opened.downcast_ref::<String>().map(String::as_str);
    let words = format!("{} is no FIFO", regular.display());
    assert_eq!(opened, Some(words.as_str()), "a writer of a regular file");
}

pub(crate) const UNREAD_WRITER: &str = concat!(
    "storage::device::spdk::hardware_tests::cell::binding_tests::",
    "a_writer_of_a_fifo_that_no_reader_opens_ends_its_process_and_leaves_the_fifo",
);

#[test]
fn a_writer_of_a_fifo_that_no_reader_opens_ends_its_process_and_leaves_the_fifo() {
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    use std::os::unix::process::ExitStatusExt;
    use std::time::{Duration, Instant};
    const UNREAD: &str = "KESTRIKE_CELL_CASE_UNREAD_FIFO";
    const BOUND_MS: &str = "KESTRIKE_CELL_CASE_UNREAD_FIFO_BOUND_MS";
    const LONG_MS: u64 = 1000 * super::commands_tests::CHILD_LIMIT_S;
    if let Some(unread) = std::env::var_os(UNREAD) {
        super::tools_tests::coreless();
        let bound = std::env::var(BOUND_MS).unwrap().parse().unwrap();
        writer_within(std::path::Path::new(&unread), Duration::from_millis(bound));
        return;
    }
    assert_eq!(super::tools::children_awaited(), Ok(()));
    let scratch = Scratch::new();
    let (unread, missing) = (
        scratch.path().join("unread"),
        scratch.path().join("missing"),
    );
    let directory = scratch.path().join("directory");
    fifo(&unread);
    std::fs::create_dir(&directory).unwrap();
    let standing = || {
        let held = std::fs::symlink_metadata(&unread).unwrap();
        (held.file_type().is_fifo(), held.ino())
    };
    let stood = standing();
    let refused = |code: i32| io::Error::from_raw_os_error(code);
    let unopened = |path: &std::path::Path, code: i32| {
        let (path, error) = (path.display(), refused(code));
        format!("the writer of {path} could not open it: {error}")
    };
    let rows = [
        (
            &unread,
            0,
            format!("no reader opened {} within 0ns", unread.display()),
        ),
        (
            &unread,
            300,
            format!("no reader opened {} within 300ms", unread.display()),
        ),
        (&missing, LONG_MS, unopened(&missing, libc::ENOENT)),
        (&directory, LONG_MS, unopened(&directory, libc::EISDIR)),
    ];
    for (row, (path, bound_ms, words)) in rows.into_iter().enumerate() {
        let said = scratch.path().join(format!("stderr.{row}"));
        let began = Instant::now();
        let status = super::commands_tests::child_of(UNREAD_WRITER, |child| {
            let stream = std::fs::File::create_new(&said).unwrap();
            child.env(UNREAD, path).env(BOUND_MS, bound_ms.to_string());
            child.stderr(stream);
        });
        let spent = began.elapsed();
        let said = std::fs::read_to_string(&said).unwrap();
        assert_eq!(status.signal(), Some(libc::SIGABRT), "{status}: {said}");
        assert!(
            !status.core_dumped(),
            "{status}: the child's abort dumped core"
        );
        assert!(said.lines().any(|line| line == words), "{words}: {said}");
        let waited = spent >= Duration::from_millis(bound_ms % LONG_MS);
        assert!(
            waited,
            "{words}: the child ended {spent:?} behind its start"
        );
        assert_eq!(standing(), stood, "{words}: the FIFO the case made stands");
    }
    let mut left: Vec<_> = std::fs::read_dir(scratch.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    left.sort();
    let made = [
        "directory",
        "stderr.0",
        "stderr.1",
        "stderr.2",
        "stderr.3",
        "unread",
    ];
    assert_eq!(left, made, "the writer makes no file");
}

#[test]
fn the_release_s_override_behind_its_own_bind_passes_once_the_admitted_serial_shows_at_the_recorded_address()
 {
    use std::time::Duration;
    let moved = Bound::on("vfio-pci");
    through_a_release_from_vfio(&moved, RESTORED).unwrap();
    assert_eq!(moved.overrides(), overrides(RESTORED, UNRESTORED));

    let clock = || Some(1);
    let parting = ReadDeadline {
        end: 0,
        clock: &clock,
    };
    let lefts: [(Left<'_>, &str); 3] = [
        (&|| Duration::ZERO, "no time"),
        (&|| Duration::MAX, "a time the clock cannot add"),
        (&parting, "a parting whose end has passed"),
    ];
    for (left, row) in lefts {
        let counted = Settled::new(&|_| {}, &UNREAD);
        let moved = Bound::on("vfio-pci");
        let guard = bound_by(&moved, &counted, left);
        let written = guard.written(&moved.restored, RESTORED);
        assert!(written.is_ok(), "{row}: {written:?}");
        assert_eq!(moved.overrides(), overrides(RESTORED, UNRESTORED), "{row}");
        assert_eq!(counted.settles.get(), 0, "{row}: the first read");
    }

    for row in ["another namespace number", "no namespace", "a third serial"] {
        let moved = Bound::on("vfio-pci");
        let namespace = moved.host.sys().join("class/nvme/nvme1/nvme1n1");
        let parked = moved.host.sys().join("nvme1n1-parked");
        match row {
            "another namespace number" => std::fs::write(namespace.join("nsid"), "2\n").unwrap(),
            "no namespace" => std::fs::rename(&namespace, &parked).unwrap(),
            _ => stated(&moved.host, "nvme1", THIRD_SERIAL),
        }
        let back = |settle: u32| {
            let kept = (settle, moved.overrides());
            let first = "a first read that misses keeps the kernel driver's name";
            assert_eq!(kept, (1, overrides("nvme", UNRESTORED)), "{row}: {first}");
            match row {
                "another namespace number" => {
                    std::fs::write(namespace.join("nsid"), "1\n").unwrap();
                }
                "no namespace" => std::fs::rename(&parked, &namespace).unwrap(),
                _ => stated(&moved.host, "nvme1", SERIAL),
            }
        };
        let counted = Settled::new(&back, &UNREAD);
        let guard = bound_by(&moved, &counted, AMPLE);
        let written = guard.written(&moved.restored, RESTORED);
        assert!(written.is_ok(), "{row}: {written:?}");
        assert_eq!(moved.overrides(), overrides(RESTORED, UNRESTORED), "{row}");
        assert_eq!(counted.settles.get(), 1, "{row}: the second read");
    }

    let _quiet = spawn_quiet();
    let bound = Bound::on("nvme");
    let binder = bound.binder();
    std::fs::remove_file(bound.restored.with_file_name("driver")).unwrap();
    let (released, taken) = beside_a_kernel_bind(&bound, || binder.release(SERIAL, None, AMPLE));
    assert_eq!(released.as_ref(), Ok(&bound.recorded));
    assert_eq!(taken.as_deref(), Some(bound.recorded.bdf()));
    assert_eq!(bound.overrides(), overrides(RESTORED, UNRESTORED));
    assert_eq!(bound.record(), None);
    drop(locked(&bound.state));
}

#[test]
fn a_release_whose_own_bind_is_answered_by_another_volume_refuses_the_saved_override_and_keeps_the_record()
 {
    let _quiet = spawn_quiet();
    let bound = Bound::on("nvme");
    stated(&bound.host, "nvme1", THIRD_SERIAL);
    let (binder, record) = (bound.binder(), bound.record());
    std::fs::remove_file(bound.restored.with_file_name("driver")).unwrap();
    let began = std::time::Instant::now();
    let (refused, taken) = beside_a_kernel_bind(&bound, || {
        let lock = locked(&bound.state);
        super::commands::Owner::release_under(&binder, lock, SERIAL, None, BRIEF)
    });
    let spent = began.elapsed();
    let named = "release: override failed: the recorded address does not show the admitted volume inside the 100 ms its caller had left behind the release's own bind, in ";
    let refused = refused.unwrap_err();
    let (waited, last) = waited_in(&refused, named);
    let missed = "the last read answered no controller of the admitted serial; device now";
    assert!(last.starts_with(missed), "{refused}");
    assert!(
        waited >= 100,
        "the refusal names the 100 ms waited: {refused}"
    );
    assert!(spent >= BRIEF.remaining(), "the release ran {spent:?}");
    assert_eq!(taken.as_deref(), Some(bound.recorded.bdf()));
    assert_eq!(bound.overrides(), overrides("nvme", UNRESTORED));
    assert!(record.is_some() && bound.record() == record);
    assert!(!bound.state.join(HANDOFF).exists());
    drop(locked(&bound.state));
}

fn waited_in<'r>(refusal: &'r str, head: &str) -> (u128, &'r str) {
    let rest = (refusal.strip_prefix(head)).unwrap_or_else(|| panic!("{refusal}"));
    let (ms, rest) = (rest.split_once(" ms of waiting: ")).unwrap_or_else(|| panic!("{refusal}"));
    (ms.parse().unwrap_or_else(|_| panic!("{refusal}")), rest)
}

/// After its own bind, the guard retains the `nvme` override if the admitted volume stays unread through the caller's deadline, a read answers for a different PCI address, or the driver link leaves `nvme` between reads.
#[test]
fn behind_its_own_bind_the_guard_refuses_the_saved_override_at_a_passed_end_another_address_and_a_link_off_the_kernel_driver()
 {
    use self::{UNSHOWN as unshown, guard_refused as refused, unshown_within as within};
    use std::time::Duration;
    let missed = "the last read answered no controller of the admitted serial";

    let missing: [(Left<'static>, u64, u32); 3] = [
        (&|| Duration::ZERO, 0, 0),
        (&|| Duration::MAX, 0, 0),
        (BRIEF, 100, 2),
    ];
    for (left, ms, settles) in missing {
        let counted = Settled::new(&|_| {}, &UNREAD);
        let moved = Bound::on("vfio-pci");
        let guard = bound_by(&moved, &counted, left);
        stated(&moved.host, "nvme1", THIRD_SERIAL);
        let why = refused(&moved, &guard);
        assert_eq!(why, format!("{}{ms} ms of waiting: {missed}", within(ms)));
        assert_eq!(counted.settles.get(), settles, "{why}");
    }

    let geometry = "the last read answered another namespace or geometry";
    for (attribute, other) in [("size", "8\n"), ("queue/logical_block_size", "4096\n")] {
        let counted = Settled::new(&|_| {}, &UNREAD);
        let moved = Bound::on("vfio-pci");
        let guard = bound_by(&moved, &counted, &|| Duration::ZERO);
        let namespace = moved.host.sys().join("class/nvme/nvme1/nvme1n1");
        std::fs::write(namespace.join(attribute), other).unwrap();
        let why = refused(&moved, &guard);
        assert_eq!(why, format!("{}0 ms of waiting: {geometry}", within(0)));
        assert_eq!(counted.settles.get(), 0, "{attribute}: {why}");
    }

    let moved = Bound::on("vfio-pci");
    let guard = bound_by(&moved, SysfsKernel, AMPLE);
    stated(&moved.host, "nvme1", THIRD_SERIAL);
    planted(&moved.host, "nvme3", "0000:00:1d.0", SERIAL, EBS);
    let elsewhere = format!("{unshown}: the read answered another address");
    assert_eq!(refused(&moved, &guard), elsewhere);

    let answers = [
        (false, "another namespace or geometry"),
        (true, "Namespaces(0)"),
    ];
    for (removed, answer) in answers {
        let moved = Bound::on("vfio-pci");
        let guard = bound_by(&moved, SysfsKernel, BRIEF);
        let namespace = moved.host.sys().join("class/nvme/nvme1/nvme1n1");
        match removed {
            true => std::fs::remove_dir_all(&namespace).unwrap(),
            false => std::fs::write(namespace.join("nsid"), "2\n").unwrap(),
        }
        let began = std::time::Instant::now();
        let why = refused(&moved, &guard);
        let spent = began.elapsed();
        let (waited, last) = waited_in(&why, &within(100));
        assert_eq!(last, format!("the last read answered {answer}"), "{why}");
        assert!(waited >= 100, "{why}");
        assert!(spent >= BRIEF.remaining(), "{why}: {spent:?}");
    }

    let unlinked =
        "the driver link of the recorded address shows no kernel driver behind the identity's read";
    for serial in [THIRD_SERIAL, SERIAL] {
        let moved = Bound::on("vfio-pci");
        let link = moved.restored.with_file_name("driver");
        let shows = |_: u32| {
            std::fs::remove_file(&link).unwrap();
            stated(&moved.host, "nvme1", serial);
        };
        let counted = Settled::new(&shows, &UNREAD);
        let guard = bound_by(&moved, &counted, AMPLE);
        stated(&moved.host, "nvme1", THIRD_SERIAL);
        assert_eq!(refused(&moved, &guard), unlinked, "{serial}");
        assert_eq!(counted.settles.get(), 1, "{serial}: the second read");
    }
}

fn guard_refused<K: Kernel>(moved: &Bound, guard: &Restoring<'_, K>) -> String {
    let refused = guard.written(&moved.restored, RESTORED).unwrap_err();
    let why = refused.to_string();
    assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{why}");
    assert_eq!(moved.overrides(), overrides("nvme", UNRESTORED), "{why}");
    why
}

const UNSHOWN: &str = "the recorded address does not show the admitted volume";

fn unshown_within(ms: u64) -> String {
    format!("{UNSHOWN} inside the {ms} ms its caller had left behind the release's own bind, in ")
}

/// After its own bind, the guard retains the `nvme` override if a first read that misses returns after the window's end, a retry's confirming read returns at or after the window's end, or the driver link leaves `nvme` during a read.
#[test]
fn behind_its_own_bind_the_guard_refuses_a_show_at_the_window_s_end_and_a_link_lost_inside_a_read()
{
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Duration;
    const ID: &str = concat!(
        "storage::device::spdk::hardware_tests::cell::binding_tests::",
        "behind_its_own_bind_the_guard_refuses_a_show_at_the_window_s_end_and_a_link_lost_inside_a_read",
    );
    super::tools_tests::in_a_child_this_process_reaps(ID, || {
        use self::{guard_refused as refused, unshown_within as within};
        let missed = "the last read answered no controller of the admitted serial";
        let first_us = AtomicU64::new(0);
        let counted = Settled::new(&|_| {}, &first_us);
        let moved = Bound::on("vfio-pci");
        let guard = bound_by(&moved, &counted, BRIEF);
        let file = moved.host.sys().join("class/nvme/nvme1/serial");
        std::fs::remove_file(&file).unwrap();
        fifo(&file);
        let why = std::thread::scope(|scope| {
            scope.spawn(|| {
                let mut writer = writer_of(&file);
                first_us.store(150_000, Ordering::SeqCst);
                let read = format!("{THIRD_SERIAL:<20}\n");
                let staged = replaced(&file, &read);
                writer.write_all(read.as_bytes()).unwrap();
                staged.unwrap();
            });
            refused(&moved, &guard)
        });
        assert_eq!(why, format!("{}150 ms of waiting: {missed}", within(100)));
        assert_eq!(counted.settles.get(), 0, "{why}");

        let unlinked = "the driver link of the recorded address shows no kernel driver behind the identity's read";
        let read_us = AtomicU64::new(0);
        let moved = Bound::on("vfio-pci");
        let serial = moved.host.sys().join("class/nvme/nvme1/serial");
        stated(&moved.host, "nvme1", THIRD_SERIAL);
        let (planted_fifo, plant) = std::sync::mpsc::channel();
        let settled = |settle: u32| {
            if settle == 1 {
                std::fs::remove_file(&serial).unwrap();
                fifo(&serial);
                planted_fifo.send(()).unwrap();
            }
        };
        let counted = Settled::new(&settled, &read_us);
        let guard = bound_by(&moved, &counted, BRIEF);
        let (file, spent) = (&serial, &read_us);
        let why = std::thread::scope(|scope| {
            scope.spawn(move || {
                let planted = plant.recv_timeout(Duration::from_secs(10));
                assert_eq!(planted, Ok(()), "a first read that misses");
                let mut writer = writer_of(file);
                spent.store(100_000, Ordering::SeqCst);
                let shown = format!("{SERIAL:<20}\n");
                let staged = replaced(file, &shown);
                writer.write_all(shown.as_bytes()).unwrap();
                staged.unwrap();
            });
            refused(&moved, &guard)
        });
        let late = "the read that showed the admitted volume returned at or past the window's end";
        assert_eq!(why, format!("{}150 ms of waiting: {late}", within(100)));
        assert_eq!(counted.settles.get(), 1, "{why}");

        for serial in [SERIAL, THIRD_SERIAL] {
            let counted = Settled::new(&|_| {}, &UNREAD);
            let moved = Bound::on("vfio-pci");
            let guard = bound_by(&moved, &counted, AMPLE);
            let link = moved.restored.with_file_name("driver");
            let file = moved.host.sys().join("class/nvme/nvme1/serial");
            std::fs::remove_file(&file).unwrap();
            fifo(&file);
            let why = std::thread::scope(|scope| {
                scope.spawn(|| {
                    let mut writer = writer_of(&file);
                    let unlinked = std::fs::remove_file(&link);
                    let read = format!("{serial:<20}\n");
                    let staged = replaced(&file, &read);
                    writer.write_all(read.as_bytes()).unwrap();
                    unlinked.and(staged).unwrap();
                });
                refused(&moved, &guard)
            });
            assert_eq!(why, unlinked, "{serial}");
            assert_eq!(
                counted.settles.get(),
                0,
                "{serial}: the read that lost the link"
            );
        }
    });
}

#[test]
fn the_kernel_read_takes_the_volume_at_the_released_record_s_address_and_namespace_alone() {
    let bound = Bound::on("nvme");
    let at = returned(&bound.host, SERIAL, &bound.recorded, super::measure::NO_END);
    let at = at.unwrap().unwrap();
    assert_eq!(
        (at.bdf(), at.namespace()),
        (bound.recorded.bdf(), "nvme1n1")
    );
    let elsewhere = moved(&bound.recorded, OTHER_BDF);
    use super::measure::NO_END;
    assert_eq!(
        returned(&bound.host, SERIAL, &elsewhere, NO_END),
        Err(format!(
            "the serial resolved at {BDF} instead of {OTHER_BDF}"
        ))
    );
    let other = returned(&bound.host, OTHER_SERIAL, &bound.recorded, NO_END);
    assert_eq!(other, Ok(None));
    let third = returned(&bound.host, THIRD_SERIAL, &bound.recorded, NO_END);
    assert_eq!(third, Ok(None));
    let size = bound.host.sys().join("class/nvme/nvme1/nvme1n1/size");
    std::fs::write(size, "8\n").unwrap();
    assert_eq!(
        returned(&bound.host, SERIAL, &bound.recorded, NO_END),
        Ok(None)
    );
    let source = include_str!("measure.rs");

    let opened = &source[source.find("\nfn node_read(").unwrap()..];
    let opened = &opened[..opened.find("\n}\n").unwrap()];
    let steps = [
        "    let node = open(&host.dev().join(namespace))?;\n",
        "        || !same(node.rdev)\n    {\n        return None;\n    }\n",
        "    let block = buffer.get_mut(at..at.saturating_add(BLOCK))?;\n",
        "    ahead().then(|| read_label((node.first_block)(block)))",
    ];
    let at = steps.map(|step| opened.find(step));
    assert!(
        at[0].is_some() && at[0] < at[1] && at[1] < at[2] && at[2] < at[3],
        "{opened}"
    );
    let node = concat!(
        "    let file = OpenOptions::new()\n",
        "        .read(true)\n",
        "        .custom_flags(libc::O_DIRECT | libc::O_NOFOLLOW | libc::O_NONBLOCK)\n",
        "        .open(path)\n",
        "        .ok()?;\n",
        "    let meta = file.metadata().ok()?;\n",
        "    Some(OpenedNode {\n",
        "        rdev: meta.rdev(),\n",
        "        block: meta.file_type().is_block_device(),\n",
        "        first_block: Box::new(move |block| file.read_at(block, 0)),\n",
        "    })\n",
        "}\n",
    );
    let opener = &source[source.find("\nfn node_opened(").unwrap()..];
    assert!(opener.split_once(" {\n").unwrap().1.starts_with(node));
    assert_eq!(source.matches("read_at(").count(), 1);
    let rdev = libc::makedev(259, 3);
    let entry = super::measure::node_entry(bound.host.sys(), rdev);
    let (nsid, sectors) = (bound.recorded.nsid(), bound.recorded.capacity() / 512);
    written(entry.join("nsid"), &format!("{nsid}\n"));
    written(entry.join("size"), &format!("{sectors}\n"));
    let function = format!("PCI_SLOT_NAME={}\n", bound.recorded.bdf());
    written(entry.join("device/device/uevent"), &function);
    let shows = |serial: &str| {
        written(entry.join("device/serial"), &format!("{serial:<20}\n"));
        super::measure::same_node(bound.host.sys(), rdev, SERIAL, &bound.recorded)
    };
    assert!(shows(SERIAL), "the opened node shows the released serial");
    assert!(!shows(OTHER_SERIAL), "the opened node shows another volume");
    let forms = [
        (format!("{SERIAL}\n"), true),
        (SERIAL.to_owned(), true),
        (format!(" {SERIAL}\n"), false),
        (format!("\t{SERIAL}\n"), false),
        (format!("{SERIAL}\t\n"), false),
        (format!("{SERIAL}\n\n"), false),
    ];
    let controller_serial = bound.host.sys().join("class/nvme/nvme1/serial");
    for (form, same) in forms {
        written(entry.join("device/serial"), &form);
        written(controller_serial.clone(), &form);
        let shown = super::measure::same_node(bound.host.sys(), rdev, SERIAL, &bound.recorded);
        assert_eq!(shown, same, "{form:?}");
        assert_eq!(
            bound.host.resolved(SERIAL).is_ok(),
            shown,
            "resolver serial form {form:?}"
        );
    }
}

#[test]
fn a_serial_at_another_address_refuses_the_recorded_node_wait_without_polling() {
    use super::measure::{NO_END, ReleaseReadError, kernel_read, released_then};
    let bound = Bound::on("nvme");
    let elsewhere = moved(&bound.recorded, OTHER_BDF);
    let why = format!("the serial resolved at {BDF} instead of {OTHER_BDF}");
    let now = std::cell::Cell::new(0);
    let result = released_then(
        || Ok(elsewhere),
        || 100,
        |record| kernel_read(&bound.host, SERIAL, record, NO_END),
        &mut || Some(now.replace(now.get() + 1)),
        |_, _| panic!("another address is a final answer"),
    );
    assert_eq!(result, Err(ReleaseReadError::Resolution(why)));
    assert_eq!(now.get(), 1, "the first answer ends the wait");
}

/// The recorded read opens the resolved namespace's name in the `dev` directory under the root that `Host::rooted` was given.
#[test]
fn the_recorded_read_opens_the_namespace_in_the_planted_root_s_dev_directory() {
    use super::measure::{Opener, kernel_node_by};
    let bound = Bound::on("nvme");
    let (opens, opened) = std::sync::mpsc::channel();
    let open: Opener = Box::new(move |path: &std::path::Path| {
        opens.send(path.to_owned()).unwrap();
        None
    });
    let read = kernel_node_by(
        &bound.host,
        SERIAL,
        &bound.recorded,
        open,
        super::measure::NO_END,
    );
    let read = read.unwrap().unwrap();
    assert_eq!(
        read(super::measure::NO_END),
        None,
        "a path where no node opens"
    );
    let dev = bound.scratch.path().join("dev");
    assert_eq!(opened.try_iter().collect::<Vec<_>>(), [dev.join("nvme1n1")]);
}

#[test]
fn a_node_read_whose_thread_first_runs_at_or_past_its_window_s_end_opens_no_node() {
    use super::measure::{NO_END, Opener, ReadDeadline, kernel_node_by, read_started};
    use super::tools::Reading;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    for (worker, opens) in [
        (Some(6_001), 1),
        (Some(9_999), 1),
        (Some(10_000), 0),
        (None, 0),
    ] {
        let bound = Bound::on("nvme");
        let opened = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&opened);
        let open: Opener = Box::new(move |_| {
            counted.fetch_add(1, Ordering::SeqCst);
            None
        });
        let read = kernel_node_by(&bound.host, SERIAL, &bound.recorded, open, NO_END)
            .unwrap()
            .unwrap();
        let started = Arc::new(AtomicBool::new(false));
        let reading_clock = Arc::clone(&started);
        let start = |reading: Reading| {
            started.store(true, Ordering::Release);
            reading();
            Ok(())
        };
        let deadline = ReadDeadline {
            end: 10_000,
            clock: &|| Some(6_000),
        };
        let result = read_started(
            read,
            deadline,
            start,
            move || {
                if reading_clock.load(Ordering::Acquire) {
                    worker
                } else {
                    Some(0)
                }
            },
            |_, _| Ok(true),
        );
        assert_eq!(opened.load(Ordering::SeqCst), opens, "worker {worker:?}");
        assert_eq!(result.is_ok(), worker.is_some());
    }
}

#[test]
fn an_open_or_identity_check_that_uses_the_window_issues_no_block_read() {
    use super::measure::{NO_END, OpenedNode, kernel_node_by, node_entry};
    use std::cell::Cell;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    let bound = Bound::on("nvme");
    let sys = bound.host.sys();
    let rdev = libc::makedev(259, 3);
    let entry = node_entry(sys, rdev);
    written(sys.join("block/nvme1n1/dev"), "259:3\n");
    written(entry.join("device/serial"), &format!("{SERIAL}\n"));
    written(entry.join("nsid"), &format!("{}\n", bound.recorded.nsid()));
    written(
        entry.join("size"),
        &format!("{}\n", bound.recorded.capacity() / 512),
    );
    written(
        entry.join("device/device/uevent"),
        &format!("PCI_SLOT_NAME={}\n", bound.recorded.bdf()),
    );
    for (end_on, expected) in [(2, None), (7, None), (8, Some("ok"))] {
        let blocks = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&blocks);
        let open: super::measure::Opener = Box::new(move |_| {
            Some(OpenedNode {
                rdev,
                block: true,
                first_block: Box::new(move |block| {
                    counted.fetch_add(1, Ordering::Relaxed);
                    Ok(block.len())
                }),
            })
        });
        let read = kernel_node_by(&bound.host, SERIAL, &bound.recorded, open, NO_END)
            .unwrap()
            .unwrap();
        let checked = Cell::new(0);
        let answer = read(&|| {
            checked.set(checked.get() + 1);
            checked.get() < end_on
        });
        assert_eq!(answer.as_deref(), expected, "the end at gate {end_on}");
        assert_eq!(
            blocks.load(Ordering::Relaxed),
            usize::from(expected.is_some())
        );
    }
}

#[test]
fn a_second_resolution_starts_only_inside_the_window_and_certifies_its_own_attribute() {
    use super::measure::{Unlocated, located_by};
    use std::cell::Cell;
    let reads = Cell::new(0);
    let ahead = Cell::new(true);
    let resolve = || {
        let first = reads.replace(reads.get() + 1) == 0;
        let name = if first { "size" } else { "nsid" };
        Err(Unlocated::told(format!("Attribute(\"{name}\")")))
    };
    for (second_before_end, second_absent, expected_reads, expected_listing) in [
        (false, false, 1, false),
        (true, false, 2, false),
        (true, true, 2, true),
    ] {
        reads.set(0);
        ahead.set(true);
        let observed = std::cell::RefCell::new(Vec::new());
        let missing = |name: &str| {
            observed.borrow_mut().push(name.to_owned());
            if name == "size" {
                ahead.set(second_before_end);
                false
            } else {
                second_absent
            }
        };
        let (_, listing) = located_by(resolve, missing, &|| ahead.get()).unwrap_err();
        assert_eq!(reads.get(), expected_reads);
        assert_eq!(listing, expected_listing);
        assert_eq!(
            observed.into_inner(),
            if expected_reads == 1 {
                vec!["size"]
            } else {
                vec!["size", "nsid"]
            }
        );
    }
}

#[test]
fn an_attribute_answer_at_the_window_s_end_remains_pending_without_a_listing_read() {
    use super::measure::{Unlocated, located_by};
    use std::cell::Cell;

    let open = Cell::new(true);
    let listings = Cell::new(0);
    let resolve = || {
        open.set(false);
        Err(Unlocated::told("Attribute(\"nsid\")".to_owned()))
    };
    let missing = |_: &str| {
        listings.set(listings.get() + 1);
        true
    };
    let (answer, listing) = located_by(resolve, missing, &|| open.get()).unwrap_err();
    assert!(listing, "the window ended before classification: {answer}");
    assert_eq!(
        answer,
        "the read's window ended before checking the listing: Attribute(\"nsid\")"
    );
    assert_eq!(listings.get(), 0);
}

#[test]
fn listing_evidence_requires_a_complete_scan_and_a_directory_held_beneath_sysfs() {
    use super::measure::{NO_END, unlisted};
    let bound = Bound::on("nvme");
    let sys = bound.host.sys();
    let controller = sys.join("class/nvme/nvme1");
    let model = controller.join("model");
    std::fs::remove_file(model).unwrap();
    let missing = || unlisted(&bound.host, "model", BDF, NO_END);
    assert!(missing(), "verified controller with missing model");
    let other = sys.join("class/nvme/nvme99");
    std::os::unix::fs::symlink("missing-controller", &other).unwrap();
    assert!(
        !missing(),
        "a failed entry lookup makes the scan incomplete"
    );
    std::fs::remove_file(other).unwrap();
    let outside = bound.scratch.path().join("outside-controller");
    std::fs::rename(&controller, &outside).unwrap();
    std::os::unix::fs::symlink(&outside, controller).unwrap();
    assert!(
        !missing(),
        "an outside directory on the same mount is not listing evidence"
    );
}

#[test]
fn ebs_polls_an_unread_model_or_pair_and_admits_the_later_listing() {
    use super::measure::NO_END;
    for name in [
        "class/nvme/nvme1/model",
        "bus/pci/devices/0000:00:1f.0/vendor",
    ] {
        let bound = Bound::on("nvme");
        let attribute = bound.host.sys().join(name);
        let bytes = std::fs::read(&attribute).unwrap();
        std::fs::remove_file(&attribute).unwrap();
        let binder = bound.binder();
        let read =
            |source: &dyn super::measure::Reads| returned(source, SERIAL, &bound.recorded, NO_END);
        assert_eq!(read(&bound.host), Ok(None), "{name}: missing");
        assert_eq!(read(&binder), Ok(None), "{name}: binder");
        std::fs::write(&attribute, bytes).unwrap();
        assert!(read(&binder).is_ok_and(|at| at.is_some()), "{name}: listed");
        std::fs::write(&attribute, "wrong\n").unwrap();
        assert!(read(&binder).is_err(), "{name}: wrong");
    }
}

super::binding::head_form! {
    #[test]
    fn the_gated_ebs_binder_preserves_the_unread_model_answer() {
        use super::measure::{MODEL, Reads};
        let bound = Bound::on("nvme");
        let binder = bound.binder();
        let model = binder.host().sys().join("class/nvme/nvme1/model");
        std::fs::remove_file(model).unwrap();
        let no_crash = super::super::gated::instants::Given::default();
        let gated = super::super::gated::commands::Cased(binder, no_crash);
        let unread = gated.located(SERIAL).unwrap_err();
        assert_eq!(unread.unread.as_deref(), Some(MODEL));
        assert!(!unread.absent);
    }
}

#[test]
fn the_kernel_read_polls_a_listing_answer_of_the_resolution_and_ends_at_one_that_stays() {
    type Change = fn(&Bound);
    fn class(bound: &Bound) -> PathBuf {
        bound.host.sys().join("class/nvme")
    }
    fn aside(bound: &Bound, entry: &str) {
        let kept = bound.host.sys().join("kept");
        std::fs::rename(class(bound).join(entry), kept).unwrap();
    }
    let both: &[(&str, Option<&str>, Change)] = &[
        ("the recorded device", None, |_| ()),
        ("no controller of the serial", None, |bound| {
            aside(bound, "nvme1");
        }),
        ("a controller with no namespace", None, |bound| {
            aside(bound, "nvme1/nvme1n1");
        }),
        (
            "a controller with two namespaces",
            Some("Namespaces(2)"),
            |bound| {
                std::fs::create_dir(class(bound).join("nvme1/nvme1n2")).unwrap();
            },
        ),
        (
            "a second controller of the serial",
            Some("Duplicate"),
            |bound| planted(&bound.host, "nvme3", "0000:00:1d.0", SERIAL, EBS),
        ),
    ];
    let start: &[(&str, Option<&str>, Change)] =
        &[
            ("a listing that cannot be read", Some("NotFound"), |bound| {
                let class = class(bound);
                std::fs::rename(&class, class.with_file_name("aside")).unwrap();
                std::fs::write(&class, "").unwrap();
            }),
        ];
    let head: &[(&str, Option<&str>, Change)] = &[
        ("a namespace entry without its nsid", None, |bound| {
            std::fs::remove_file(class(bound).join("nvme1/nvme1n1/nsid")).unwrap();
        }),
        (
            "an nsid that its entry holds and that is malformed",
            Some("Attribute(\"nsid\")"),
            |bound| std::fs::write(class(bound).join("nvme1/nvme1n1/nsid"), "one\n").unwrap(),
        ),
        (
            "a listing that cannot be read",
            Some("Unverifiable(\"controllers\")"),
            |bound| {
                let class = class(bound);
                std::fs::rename(&class, class.with_file_name("aside")).unwrap();
                std::fs::write(&class, "").unwrap();
            },
        ),
    ];
    use super::measure::Unlocated;
    assert!(Unlocated::told("Namespaces(0)".to_owned()).absent);
    assert!(!Unlocated::told("Namespaces(1)".to_owned()).absent);
    assert!(!Unlocated::told("Namespaces(2)".to_owned()).absent);
    let head_form = include_str!("binding.rs") != include_str!("binding_start.rs");
    let rows = both.iter().chain(if head_form { head } else { start });
    for &(row, stays, change) in rows {
        let bound = Bound::on("nvme");
        change(&bound);
        let read = returned(&bound.host, SERIAL, &bound.recorded, super::measure::NO_END);
        let read = read.map(|at| at.is_some());
        let ended = stays.map(|answer| format!("the serial's resolution answered {answer}"));
        let polled = row != "the recorded device";
        assert_eq!(read, ended.map_or(Ok(!polled), Err), "{row}");
    }
}

fn kinds_named(tree: &[(String, String)]) -> Vec<(String, String)> {
    use crate::oracle::guard_tests::{attribute_names_path, tokens};
    let own = ["binding/kinds.rs", "binding/kinds_tests.rs"];
    let mut named = Vec::new();
    for (path, text) in tree
        .iter()
        .filter(|(path, _)| !own.contains(&path.as_str()))
    {
        let tokens = tokens(text);
        let opens = |at: usize| match tokens.get(at + 1) {
            Some(&"!") => tokens.get(at + 2) == Some(&"["),
            next => next == Some(&"["),
        };
        for at in 0..tokens.len() {
            let (from, to) = match tokens[at] {
                "kinds" => (at.saturating_sub(1), at + 2),
                "#" if opens(at) && attribute_names_path(&tokens[at + 1..]) => (at, at + 3),
                "include" if tokens.get(at + 1) == Some(&"!") => (at.saturating_sub(1), at + 2),
                _ => continue,
            };
            let around = &tokens[from..tokens.len().min(to)];
            named.push((path.clone(), around.concat()));
        }
    }
    named
}

/// `binding/kinds.rs` and `binding/kinds_tests.rs` may use `kinds` freely. Elsewhere in the cell sources, the test expects zero `kinds` tokens when `binding.rs` matches `binding_start.rs`. When the files differ, it expects exactly two, both in `binding.rs`: one in `mod kinds;` and one in `use kinds::`.
#[test]
fn the_binding_file_names_the_other_kinds_module_in_its_one_mod_line_alone() {
    let cell = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/storage/device/spdk/hardware_tests/cell");
    let mut tree = Vec::new();
    crate::oracle::guard_tests::sources(&cell, &cell, &mut tree);
    tree.sort();
    assert!(tree.iter().any(|(path, _)| path == "binding_start.rs"));
    let cases = ["binding/bounded.rs", "binding/held_log.rs"];
    let cases = cases.map(|file| (file.to_owned(), "#[path".to_owned()));
    let expected = match include_str!("binding.rs") == include_str!("binding_start.rs") {
        true => cases.to_vec(),
        false => {
            let named = ["modkinds;", "usekinds::"];
            let named = named.map(|text| ("binding.rs".to_owned(), text.to_owned()));
            [named.as_slice(), cases.as_slice()].concat()
        }
    };
    assert_eq!(kinds_named(&tree), expected);

    let source = |path: &str, text: &str| (path.to_owned(), text.to_owned());
    let planted = [
        source("commands.rs", "use super::binding::kinds::Local;"),
        source("binding.rs", "mod kinds;\nfn of() { kinds::measure(); }"),
        source("binding/kinds.rs", "pub(crate) fn measure() {}"),
        source(
            "binding/kinds_tests.rs",
            "use super::super::kinds::measure;",
        ),
        source(
            "measure.rs",
            "// kinds::measure\nconst NAME: &str = \"kinds\";",
        ),
        source("mod.rs", "#[path = \"binding/kinds.rs\"]\nmod alternate;"),
        source(
            "device.rs",
            "#[cfg_attr(test, path = \"binding/kinds.rs\")]\nmod alternate;",
        ),
        source("exercise.rs", "include!(\"binding/kinds.rs\");"),
        source(
            "rules.rs",
            "const SPELLED: &str = stringify!([#] [[path]]);",
        ),
        source(
            "units.rs",
            "#![cfg_attr(test, path = \"binding/kinds.rs\")]",
        ),
        source(
            "measure_tests.rs",
            "const TEXT: &str = include_str!(\"binding/kinds.rs\");",
        ),
    ];
    assert_eq!(
        kinds_named(&planted),
        [
            source("commands.rs", "::kinds::"),
            source("binding.rs", "modkinds;"),
            source("binding.rs", "{kinds::"),
            source("mod.rs", "#[path"),
            source("device.rs", "#[cfg_attr"),
            source("exercise.rs", "include!"),
            source("units.rs", "#!["),
        ]
    );
}

#[test]
fn a_link_planted_at_a_publishing_block_s_staging_name_takes_no_write_and_no_mode_change() {
    let blocks = blocks();
    let scratch = Scratch::new();
    let dir = scratch.path();
    let victim = dir.join("victim");
    std::fs::write(&victim, "victim\n").unwrap();
    std::fs::set_permissions(&victim, PermissionsExt::from_mode(0o600)).unwrap();
    let stands = || {
        let meta = std::fs::symlink_metadata(&victim).ok();
        let mode = meta.map(|meta| meta.permissions().mode() & 0o7777);
        (std::fs::read_to_string(&victim).ok(), mode)
    };
    let untouched = (Some("victim\n".to_owned()), Some(0o600));
    assert_eq!(stands(), untouched, "the victim of mode 0600");
    let (measured, binder) = (dir.join("measured"), dir.join("binder"));
    std::fs::write(&measured, "measure\n").unwrap();
    std::fs::write(&binder, "binder\n").unwrap();
    let named = "kind=\"$KIND\" measured=\"$MEASURED\" binder=\"$BINDER\" digest=d copy=c second=s kept=k\n";
    for (at, block) in blocks.into_iter().enumerate() {
        let options = between(block, "set -e -o pipefail\n", "shopt -u nocasematch\n");
        let fresh = function(block, "fresh");
        for (name, pattern) in [
            ("staged", "measure"),
            ("paired", "bind"),
            ("summed", "pair"),
            ("counted", "units"),
        ] {
            let from = block
                .find(&format!("\n{name}=\"$(mktemp "))
                .expect("the staging")
                + 1;
            let to = from + block[from..].find("\nchmod 0").expect("the mode") + 1;
            let end = to + block[to..].find('\n').expect("the mode's line") + 1;
            let staging = &block[from..end];
            let planted = format!(
                "mktemp() {{\n  local made\n  made=\"$(command mktemp \"$@\")\" || return 1\n  \
                 case \"$made\" in */{pattern}.*) rm -f -- \"$made\" && ln -s \"$VICTIM\" \"$made\" \
                 || return 1 ;; esac\n  printf '%s\\n' \"$made\"\n}}\n"
            );
            let behind = format!(
                "chmod() {{\n  rm -f -- \"${name}\" && ln -s \"$VICTIM\" \"${name}\" || return 1\n  \
                 command chmod \"$@\"\n}}\n"
            );
            let checked = "eval \"checked () $(declare -f fresh | tail -n +2)\"\nfresh() {\n  \
                           checked \"$@\" || return 1\n  rm -f -- \"$1\" && ln -s \"$VICTIM\" \"$1\"\n}\n"
                .to_owned();
            for (row, how, stub, code) in [
                (
                    "planted",
                    "a link put at the name ahead of the open",
                    planted,
                    1,
                ),
                (
                    "checked",
                    "a link put behind the check, ahead of the write",
                    checked,
                    0,
                ),
                (
                    "behind",
                    "a link put behind the check, ahead of `chmod`",
                    behind,
                    0,
                ),
            ] {
                let kind = dir.join(format!("kind-{at}-{name}-{row}"));
                std::fs::create_dir(&kind).unwrap();
                let set = [
                    ("KIND", kind.as_os_str()),
                    ("MEASURED", measured.as_os_str()),
                    ("BINDER", binder.as_os_str()),
                    ("VICTIM", victim.as_os_str()),
                ];
                let script = [options, fresh, &stub, named, staging].concat();
                let (ended, output) = ran(dir, &script, &set);
                assert_eq!(
                    stands(),
                    untouched,
                    "block {at}, {how} at `${name}`: the link's target keeps its bytes and mode: \
                     {output}"
                );
                let staged = format!("{}/{pattern}.", kind.display());
                let refused = |line: &str| line.contains(&staged) && line.ends_with(REFUSED_OPEN);
                let linked = std::fs::read_dir(&kind).unwrap().any(|entry| {
                    std::fs::read_link(entry.unwrap().path()).ok().as_ref() == Some(&victim)
                });
                assert_eq!(
                    (ended, output.lines().any(refused), linked),
                    (Some(code), code == 1, true),
                    "block {at}, {how} at `${name}`: {output}"
                );
            }
        }
    }
}

fn at_the_read(action: &str) -> String {
    format!(
        "stat() {{\n  local name=\"${{!#}}\"\n  if [ \"${{name#/dev/fd/}}\" = \"$name\" ]; then\n    \
         {action} || return 1\n  fi\n  command stat \"$@\"\n}}\n"
    )
}

const EXCHANGED: &str = "rm -f -- \"$name\" && ln -s \"$VICTIM\" \"$name\"";
const REFUSED_OPEN: &str = ": cannot overwrite existing file";
const REFUSED_CHECK: &str = " is not the file this block staged";

#[test]
fn fresh_refuses_a_fifo_and_a_name_whose_one_read_shows_another_entry_at_each_publishing_name() {
    let blocks = blocks();
    let scratch = Scratch::new();
    let dir = scratch.path();
    let victim = dir.join("empty");
    std::fs::write(&victim, "").unwrap();
    std::fs::set_permissions(&victim, PermissionsExt::from_mode(0o600)).unwrap();
    let stands = || {
        let meta = std::fs::symlink_metadata(&victim).ok();
        let mode = meta.map(|meta| meta.permissions().mode() & 0o7777);
        (std::fs::read_to_string(&victim).ok(), mode)
    };
    let untouched = (Some(String::new()), Some(0o600));
    assert_eq!(stands(), untouched, "the empty victim of mode 0600");
    let (measured, binder) = (dir.join("measured"), dir.join("binder"));
    std::fs::write(&measured, "measure\n").unwrap();
    std::fs::write(&binder, "binder\n").unwrap();
    let named = "kind=\"$KIND\" measured=\"$MEASURED\" binder=\"$BINDER\" digest=d copy=c second=s kept=k\n";
    for (at, block) in blocks.into_iter().enumerate() {
        let options = between(block, "set -e -o pipefail\n", "shopt -u nocasematch\n");
        let fresh = function(block, "fresh");
        for (name, pattern) in [
            ("staged", "measure"),
            ("paired", "bind"),
            ("summed", "pair"),
            ("counted", "units"),
        ] {
            let from = block
                .find(&format!("\n{name}=\"$(mktemp "))
                .expect("the staging")
                + 1;
            let to = from + block[from..].find("\nchmod 0").expect("the mode") + 1;
            let end = to + block[to..].find('\n').expect("the mode's line") + 1;
            let staging = &block[from..end];
            let made = |planted: &str| {
                format!(
                    "mktemp() {{\n  local made\n  made=\"$(command mktemp \"$@\")\" || return 1\n  \
                     case \"$made\" in */{pattern}.*) rm -f -- \"$made\" && {planted} || return 1 ;; \
                     esac\n  printf '%s\\n' \"$made\"\n}}\n"
                )
            };
            let piped = made(
                "mkfifo -m 0600 \"$made\" && { timeout 20 bash -c 'exec 3<\"$0\"; cat <&3 > \"$1\"; : > \"$1.done\"' \
                 \"$made\" \"$READ\" </dev/null >/dev/null 2>&1 & }",
            );
            let renamed = format!("mv -f -T \"${name}\" \"$KIND/final\"\n");
            for (row, how, stub, said) in [
                (
                    "linked",
                    "a link to an empty file of one name, put at the name ahead of the open",
                    made("ln -s \"$VICTIM\" \"$made\""),
                    REFUSED_OPEN,
                ),
                (
                    "substituted",
                    "an empty file of one name, put at the name ahead of the open",
                    made(": > \"$made\""),
                    REFUSED_OPEN,
                ),
                ("piped", "a FIFO with a reader", piped, REFUSED_CHECK),
                (
                    "exchanged",
                    "the staged file exchanged for a link to an empty file at the check's read of the name",
                    at_the_read(EXCHANGED),
                    REFUSED_CHECK,
                ),
                (
                    "hard",
                    "a second name given to the staged file at the check's read of the name",
                    at_the_read("ln -- \"$name\" \"$name.second\""),
                    REFUSED_CHECK,
                ),
                (
                    "replaced",
                    "the staged file replaced by an empty regular file of one name at the check's read of the name",
                    at_the_read(REPLACED),
                    REFUSED_CHECK,
                ),
                (
                    "written",
                    "a byte written to the staged file at the check's read of the name",
                    at_the_read("printf x >> \"$name\""),
                    REFUSED_CHECK,
                ),
            ] {
                let kind = dir.join(format!("kind-{at}-{name}-{row}"));
                std::fs::create_dir(&kind).unwrap();
                let read = dir.join(format!("read-{at}-{name}-{row}"));
                let set = [
                    ("KIND", kind.as_os_str()),
                    ("MEASURED", measured.as_os_str()),
                    ("BINDER", binder.as_os_str()),
                    ("VICTIM", victim.as_os_str()),
                    ("READ", read.as_os_str()),
                ];
                let script = [options, fresh, &stub, named, staging, &renamed].concat();
                let bound = ["timeout", "-k", "5", "60"];
                let (ended, output) = ran_under(dir, &script, &set, &bound);
                assert_eq!(
                    stands(),
                    untouched,
                    "block {at}, {how} at `${name}`: the empty victim keeps its size and mode: {output}"
                );
                let staged = format!("{}/{pattern}.", kind.display());
                let refused = |line: &str| line.contains(&staged) && line.ends_with(said);
                let fifos: Vec<_> = std::fs::read_dir(&kind)
                    .unwrap()
                    .map(|entry| std::fs::symlink_metadata(entry.unwrap().path()).unwrap())
                    .filter(|meta| std::os::unix::fs::FileTypeExt::is_fifo(&meta.file_type()))
                    .map(|meta| meta.permissions().mode() & 0o7777)
                    .collect();
                let piped = row == "piped";
                let final_name = std::fs::symlink_metadata(kind.join("final")).is_ok();
                assert_eq!(
                    (ended, output.lines().any(refused), fifos, final_name),
                    (
                        Some(1),
                        true,
                        if piped { vec![0o600] } else { vec![] },
                        false
                    ),
                    "block {at}, {how} at `${name}`: the block ends at its refusal, renames \
                     nothing and leaves the FIFO at mode 0600: {output}"
                );
                if piped {
                    let done = read.with_extension("done");
                    let waited = (0..2000).find(|_| {
                        let found = std::fs::symlink_metadata(&done).is_ok();
                        if !found {
                            std::thread::sleep(std::time::Duration::from_millis(10));
                        }
                        found
                    });
                    assert!(
                        waited.is_some(),
                        "block {at}, the FIFO at `${name}`: its reader ends within 20 seconds"
                    );
                    assert_eq!(
                        std::fs::read(&read).ok(),
                        Some(Vec::new()),
                        "block {at}, the FIFO at `${name}`: its reader takes no byte from the block"
                    );
                }
            }
            let kind = dir.join(format!("kind-{at}-{name}-once"));
            std::fs::create_dir(&kind).unwrap();
            let reads = dir.join(format!("reads-{at}-{name}"));
            let set = [
                ("KIND", kind.as_os_str()),
                ("MEASURED", measured.as_os_str()),
                ("BINDER", binder.as_os_str()),
                ("READS", reads.as_os_str()),
            ];
            let script = [options, fresh, ONCE, named, staging, &renamed].concat();
            let (ended, output) = ran(dir, &script, &set);
            let read = std::fs::read_to_string(&reads).unwrap_or_default();
            let staged = format!("{}/{pattern}.", kind.display());
            let names: Vec<bool> = read.lines().map(|line| line.starts_with(&staged)).collect();
            let final_name = std::fs::symlink_metadata(kind.join("final")).is_ok();
            assert_eq!(
                (ended, names, final_name),
                (Some(0), vec![true], true),
                "block {at}, `${name}`: fresh calls `stat` on the staging name once, and a second call \
                 fails the row: {output}"
            );
            let kind = dir.join(format!("kind-{at}-{name}-twice"));
            std::fs::create_dir(&kind).unwrap();
            let reads = dir.join(format!("twice-{at}-{name}"));
            let set = [
                ("KIND", kind.as_os_str()),
                ("MEASURED", measured.as_os_str()),
                ("BINDER", binder.as_os_str()),
                ("READS", reads.as_os_str()),
            ];
            let twice = "eval \"checked () $(declare -f fresh | tail -n +2)\"\nfresh() {\n  \
                         checked \"$@\" || return 1\n  stat -c %i -- \"$1\" > /dev/null 2>&1 || :\n}\n";
            let script = [options, fresh, ONCE, twice, named, staging, &renamed].concat();
            let (_, output) = ran(dir, &script, &set);
            let read = std::fs::read_to_string(&reads).unwrap_or_default();
            let staged = format!("{}/{pattern}.", kind.display());
            let names: Vec<bool> = read.lines().map(|line| line.starts_with(&staged)).collect();
            assert_eq!(
                names,
                vec![true, true],
                "block {at}, `${name}`: a fresh that calls `stat` a second time and passes over its \
                 failure leaves two records: {output}"
            );
            let modes = dir.join(format!("modes-{at}-{name}"));
            let recorded = "eval \"checked () $(declare -f fresh | tail -n +2)\"\nfresh() {\n  \
                            command stat -c %a -- \"$1\" >> \"$MODES\" || return 1\n  checked \"$@\"\n}\n";
            for (row, masked, code, mode) in [
                ("masked", "umask 0002\n", Some(0), "600\n"),
                ("unmasked", "umask 0002\numask() { :; }\n", Some(1), "664\n"),
            ] {
                let kind = dir.join(format!("kind-{at}-{name}-{row}"));
                std::fs::create_dir(&kind).unwrap();
                let _ = std::fs::remove_file(&modes);
                let set = [
                    ("KIND", kind.as_os_str()),
                    ("MEASURED", measured.as_os_str()),
                    ("BINDER", binder.as_os_str()),
                    ("MODES", modes.as_os_str()),
                ];
                let script = [options, fresh, masked, recorded, named, staging, &renamed].concat();
                let (ended, output) = ran(dir, &script, &set);
                let staged = format!("{}/{pattern}.", kind.display());
                let refused = |line: &str| line.contains(&staged) && line.ends_with(REFUSED_CHECK);
                let final_name = std::fs::symlink_metadata(kind.join("final")).is_ok();
                assert_eq!(
                    (
                        ended,
                        std::fs::read_to_string(&modes).unwrap_or_default(),
                        output.lines().any(refused),
                        final_name,
                    ),
                    (code, mode.to_owned(), code == Some(1), code == Some(0)),
                    "block {at}, `${name}` under a umask of 0002, {row}: the staged file reads mode \
                     0600 at the check, ahead of any write, or the check ends the block: {output}"
                );
            }
        }
    }
    let shared = Scratch::under(std::path::Path::new("/dev/shm"));
    let shm = shared.path();
    for (at, block) in blocks.into_iter().enumerate() {
        let options = between(block, "set -e -o pipefail\n", "shopt -u nocasematch\n");
        let fresh = function(block, "fresh");
        let from = block.find("\nstaged=\"$(mktemp ").expect("the staging") + 1;
        let to = from + block[from..].find("\nchmod 0").expect("the mode") + 1;
        let end = to + block[to..].find('\n').expect("the mode's line") + 1;
        let staging = &block[from..end];
        let renamed = "mv -f -T \"$staged\" \"$KIND/final\"\n";
        let staged = format!("{}/kind-{at}", shm.display());
        for (row, stub, code) in [
            ("exchanged", at_the_read(EXCHANGED), Some(1)),
            ("once", ONCE.to_owned(), Some(0)),
        ] {
            let kind = shm.join(format!("kind-{at}-{row}"));
            std::fs::create_dir(&kind).unwrap();
            let reads = shm.join(format!("reads-{at}"));
            let set = [
                ("KIND", kind.as_os_str()),
                ("MEASURED", measured.as_os_str()),
                ("BINDER", binder.as_os_str()),
                ("VICTIM", victim.as_os_str()),
                ("READS", reads.as_os_str()),
            ];
            let script = [options, fresh, &stub, named, staging, renamed].concat();
            let (ended, output) = ran(dir, &script, &set);
            let read = std::fs::read_to_string(&reads).unwrap_or_default();
            let logged: Vec<bool> = read.lines().map(|line| line.starts_with(&staged)).collect();
            let wanted = match row {
                "once" => vec![true],
                _ => vec![],
            };
            assert_eq!(
                (ended, output.contains(REFUSED_CHECK), logged),
                (code, code == Some(1), wanted),
                "block {at}, a staging name under /dev/shm, {row}: the stand-in of `stat` acts on the \
                 staging name and passes over the descriptor alone: {output}"
            );
        }
    }
}

const REPLACED: &str = "rm -f -- \"$name\" && : > \"$name\"";

#[test]
fn a_staged_file_that_fresh_refuses_for_its_mode_is_removed_by_the_trap_at_each_staging_name() {
    let [first, _] = blocks();
    let scratch = Scratch::new();
    let dir = scratch.path();
    let line = |block: &str, start: &str| {
        let found = block.lines().find(|line| line.starts_with(start));
        [found.unwrap_or_else(|| panic!("{start}")), "\n"].concat()
    };
    let unnarrowed = concat!(
        "umask 0002\numask() {\n  case \"$*\" in 077) skipped=$((skipped + 1)); ",
        "test \"$skipped\" != \"$SKIP\" || return 0 ;; esac\n  builtin umask \"$@\"\n}\n",
    );
    let named = "kind=\"$KIND\" copy=\"$KIND/measure-t-h\" kept=\"$KIND/bind-t-h\" pair=\"$KIND/pair-t-h.sha256\"\n";
    let mut rows = Vec::new();
    let block = first;
    let options = between(block, "set -e -o pipefail\n", "shopt -u nocasematch\n");
    let helpers = [
        function(block, "fresh"),
        function(block, "owned"),
        function(block, "undo"),
    ]
    .concat();
    for (name, fd) in [("staged", 7), ("paired", 8), ("summed", 6), ("counted", 5)] {
        let staging = between(
            block,
            &format!("\n{name}=\"$(mktemp "),
            &format!("\nfresh \"${name}\" {fd}\n"),
        );
        let script = [
            options,
            &helpers,
            unnarrowed,
            named,
            &line(block, "staged= paired= earlier= "),
            &line(block, "trap undo EXIT"),
            staging,
        ]
        .concat();
        rows.push((format!("the first block, `${name}`"), script, "1"));
    }
    let options = between(first, "set -e -o pipefail\n", "shopt -u nocasematch\n");
    let helpers = [function(first, "fresh"), function(first, "owned")].concat();
    for (name, fd, skip) in [("seeded", 7, "1"), ("closure", 8, "2")] {
        let staging = between(
            first,
            "\n  seeded=\"$(mktemp ",
            &format!("\n  fresh \"${name}\" {fd}\n"),
        );
        let script = [
            options,
            &helpers,
            unnarrowed,
            "kind=\"$KIND\"\n",
            &line(first, "  seeded= closure="),
            &line(first, "  trap 'owned \"$seeded\" "),
            staging,
        ]
        .concat();
        rows.push((format!("block 0, `${name}`"), script, skip));
    }
    for (row, (how, script, skip)) in rows.into_iter().enumerate() {
        let kind = dir.join(format!("kind-{row}"));
        std::fs::create_dir(&kind).unwrap();
        let set = [("KIND", kind.as_os_str()), ("SKIP", os(skip))];
        let (ended, output) = ran(dir, &script, &set);
        let refused = |line: &str| {
            line.contains(&kind.display().to_string()) && line.ends_with(REFUSED_CHECK)
        };
        assert_eq!(
            (ended, output.lines().any(refused), held_by(&kind)),
            (Some(1), true, Vec::new()),
            "{how}, created under a umask the block cannot narrow: `fresh` ends the block on the mode \
             and the trap removes the empty file the open created, by the device and inode the block \
             recorded ahead of the check: {output}"
        );
    }
}

const ONCE: &str = concat!(
    "stat() {\n  local name=\"${!#}\" seen=0\n  if [ \"${name#/dev/fd/}\" = \"$name\" ]; then\n",
    "    if grep -q -x -F -- \"$name\" \"$READS\" 2>/dev/null; then seen=1; fi\n",
    "    printf '%s\\n' \"$name\" >> \"$READS\" || return 1\n",
    "    if [ \"$seen\" = 1 ]; then printf 'a second read of %s\\n' \"$name\" >&2; return 1; fi\n",
    "  fi\n  command stat \"$@\"\n}\n",
);

#[test]
fn a_staging_name_swapped_for_another_executable_behind_its_write_never_runs_and_ends_the_block() {
    let blocks = blocks();
    let scratch = Scratch::new();
    let dir = scratch.path();
    let stand_in = |ran: &str| {
        format!(
            "#!/bin/bash\nprintf '%s\\n' \"$1\" >> \"${ran}\"\ncase \"$1\" in\n  \
             --list) echo 'storage::device::spdk::hardware_tests::cell::measure::measure: test' ;;\n  \
             --ignored) echo 'test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out' ;;\n\
             esac\n"
        )
    };
    let (measured, swapped, binder) = (
        dir.join("measured"),
        dir.join("swapped"),
        dir.join("binder"),
    );
    executable(&measured, &stand_in("HELD_RAN"));
    executable(&swapped, &stand_in("SWAPPED_RAN"));
    executable(&binder, "binder\n");
    let foreign = sha256_of(&std::fs::read(&swapped).unwrap());
    let measure_sum = sha256_of(&std::fs::read(&measured).unwrap());
    let binder_sum = sha256_of(&std::fs::read(&binder).unwrap());
    let swap = "chmod() {\n  command chmod \"$@\" || return\n  test \"$1\" = 0755 || return 0\n  \
                turns=$((turns + 1))\n  test \"$turns\" = \"$SWAP_AT\" || return 0\n  \
                local name=\"$staged\"\n  test \"$turns\" = 1 || name=\"$paired\"\n  \
                command rm -f -- \"$name\" && command cp -- \"$SWAPPED\" \"$name\" \
                && command chmod 0755 -- \"$name\"\n}\nturns=0\n";
    let named = "kind=\"$KIND\" probe=p measured=\"$MEASURED\" sums=sums\n\
                 copy=\"$KIND/measure-t-h\" kept=\"$KIND/bind-t-h\" pair=\"$KIND/pair-t-h.sha256\"\n";
    let block = blocks[0];
    let options = between(block, "set -e -o pipefail\n", "shopt -u nocasematch\n");
    let helpers: String = [
        "reads", "unarmed", "plain", "regular", "fresh", "owned", "undo",
    ]
    .map(|name| function(block, name))
    .concat();
    let through = |from: &str, last: &str| {
        let start = block
            .find(from)
            .unwrap_or_else(|| panic!("the first block: {from}"))
            + 1;
        let line = start + block[start..].find(last).expect("the last line") + 1;
        &block[start..line + block[line..].find('\n').expect("its end") + 1]
    };
    let measure = through("\nstaged= paired= earlier=", "\ndigest=\"$(sha256sum < ");
    let bound = through("\npaired=\"$(mktemp ", "\nsecond=\"$(sha256sum < ");
    let from = block
        .find("\nplain \"$copy\" \"$kept\" \"$pair\" \"$copy.units\"\n")
        .expect("the tail");
    let tail = block[from + 1..]
        .strip_suffix("\n)")
        .expect("the block's end");
    let said = " does not hold the file this block staged for it";
    for (row, how) in [("1", "the measure copy"), ("2", "the binder's copy")] {
        let kind = dir.join(format!("kind-{row}"));
        std::fs::create_dir(&kind).unwrap();
        let (held_ran, swapped_ran) = (
            dir.join(format!("held-{row}")),
            dir.join(format!("swapped-{row}")),
        );
        let set = [
            ("KIND", kind.as_os_str()),
            ("MEASURED", measured.as_os_str()),
            ("SWAPPED", swapped.as_os_str()),
            ("HELD_RAN", held_ran.as_os_str()),
            ("SWAPPED_RAN", swapped_ran.as_os_str()),
            ("SWAP_AT", os(row)),
            ("BINDER", binder.as_os_str()),
        ];
        let script = [
            options,
            &helpers,
            swap,
            named,
            measure,
            "binder=\"$BINDER\"\n",
            bound,
            tail,
            "\n",
        ]
        .concat();
        let (ended, output) = ran(dir, &script, &set);
        let ran_at = |path: &std::path::Path| std::fs::symlink_metadata(path).is_ok();
        let read = |name: &str| std::fs::read_to_string(kind.join(name)).ok();
        let rows = format!("{measure_sum}  measure-t-h\n{binder_sum}  bind-t-h\n");
        assert_eq!(
            (
                ended,
                std::fs::read_to_string(&held_ran).ok(),
                ran_at(&swapped_ran),
                output.contains(&foreign),
                output.lines().any(|line| line.starts_with("trees ")),
                output.contains(said),
                read("pair-t-h.sha256"),
                read("measure-t-h.units"),
            ),
            (
                Some(1),
                Some("--list\n--ignored\n".to_owned()),
                false,
                false,
                false,
                true,
                Some(rows),
                Some(format!("{measure_sum}  codegen-units=1\n")),
            ),
            "the first block, {how} swapped for another executable behind its write: the probes run \
             the held copy, the swapped file never runs, its digest is not printed and the block \
             ends with no receipt: {output}"
        );
    }
}

#[test]
fn the_earlier_copy_s_hard_link_replaces_no_entry_at_its_fresh_name_and_enters_no_directory() {
    let blocks = blocks();
    let scratch = Scratch::new();
    let dir = scratch.path();
    let planted = |put: &str| {
        format!(
            "mktemp() {{\n  local made\n  made=\"$(command mktemp \"$@\")\" || return 1\n  \
             rm -f -- \"$made\" && {put} || return 1\n  printf '%s\\n' \"$made\"\n}}\n"
        )
    };
    let identity = |path: &std::path::Path| {
        std::fs::symlink_metadata(path).ok().map(|meta| {
            use std::os::unix::fs::MetadataExt;
            (meta.dev(), meta.ino(), meta.file_type().is_file())
        })
    };
    let block = blocks[0];
    let options = between(block, "set -e -o pipefail\n", "shopt -u nocasematch\n");
    let line = |start: &str| {
        let found = block.lines().find(|line| line.starts_with(start));
        found.unwrap_or_else(|| panic!("the first block: {start}"))
    };
    let pinned = line("test ! -e \"$copy\" || { exec 4< ");
    let keep = line("test -z \"$aside\" || { earlier=");
    for (row, how, put) in [
        (
            "linked",
            "a link to a directory at the fresh name",
            "ln -s \"$OUTSIDE\" \"$made\"",
        ),
        (
            "directory",
            "a directory at the fresh name",
            "mkdir \"$made\" && cp -- \"$OUTSIDE/measure-t-h\" \"$made/\"",
        ),
    ] {
        let (kind, outside) = (
            dir.join(format!("kind-{row}")),
            dir.join(format!("outside-{row}")),
        );
        std::fs::create_dir(&kind).unwrap();
        std::fs::create_dir(&outside).unwrap();
        let copy = kind.join("measure-t-h");
        std::fs::write(&copy, "earlier\n").unwrap();
        let namesake = outside.join("measure-t-h");
        std::fs::write(&namesake, "outside\n").unwrap();
        let outside_held = (identity(&namesake), "outside\n".to_owned(), 1);
        let set = [("KIND", kind.as_os_str()), ("OUTSIDE", outside.as_os_str())];
        let named = "kind=\"$KIND\" copy=\"$KIND/measure-t-h\" earlier= aside=\n";
        let owned = function(block, "owned");
        let lines = [pinned, "\n", keep, "\n"].concat();
        let script = [options, owned, &planted(put), named, &lines].concat();
        let (ended, output) = ran(dir, &script, &set);
        let stood = (
            identity(&namesake),
            std::fs::read_to_string(&namesake).unwrap_or_default(),
            std::fs::read_dir(&outside).unwrap().count(),
        );
        assert_eq!(
            (ended, stood),
            (Some(1), outside_held),
            "the first block, {how}: the link is refused and the directory a link names keeps its \
             one entry, its inode and its bytes: {output}"
        );
        let staged: Vec<std::path::PathBuf> = std::fs::read_dir(&kind)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path != &copy)
            .collect();
        let [staged] = staged.as_slice() else {
            panic!(
                "the first block, {how}: the kind holds the copy and one staging entry: {staged:?}"
            );
        };
        let name = staged.file_name().unwrap().to_string_lossy().into_owned();
        assert!(
            name.starts_with("measure."),
            "the first block, {how}: {name}"
        );
        match row {
            "linked" => assert!(
                std::fs::symlink_metadata(staged).unwrap().is_symlink(),
                "the first block, {how}: the fresh name keeps the link that stood there: {output}"
            ),
            _ => {
                let below: Vec<_> = std::fs::read_dir(staged)
                    .unwrap()
                    .map(|entry| identity(&entry.unwrap().path()))
                    .collect();
                assert_eq!(
                    (
                        std::fs::symlink_metadata(staged).unwrap().is_dir(),
                        below.len()
                    ),
                    (true, 1),
                    "the first block, {how}: the keep ends and the directory keeps its one entry: {output}"
                );
                assert_ne!(
                    below[0],
                    identity(&copy),
                    "the first block, {how}: no hard link of the copy stands below the directory: {output}"
                );
            }
        }
    }
}

#[test]
fn undo_rolls_the_measure_copy_back_between_the_two_renames_alone() {
    let blocks = blocks();
    let scratch = Scratch::new();
    let dir = scratch.path();
    let refused = |name: &str| {
        format!(
            "mv() {{\n  case \"${{!#}}\" in */{name}) return 1 ;; esac\n  command mv \"$@\"\n}}\n"
        )
    };
    let reported = |name: &str| {
        format!(
            "mv() {{\n  command mv \"$@\" || return\n  case \"${{!#}}\" in */{name}) return 1 ;; esac\n}}\n"
        )
    };
    let removal =
        "rm() {\n  case \"${!#}\" in */measure-t-h) return 1 ;; esac\n  command rm \"$@\"\n}\n";
    let vacated = concat!(
        "mv() {\n  case \"${!#}\" in */bind-t-h) return 1 ;; esac\n  command mv \"$@\" || return\n",
        "  if test \"$3\" = \"$earlier\"; then printf 'other\\n' > \"$3\"; fi\n}\n",
    );
    let swapped = "command rm -f -- \"$earlier\"\nprintf 'foreign\\n' > \"$earlier\"\n";
    let unread = |name: &str, refusing: bool| {
        let (ahead, behind) = match refusing {
            true => ("", "  command mv \"$@\"\n"),
            false => ("  command mv \"$@\" || return\n", ""),
        };
        format!(
            "mv() {{\n{ahead}  case \"${{!#}}\" in */bind-t-h)\n    stat() {{ case \"${{!#}}\" in */{name}) return 1 ;; \
             esac; command stat \"$@\"; }}\n    return 1 ;;\n  esac\n{behind}}}\n"
        )
    };
    let relinked = "ln() {\n  command ln \"$@\" || return\n  command rm -f -- \"${!#}\"\n  \
                    printf 'foreign\\n' > \"${!#}\"\n}\n";
    let unplaced = concat!(
        "mv() {\n  case \"${!#}\" in */bind-t-h) return 1 ;; esac\n",
        "  test \"${@: -2:1}\" != \"$earlier\" || return 1\n  command mv \"$@\"\n}\n",
    );
    let fresh_name = |name: &str| {
        let rest = name.strip_prefix("measure.");
        rest.is_some_and(|rest| {
            rest.len() == 6 && rest.bytes().all(|byte| byte.is_ascii_alphanumeric())
        })
    };
    let named_by_kind = |held: Vec<(String, String)>| {
        let mut held: Vec<(String, String)> = (held.into_iter())
            .map(|(name, text)| match fresh_name(&name) {
                true => ("measure.XXXXXX".to_owned(), text),
                false => (name, text),
            })
            .collect();
        held.sort();
        held
    };
    let entries = |listed: &[(&str, &str)]| -> Vec<(String, String)> {
        let owned = listed
            .iter()
            .map(|(name, text)| ((*name).to_owned(), (*text).to_owned()));
        owned.collect()
    };
    let (standing, staged, binder) = (
        ("measure-t-h", "standing"),
        ("measure-t-h", "staged"),
        ("bind-t-h", "binder"),
    );
    let block = blocks[0];
    let options = between(block, "set -e -o pipefail\n", "shopt -u nocasematch\n");
    let undo = [function(block, "owned"), function(block, "undo")].concat();
    let line = |start: &str| {
        let found = block.lines().find(|line| line.starts_with(start));
        found.unwrap_or_else(|| panic!("the first block: {start}"))
    };
    let (pinned, keep, made, mated) = (
        line("test ! -e \"$copy\" || { exec 4< "),
        line("test -z \"$aside\" || { earlier="),
        line("test ! -f /dev/fd/7 || made="),
        line("test ! -f /dev/fd/8 || mated="),
    );
    let renames = [line("mv -f -T \"$staged\" "), line("mv -f -T \"$paired\" ")];
    let held = [made, "\n", mated, "\n", pinned, "\n", keep, "\n"].concat();
    let both = [renames[0], "\n", renames[1], "\nfalse\n"].concat();
    let release = line("if owned \"$earlier\" \"$aside\"; then rm ");
    let released = [
        renames[0],
        "\n",
        renames[1],
        "\n",
        release,
        "\ncommand rm -f -- \"$kept\"\nfalse\n",
    ]
    .concat();
    for (row, how, earlier, stub, ahead, tail, left) in [
        (
            "refused",
            "the binder's rename refused",
            true,
            refused("bind-t-h"),
            "",
            both.as_str(),
            entries(&[standing]),
        ),
        (
            "refused-none",
            "the binder's rename refused, with no earlier copy",
            false,
            refused("bind-t-h"),
            "",
            &both,
            entries(&[]),
        ),
        (
            "reported",
            "the measure rename made and then reported as failed",
            true,
            reported("measure-t-h"),
            "",
            &both,
            entries(&[standing]),
        ),
        (
            "reported-none",
            "the measure rename made and then reported as failed, with no earlier copy",
            false,
            reported("measure-t-h"),
            "",
            &both,
            entries(&[]),
        ),
        (
            "bound",
            "the binder's rename made and then reported as failed",
            true,
            reported("bind-t-h"),
            "",
            &both,
            entries(&[binder, staged]),
        ),
        (
            "behind",
            "a cut behind both renames",
            true,
            String::new(),
            "",
            &both,
            entries(&[binder, staged]),
        ),
        (
            "gone",
            "a measure staging name gone ahead of the renames",
            true,
            String::new(),
            "command rm -f -- \"$staged\"\n",
            &both,
            entries(&[standing]),
        ),
        (
            "unbound",
            "a binder staging name gone ahead of the renames",
            true,
            String::new(),
            "command rm -f -- \"$paired\"\n",
            &both,
            entries(&[standing]),
        ),
        (
            "unremoved",
            "the binder's rename refused and the new copy's removal failing",
            false,
            [refused("bind-t-h"), removal.to_owned()].concat(),
            "",
            &both,
            entries(&[staged]),
        ),
        (
            "vacated",
            "the binder's rename refused, with a file put at the earlier copy's fresh name behind the put-back",
            true,
            vacated.to_owned(),
            "",
            &both,
            entries(&[standing, ("measure.XXXXXX", "other")]),
        ),
        (
            "swapped",
            "the binder's rename refused, with another file put at the earlier copy's fresh name behind the keep",
            true,
            refused("bind-t-h"),
            swapped,
            &both,
            entries(&[staged, ("measure.XXXXXX", "foreign")]),
        ),
        (
            "unset",
            "no staging name set",
            true,
            String::new(),
            "staged= paired= made= mated=\n",
            "false\n",
            entries(&[
                ("bind.held", "binder"),
                standing,
                ("measure.held", "staged"),
            ]),
        ),
        (
            "unread-kept",
            "both renames made, the binder's reported as failed, and the read of the binder's final name failing",
            true,
            unread("bind-t-h", false),
            "",
            &both,
            entries(&[binder, staged, ("measure.XXXXXX", "standing")]),
        ),
        (
            "unread-kept-none",
            "both renames made, the binder's reported as failed, and the read of the binder's final name failing, with no earlier copy",
            false,
            unread("bind-t-h", false),
            "",
            &both,
            entries(&[binder, staged]),
        ),
        (
            "unread-copy",
            "the binder's rename refused and the read of the measure copy's final name failing",
            true,
            unread("measure-t-h", true),
            "",
            &both,
            entries(&[staged, ("measure.XXXXXX", "standing")]),
        ),
        (
            "unread-earlier",
            "the binder's rename refused and the read of the earlier copy's fresh name failing",
            true,
            unread("measure.??????", true),
            "",
            &both,
            entries(&[staged, ("measure.XXXXXX", "standing")]),
        ),
        (
            "unread-paired",
            "the binder's rename refused and the read of the binder's staging name failing",
            true,
            unread("bind.held", true),
            "",
            &both,
            entries(&[("bind.held", "binder"), standing]),
        ),
        (
            "relinked",
            "another file put at the earlier copy's fresh name between the keep's link and its read",
            true,
            relinked.to_owned(),
            "",
            &both,
            entries(&[standing, ("measure.XXXXXX", "foreign")]),
        ),
        (
            "released",
            "a failure behind the removal of the earlier copy's fresh name, with the binder's final name gone",
            true,
            String::new(),
            "",
            &released,
            entries(&[staged]),
        ),
        (
            "released-none",
            "a failure behind both renames, with no earlier copy and the binder's final name gone",
            false,
            String::new(),
            "",
            &released,
            entries(&[]),
        ),
        (
            "unplaced",
            "the binder's rename refused and the put-back refused ahead of its effect",
            true,
            unplaced.to_owned(),
            "",
            &both,
            entries(&[staged, ("measure.XXXXXX", "standing")]),
        ),
        (
            "unlinked",
            "the keep's link refused at a fresh name that holds no entry",
            true,
            "ln() { return 1; }\n".to_owned(),
            "",
            &both,
            entries(&[standing]),
        ),
    ] {
        let kind = dir.join(format!("kind-{row}"));
        std::fs::create_dir(&kind).unwrap();
        std::fs::write(kind.join("measure.held"), "staged\n").unwrap();
        std::fs::write(kind.join("bind.held"), "binder\n").unwrap();
        if earlier {
            std::fs::write(kind.join("measure-t-h"), "standing\n").unwrap();
        }
        let set = [("KIND", kind.as_os_str())];
        let named = "kind=\"$KIND\" copy=\"$KIND/measure-t-h\" kept=\"$KIND/bind-t-h\" \
                     earlier= summed= counted= made= mated= aside=\n\
                     staged=\"$KIND/measure.held\" paired=\"$KIND/bind.held\"\ntrap undo EXIT\n\
                     exec 7< \"$staged\" 8< \"$paired\"\n";
        let held = if row == "unset" { "" } else { held.as_str() };
        let script = [options, &undo, &stub, named, held, ahead, tail].concat();
        let (ended, output) = ran(dir, &script, &set);
        let copy = std::fs::symlink_metadata(kind.join("measure-t-h"));
        let removed = copy.as_ref().err().map(std::io::Error::kind);
        let wanted = (!left.iter().any(|(name, _)| name == "measure-t-h"))
            .then_some(std::io::ErrorKind::NotFound);
        assert_eq!(
            (ended, named_by_kind(held_by(&kind)), removed),
            (Some(1), left, wanted),
            "the first block, {how}: {output}"
        );
    }
}

#[test]
fn a_file_put_at_a_staging_name_behind_its_rename_stands_at_the_shell_s_end() {
    let [first, later] = blocks();
    let scratch = Scratch::new();
    let dir = scratch.path();
    let line = |block: &str, start: &str| {
        let found = block.lines().find(|line| line.starts_with(start));
        [found.unwrap_or_else(|| panic!("{start}")), "\n"].concat()
    };
    let counting = concat!(
        "mv() {\n  case \"${!#}\" in *.sha256) printf 'other\\n' > \"$KIND/units.held\"; return 1 ;; esac\n",
        "  command mv \"$@\"\n}\n",
        "kind=\"$KIND\" copy=\"$KIND/measure-t-h\" kept=\"$KIND/bind-t-h\" pair=\"$KIND/pair-t-h.sha256\"\n",
        "staged= paired= earlier= made= mated= aside=\n",
        "summed=\"$KIND/pair.held\" counted=\"$KIND/units.held\"\ntrap undo EXIT\n",
    );
    let listing = concat!(
        "mv() {\n  case \"${!#}\" in */start-form.lock) printf 'other\\n' > \"$KIND/closure.held\"; return 1 ;; esac\n",
        "  command mv \"$@\"\n}\n",
        "kind=\"$KIND\"\n  seeded= closure=\n",
    );
    let staged = "seeded=\"$KIND/start-form.held\" closure=\"$KIND/closure.held\"\nexec 7< \"$seeded\" 8< \"$closure\"\n";
    let mut rows = Vec::new();
    for (at, block) in [first, later].into_iter().enumerate() {
        let options = between(block, "set -e -o pipefail\n", "shopt -u nocasematch\n");
        let renames = [
            line(block, "mv -f -T \"$counted\" "),
            line(block, "mv -f -T \"$summed\" "),
        ];
        let held = [
            "exec 6< \"$summed\"\n".to_owned(),
            line(block, "test ! -f /dev/fd/6 || filed="),
            "exec 5< \"$counted\"\n".to_owned(),
            line(block, "test ! -f /dev/fd/5 || tallied="),
        ];
        let script = [
            options,
            function(block, "owned"),
            function(block, "undo"),
            counting,
            &held.concat(),
            &renames.concat(),
        ]
        .concat();
        // Block 1's trap removes the count file because block 1 staged it.
        let left = match at {
            0 => vec![("measure-t-h.units", "count"), ("units.held", "other")],
            _ => vec![("units.held", "other")],
        };
        let made = [("units.held", "count"), ("pair.held", "pair")];
        let how = format!("block {at}, the count file's staging name");
        rows.push((how, script, made.to_vec(), left));
    }
    let options = between(first, "set -e -o pipefail\n", "shopt -u nocasematch\n");
    let seeding = [
        line(first, "  trap 'owned \"$seeded\" "),
        staged.to_owned(),
        line(first, "  test ! -f /dev/fd/7 || sown="),
        line(first, "  test ! -f /dev/fd/8 || noted="),
        upto(first, "  mv -T \"$closure\" ", "  trap - EXIT\n").to_owned(),
    ];
    let script = [
        options,
        function(first, "owned"),
        listing,
        &seeding.concat(),
    ]
    .concat();
    let made = [("start-form.held", "lock"), ("closure.held", "listing")];
    let how = "block 0, the listing's staging name".to_owned();
    rows.push((how, script, made.to_vec(), vec![("closure.held", "other")]));
    for (row, (how, script, made, left)) in rows.into_iter().enumerate() {
        let kind = dir.join(format!("kind-{row}"));
        std::fs::create_dir(&kind).unwrap();
        for (name, text) in made {
            std::fs::write(kind.join(name), format!("{text}\n")).unwrap();
        }
        let (ended, output) = ran(dir, &script, &[("KIND", kind.as_os_str())]);
        let left: Vec<(String, String)> = (left.iter())
            .map(|(name, text)| ((*name).to_owned(), (*text).to_owned()))
            .collect();
        assert_eq!(
            (ended, held_by(&kind)),
            (Some(1), left),
            "{how}: the file put at the name its rename vacated stands: {output}"
        );
    }
}

#[test]
fn a_second_writer_s_file_at_a_recorded_name_stands_where_the_recorded_number_is_free_to_reuse() {
    let [first, _] = blocks();
    let scratch = Scratch::new();
    let dir = scratch.path();
    let line = |start: &str| {
        let found = first.lines().find(|line| line.starts_with(start));
        [found.unwrap_or_else(|| panic!("{start}")), "\n"].concat()
    };
    let options = between(first, "set -e -o pipefail\n", "shopt -u nocasematch\n");
    let reusing = concat!(
        "stat() {\n  local held\n",
        "  if test -n \"$foreign\" && test \"${!#}\" = \"$foreign\"; then\n",
        "    for held in /proc/$BASHPID/fd/*; do\n",
        "      test \"$(command stat -L -c %d:%i \"$held\" 2>/dev/null)\" != \"$recorded\" \\\n",
        "        || { command stat \"$@\"; return \"$?\"; }\n",
        "    done\n    printf '%s\\n' \"$recorded\"; return 0\n  fi\n",
        "  command stat \"$@\"\n}\n",
        "second() {\n  command rm -f -- \"$1\" && printf 'foreign\\n' > \"$1\" && foreign=\"$1\" recorded=\"$2\"\n}\n",
        "foreign= recorded=\n",
    );
    let refusing = |name: &str, replaced: &str, record: &str| {
        format!(
            "mv() {{\n  case \"${{!#}}\" in */{name}) second \"{replaced}\" \"{record}\"; return 1 ;; esac\n  \
             command mv \"$@\"\n}}\n"
        )
    };
    let following = concat!(
        "mv() {\n  command mv \"$@\" || return 1\n",
        "  case \"${!#}\" in */bind-t-h) second \"$earlier\" \"$aside\" ;; esac\n}\n",
    );
    let unlinking = "ln() {\n  second \"${!#}\" \"$aside\"\n  return 1\n}\n";
    let helpers = [function(first, "owned"), function(first, "undo"), reusing].concat();
    let publishing = [
        "kind=\"$KIND\" copy=\"$KIND/measure-t-h\" kept=\"$KIND/bind-t-h\" \
         earlier= summed= counted= made= mated= aside=\n\
         staged=\"$KIND/measure.held\" paired=\"$KIND/bind.held\"\ntrap undo EXIT\n\
         exec 7< \"$staged\" 8< \"$paired\"\n"
            .to_owned(),
        line("test ! -f /dev/fd/7 || made="),
        line("test ! -f /dev/fd/8 || mated="),
        line("test ! -e \"$copy\" || { "),
        line("test -z \"$aside\" || { earlier="),
        line("mv -f -T \"$staged\" "),
        line("mv -f -T \"$paired\" "),
    ]
    .concat();
    let release = line("if owned \"$earlier\" \"$aside\"; then rm ");
    let seeding = [
        "kind=\"$KIND\"\n  seeded= closure= sown= noted=\n".to_owned(),
        line("  trap 'owned \"$seeded\" "),
        "seeded=\"$KIND/start-form.held\" closure=\"$KIND/closure.held\"\n\
         exec 7< \"$seeded\" 8< \"$closure\"\n"
            .to_owned(),
        line("  test ! -f /dev/fd/7 || sown="),
        line("  test ! -f /dev/fd/8 || noted="),
        upto(
            first,
            "  chmod 0644 /dev/fd/7 /dev/fd/8\n",
            "  trap - EXIT\n",
        )
        .to_owned(),
    ]
    .concat();
    let copies = [
        ("measure-t-h", "standing"),
        ("measure.held", "staged"),
        ("bind.held", "binder"),
    ];
    let staged = [("start-form.held", "lock"), ("closure.held", "listing")];
    let fresh = ("measure.XXXXXX", "foreign");
    let rows = [
        (
            "the put-back, with the earlier copy's fresh name replaced at the binder's refused rename",
            [
                refusing("bind-t-h", "$earlier", "$aside"),
                publishing.clone(),
                "false\n".to_owned(),
            ],
            &copies[..],
            vec![("measure-t-h", "staged"), fresh],
        ),
        (
            "the trap's read of the fresh name, replaced ahead of the keep's refused link",
            [unlinking.to_owned(), publishing.clone(), String::new()],
            &copies[..],
            vec![("measure-t-h", "standing"), fresh],
        ),
        (
            "the removal of the fresh name, replaced behind both renames",
            [
                following.to_owned(),
                publishing,
                [release.as_str(), "false\n"].concat(),
            ],
            &copies[..],
            vec![("bind-t-h", "binder"), ("measure-t-h", "staged"), fresh],
        ),
        (
            "the trap's removal of the lock's staging name, replaced at the lock's refused rename",
            [
                refusing("start-form.lock", "$seeded", "$sown"),
                seeding.clone(),
                String::new(),
            ],
            &staged[..],
            vec![("start-form.held", "foreign")],
        ),
        (
            "the rollback of the listing's final name, replaced at the lock's refused rename",
            [
                refusing("start-form.lock", "$kind/closure.txt", "$noted"),
                seeding,
                String::new(),
            ],
            &staged[..],
            vec![("closure.txt", "foreign")],
        ),
    ];
    let mut moved = Vec::new();
    for (row, (how, parts, made, left)) in rows.into_iter().enumerate() {
        let kind = dir.join(format!("kind-{row}"));
        std::fs::create_dir(&kind).unwrap();
        for (name, text) in made {
            std::fs::write(kind.join(name), format!("{text}\n")).unwrap();
        }
        let [stub, body, tail] = parts;
        let script = [options, helpers.as_str(), &stub, &body, &tail].concat();
        let (ended, output) = ran(dir, &script, &[("KIND", kind.as_os_str())]);
        let named = |(name, text): (String, String)| {
            let made_fresh = (name.strip_prefix("measure.")).is_some_and(|rest| rest.len() == 6);
            match made_fresh {
                true => ("measure.XXXXXX".to_owned(), text),
                false => (name, text),
            }
        };
        let mut held: Vec<(String, String)> = held_by(&kind).into_iter().map(named).collect();
        held.sort();
        let left: Vec<(String, String)> = (left.iter())
            .map(|(name, text)| ((*name).to_owned(), (*text).to_owned()))
            .collect();
        if (ended, &held) != (Some(1), &left) {
            moved.push(format!("{how}: exit {ended:?} with {held:?}: {output}"));
        }
    }
    assert!(moved.is_empty(), "{moved:#?}");
}

#[test]
fn the_open_of_a_fifo_at_the_earlier_copy_s_name_ends_at_a_term_signal() {
    let [first, _] = blocks();
    let scratch = Scratch::new();
    let dir = scratch.path();
    let kind = dir.join("kind");
    std::fs::create_dir(&kind).unwrap();
    fifo(&kind.join("measure-t-h"));
    let options = between(first, "set -e -o pipefail\n", "shopt -u nocasematch\n");
    let from = "exec 5< /dev/fd/5\n";
    let span = upto(first, from, "mv -f -T \"$staged\" ");
    let span = span
        .strip_prefix(from)
        .expect("the span behind the count file's open");
    assert!(span.contains("exec 4< \"$copy\""), "{span}");
    let script = [
        options,
        function(first, "owned"),
        "kind=\"$KIND\" copy=\"$KIND/measure-t-h\" earlier= aside=\n(\n",
        span,
        ") &\nwaiter=$!\nsleep 1\nkill -TERM \"$waiter\"\n",
        "( trap 'kill \"$nap\" 2> /dev/null; exit' TERM; sleep 5 & nap=$!\n",
        "  wait \"$nap\" && kill -KILL \"$waiter\" ) > /dev/null 2>&1 &\nwatch=$!\n",
        "set +e\nwait \"$waiter\"\ncode=$?\n",
        "kill \"$watch\" 2> /dev/null\nwait \"$watch\" 2> /dev/null\n",
        "printf 'ended %s\\n' \"$code\"\n",
        "printf 'left %s\\n' \"$(jobs -pr | wc -l)\"\n",
    ]
    .concat();
    let (ended, output) = ran(dir, &script, &[("KIND", kind.as_os_str())]);
    assert_eq!(ended, Some(0), "{output}");
    assert!(
        output.contains("ended 143\n"),
        "the open's wait ends at TERM: {output}"
    );
    assert!(output.contains("left 0\n"), "{output}");
}

#[test]
fn a_file_at_a_staging_name_that_holds_no_file_the_block_recorded_stands_at_the_shell_s_end() {
    let [first, _] = blocks();
    let scratch = Scratch::new();
    let dir = scratch.path();
    let line = |block: &str, start: &str| {
        let found = block.lines().find(|line| line.starts_with(start));
        [found.unwrap_or_else(|| panic!("{start}")), "\n"].concat()
    };
    let vacating = concat!(
        "mv() {\n  command mv \"$@\" || return\n",
        "  if test \"${@: -2:1}\" = \"$VACATED\"; then printf 'other\\n' > \"$VACATED\"; return 1; fi\n}\n",
    );
    let reporting =
        "mv() {\n  command mv \"$@\" || return\n  test \"${@: -2:1}\" != \"$VACATED\"\n}\n";
    let refusing =
        "mv() {\n  test \"${@: -2:1}\" != \"$VACATED\" || return 1\n  command mv \"$@\"\n}\n";
    let taken = |pattern: &str| {
        format!(
            "mktemp() {{\n  local made\n  made=\"$(command mktemp \"$@\")\" || return 1\n  \
             case \"$made\" in */{pattern}.*) printf 'other\\n' > \"$made\" ;; esac\n  \
             printf '%s\\n' \"$made\"\n}}\n"
        )
    };
    let named = "kind=\"$KIND\" copy=\"$KIND/measure-t-h\" kept=\"$KIND/bind-t-h\" pair=\"$KIND/pair-t-h.sha256\"\n";
    let staged = concat!(
        "staged=\"$KIND/measure.held\" paired=\"$KIND/bind.held\" ",
        "summed=\"$KIND/pair.held\" counted=\"$KIND/units.held\"\n",
        "exec 7< \"$staged\" 8< \"$paired\"\n",
    );
    let files = [
        ("measure-t-h", "standing"),
        ("measure.held", "staged"),
        ("bind.held", "binder"),
        ("pair.held", "pair"),
        ("units.held", "count"),
    ];
    let (other, binder, copy) = ("other", ("bind-t-h", "binder"), ("measure-t-h", "staged"));
    let (count, pair) = (("measure-t-h.units", "count"), ("pair-t-h.sha256", "pair"));
    let mut rows = Vec::new();
    let block = first;
    let options = between(block, "set -e -o pipefail\n", "shopt -u nocasematch\n");
    let helpers = [
        function(block, "fresh"),
        function(block, "owned"),
        function(block, "undo"),
    ];
    let held = [
        staged.to_owned(),
        line(block, "test ! -f /dev/fd/7 || made="),
        line(block, "test ! -f /dev/fd/8 || mated="),
        "exec 6< \"$summed\"\n".to_owned(),
        line(block, "test ! -f /dev/fd/6 || filed="),
        "exec 5< \"$counted\"\n".to_owned(),
        line(block, "test ! -f /dev/fd/5 || tallied="),
    ];
    let renames = between(
        block,
        "test ! -e \"$copy\" || { exec 4< ",
        "mv -f -T \"$summed\" \"$pair\"\n",
    );
    let script = [
        options,
        &helpers.concat(),
        vacating,
        named,
        &line(block, "staged= paired= earlier= "),
        &line(block, "trap undo EXIT"),
        &held.concat(),
        renames,
    ]
    .concat();
    for (vacated, left) in [
        (
            "measure.held",
            vec![("measure-t-h", "standing"), ("measure.held", other)],
        ),
        ("bind.held", vec![binder, ("bind.held", other), copy]),
        (
            "units.held",
            vec![binder, copy, count, ("units.held", other)],
        ),
        (
            "pair.held",
            vec![binder, copy, count, pair, ("pair.held", other)],
        ),
    ] {
        let how = format!(
            "the first block, the rename from `{vacated}` made and then reported as failed"
        );
        rows.push((how, script.clone(), vacated, files.to_vec(), left));
    }
    let earlier_pair = ("pair-t-h.sha256", "earlier pair");
    for (stub, how, left) in [
        (
            reporting,
            "the pair file's rename made and then reported as failed: this run's pair file stands",
            vec![binder, copy, count, pair],
        ),
        (
            refusing,
            "the pair file's rename refused: the earlier pair file stands",
            vec![binder, copy, count, earlier_pair],
        ),
    ] {
        let script = [
            options,
            &helpers.concat(),
            stub,
            named,
            &line(block, "staged= paired= earlier= "),
            &line(block, "trap undo EXIT"),
            &held.concat(),
            renames,
        ]
        .concat();
        let mut made = files.to_vec();
        made.push(earlier_pair);
        rows.push((
            format!("the first block, {how}"),
            script,
            "pair.held",
            made,
            left,
        ));
    }
    let opened = [
        options,
        &helpers.concat(),
        &taken("measure"),
        named,
        between(
            block,
            "staged= paired= earlier= ",
            "\ntest ! -f /dev/fd/7 || made=\"$(stat -L -c %d:%i /dev/fd/7)\"\n",
        ),
    ]
    .concat();
    let how =
        "the first block, a file put at the measure staging name ahead of the open".to_owned();
    rows.push((how, opened, "", vec![], vec![("measure.XXXXXX", other)]));
    let relinking = concat!(
        "mv() {\n  case \"${!#}\" in *.units) return 1 ;; esac\n  command mv \"$@\"\n}\n",
        "rm() {\n  command rm \"$@\" || return\n",
        "  if test \"${!#}\" = \"$earlier\"; then command ln -T -- \"$KIND-other\" \"$earlier\"; fi\n}\n",
    );
    let released = [
        options,
        &helpers.concat(),
        relinking,
        named,
        &line(block, "staged= paired= earlier= "),
        &line(block, "trap undo EXIT"),
        &held.concat(),
        "command ln -T -- \"$KIND/measure-t-h\" \"$KIND-other\"\n",
        renames,
    ]
    .concat();
    let how = String::from(
        "the first block, another name of the earlier copy linked at its fresh name behind the keep's removal of \
         that name, and the count file's rename refused",
    );
    let left = vec![binder, copy, ("measure.XXXXXX", "standing")];
    rows.push((how, released, "", files.to_vec(), left));
    let options = between(first, "set -e -o pipefail\n", "shopt -u nocasematch\n");
    let helpers = [function(first, "fresh"), function(first, "owned")].concat();
    let seeding = [
        line(first, "  seeded= closure="),
        line(first, "  trap 'owned \"$seeded\" "),
        "seeded=\"$KIND/start-form.held\" closure=\"$KIND/closure.held\"\n".to_owned(),
        "exec 7< \"$seeded\" 8< \"$closure\"\n".to_owned(),
        line(first, "  test ! -f /dev/fd/7 || sown="),
        line(first, "  test ! -f /dev/fd/8 || noted="),
        upto(first, "  mv -T \"$closure\" ", "  trap - EXIT\n").to_owned(),
    ]
    .concat();
    let seeded = [("start-form.held", "lock"), ("closure.held", "listing")];
    let (lock, listing) = (("start-form.lock", "lock"), ("closure.txt", "listing"));
    let unread = [
        reporting,
        "stat() {\n  case \"${!#}\" in */start-form.lock) return 1 ;; esac\n  command stat \"$@\"\n}\n",
    ]
    .concat();
    for (stub, vacated, how, left) in [
        (
            vacating,
            "start-form.held",
            "the lock file's rename made and then reported as failed, with a file put at its staging name",
            vec![listing, ("start-form.held", other), lock],
        ),
        (
            reporting,
            "start-form.held",
            "the lock file's rename made and then reported as failed",
            vec![listing, lock],
        ),
        (
            unread.as_str(),
            "start-form.held",
            "the lock file's rename made and then reported as failed, with the read of start-form.lock failing",
            vec![listing, lock],
        ),
        (
            refusing,
            "start-form.held",
            "the lock file's rename refused",
            vec![],
        ),
        (
            vacating,
            "closure.held",
            "the listing's rename made and then reported as failed, with a file put at its staging name",
            vec![("closure.held", other), listing],
        ),
    ] {
        let script = [options, &helpers, stub, "kind=\"$KIND\"\n", &seeding].concat();
        rows.push((
            format!("block 0, {how}"),
            script,
            vacated,
            seeded.to_vec(),
            left,
        ));
    }
    let opened = [
        options,
        &helpers,
        &taken("start-form"),
        "kind=\"$KIND\"\n",
        between(first, "  seeded= closure=", "  fresh \"$seeded\" 7\n"),
    ]
    .concat();
    let how = "block 0, a file put at the lock file's staging name ahead of the open".to_owned();
    rows.push((how, opened, "", vec![], vec![("start-form.XXXXXX", other)]));
    let random = |name: &str| {
        let (stem, rest) = name.rsplit_once('.').unwrap_or((name, ""));
        let fresh = rest.len() == 6 && rest.bytes().all(|byte| byte.is_ascii_alphanumeric());
        match fresh && rest != "sha256" {
            true => format!("{stem}.XXXXXX"),
            false => name.to_owned(),
        }
    };
    for (row, (how, script, vacated, made, left)) in rows.into_iter().enumerate() {
        let kind = dir.join(format!("kind-{row}"));
        std::fs::create_dir(&kind).unwrap();
        for (name, text) in made {
            std::fs::write(kind.join(name), format!("{text}\n")).unwrap();
        }
        let vacated = kind.join(vacated);
        let set = [("KIND", kind.as_os_str()), ("VACATED", vacated.as_os_str())];
        let (ended, output) = ran(dir, &script, &set);
        let held: Vec<(String, String)> = (held_by(&kind).into_iter())
            .map(|(name, text)| (random(&name), text))
            .collect();
        let left: Vec<(String, String)> = (left.iter())
            .map(|(name, text)| ((*name).to_owned(), (*text).to_owned()))
            .collect();
        assert_eq!(
            (ended, held),
            (Some(1), left),
            "{how}: the cleanup removes a staging name only while it holds the file the block recorded: {output}"
        );
    }
}

#[test]
fn the_final_check_reads_each_final_name_s_identity_and_the_bytes_through_the_block_s_descriptors()
{
    let [first, _] = blocks();
    let scratch = Scratch::new();
    let dir = scratch.path();
    let line = |block: &str, start: &str| {
        let found = block.lines().find(|line| line.starts_with(start));
        [found.unwrap_or_else(|| panic!("{start}")), "\n"].concat()
    };
    let (measure, binder) = ("staged\n", "binder\n");
    let (measure_sum, binder_sum) = (sha256_of(measure.as_bytes()), sha256_of(binder.as_bytes()));
    let rows = format!("{measure_sum}  measure-t-h\n{binder_sum}  bind-t-h\n");
    let units = format!("{measure_sum}  codegen-units=1\n");
    let named = concat!(
        "kind=\"$KIND\" copy=\"$KIND/measure-t-h\" kept=\"$KIND/bind-t-h\" pair=\"$KIND/pair-t-h.sha256\" ",
        "sums=sums\n",
    );
    let staged = concat!(
        "staged=\"$KIND/measure.held\" paired=\"$KIND/bind.held\" ",
        "summed=\"$KIND/pair.held\" counted=\"$KIND/units.held\"\n",
        "exec 7< \"$staged\" 8< \"$paired\" 6< \"$summed\" 5< \"$counted\"\n",
        "digest=\"$(sha256sum < /dev/fd/7)\" second=\"$(sha256sum < /dev/fd/8)\"\n",
    );
    let swapping = |swap: &str| {
        format!(
            "trap() {{\n  builtin trap \"$@\" || return\n  test \"$1:$2\" != -:HUP || {{ {swap}; }}\n}}\n"
        )
    };
    let same = |name: &str| {
        format!(
            "command cp -- \"{name}\" \"$KIND/same\" && command mv -f -T \"$KIND/same\" \"{name}\""
        )
    };
    let said = " does not hold the file this block staged for it";
    const PROBED_SAID: &str = " does not hold the bytes of the probed file";
    const COUNT_SAID: &str = " does not hold the digest of ";
    const BINDER_SAID: &str = " does not hold the bytes of the copied binder";
    const PAIR_SAID: &str = " does not hold the digests of ";
    let block = first;
    let options = between(block, "set -e -o pipefail\n", "shopt -u nocasematch\n");
    let helpers = [function(block, "owned"), function(block, "undo")].concat();
    let held = [
        staged.to_owned(),
        line(block, "test ! -f /dev/fd/7 || made="),
        line(block, "test ! -f /dev/fd/8 || mated="),
        line(block, "test ! -f /dev/fd/6 || filed="),
        line(block, "test ! -f /dev/fd/5 || tallied="),
    ]
    .concat();
    let from = block
        .find(&format!("\n{IGNORED}\n"))
        .expect("the ignored signals")
        + 1;
    let tail = block[from..].strip_suffix("\n)").expect("the block's end");
    let grown = |name: &str| format!("printf 'other\\n' >> \"{name}\"");
    let swaps = [
        ("no swap", ":".to_owned(), Some(0), None),
        (
            "the binder's final name replaced by a file of the same bytes",
            same("$kept"),
            Some(1),
            Some(said),
        ),
        (
            "the measure copy's final name replaced by a file of the same bytes",
            same("$copy"),
            Some(1),
            Some(said),
        ),
        (
            "the pair file replaced by a file of the same bytes",
            same("$pair"),
            Some(1),
            Some(said),
        ),
        (
            "the count file replaced by a file of the same bytes",
            same("$copy.units"),
            Some(1),
            Some(said),
        ),
        (
            "the binder's final name replaced by a sparse file of one tebibyte",
            "command rm -f -- \"$kept\" && command truncate -s 1T -- \"$kept\"".to_owned(),
            Some(1),
            Some(said),
        ),
        (
            "the measure copy's bytes changed in place behind the renames",
            grown("$copy"),
            Some(1),
            Some(PROBED_SAID),
        ),
        (
            "the count file's bytes changed in place behind the renames",
            grown("$copy.units"),
            Some(1),
            Some(COUNT_SAID),
        ),
        (
            "the binder's bytes changed in place behind the renames",
            grown("$kept"),
            Some(1),
            Some(BINDER_SAID),
        ),
        (
            "the pair file's bytes changed in place behind the renames",
            grown("$pair"),
            Some(1),
            Some(PAIR_SAID),
        ),
    ];
    for (row, (how, swap, code, refusal)) in swaps.into_iter().enumerate() {
        let kind = dir.join(format!("kind-{row}"));
        std::fs::create_dir(&kind).unwrap();
        for (name, text) in [
            ("measure.held", measure),
            ("bind.held", binder),
            ("pair.held", rows.as_str()),
            ("units.held", units.as_str()),
        ] {
            std::fs::write(kind.join(name), text).unwrap();
        }
        let script = [
            options,
            &helpers,
            &swapping(&swap),
            named,
            &line(block, "staged= paired= earlier= "),
            &line(block, "trap undo EXIT"),
            &held,
            tail,
            "\n",
        ]
        .concat();
        let set = [("KIND", kind.as_os_str())];
        let bound = ["timeout", "-k", "5", "30"];
        let (ended, output) = ran_under(dir, &script, &set, &bound);
        let messages: Vec<&str> = [said, PROBED_SAID, COUNT_SAID, BINDER_SAID, PAIR_SAID]
            .into_iter()
            .filter(|message| output.contains(message))
            .collect();
        assert_eq!(
            (
                ended,
                messages,
                output.lines().any(|line| line.starts_with("trees ")),
            ),
            (code, refusal.into_iter().collect(), refusal.is_none()),
            "the first block, {how}: the final check reads each final name once, without following a \
             link, and the bytes through the block's descriptors, within 30 seconds, and names the \
             file whose bytes differ: {output}"
        );
    }
}

#[test]
fn the_seeding_and_each_later_read_start_the_kind_s_receipt_tool_and_end_where_it_refuses() {
    let [first, later] = blocks();
    let scratch = Scratch::new();
    let dir = scratch.path();
    launched(dir);
    let refuses = dir.join("scripts/tool.sh.refuses");
    let refusal = "kind-receipt: the row's refusal\n";
    let set_up = |block: &'static str| {
        let options = between(block, "set -e -o pipefail\n", "shopt -u nocasematch\n");
        let exported = "export CARGO_RESOLVER_LOCKFILE_PATH=/elsewhere/Cargo.lock\n";
        [
            exported,
            options,
            function(block, "regular"),
            function(block, "fresh"),
            function(block, "owned"),
        ]
        .concat()
    };
    let (_, head) = TREES.split_once('-').expect("two ids");
    let kind = dir.join("kestrike-kind");
    let tree = dir.join("tree");
    std::fs::create_dir(&tree).unwrap();
    let (lock, listing) = ("adapted-lock\n", "a v1\nb v1\n");
    std::fs::write(tree.join("Cargo.lock"), lock).unwrap();
    let named = format!("kind=\"$KIND\" head={head} root=\"$ROOT\"\n");
    let rooted = ("ROOT", dir.as_os_str());
    let set = [("KIND", kind.as_os_str()), ("LISTING", os(listing)), rooted];
    let seeded = |kind: &std::path::Path| {
        format!(
            "kind-receipt seed {} {head} {} {} ",
            kind.display(),
            sha256_of(lock.as_bytes()),
            sha256_of(listing.as_bytes())
        )
    };
    let checked = |kind: &std::path::Path| format!("kind-receipt check {} ", kind.display());
    let started = |word: &str| format!("kind-receipt {word} {} ", kind.display());

    let staging = between(
        first,
        "  seeded= closure= sown= noted=\n",
        "  trap - EXIT\n",
    );
    let behind =
        "  printf 'start-form.lock is seeded from the tracked Cargo.lock of %s\\n' \"$head\"\n";
    let tail = between(first, "  trap - EXIT\n", behind);
    let tail = tail.strip_prefix("  trap - EXIT\n").expect("the tail");
    let listed = "listing() { printf '%s' \"$LISTING\"; }\nmkdir \"$kind\"\n";
    let seeding =
        |between_them: &str| [&set_up(first), &named, listed, staging, between_them, tail].concat();
    let (code, output) = ran(&tree, &seeding(""), &set);
    let said = format!("start-form.lock is seeded from the tracked Cargo.lock of {head}\n");
    assert_eq!(
        (code, output.as_str()),
        (Some(0), said.as_str()),
        "a seeding"
    );
    assert_eq!(
        calls(dir),
        [seeded(&kind), checked(&kind)],
        "a seeding starts the tool twice, with its own digests and with no lock file path set"
    );
    assert_eq!(
        held_by(&kind),
        [
            ("closure.txt".to_owned(), "a v1".to_owned()),
            ("start-form.lock".to_owned(), "adapted-lock".to_owned()),
        ],
        "the kind holds the lock and the listing"
    );
    let mode_of = |path: &std::path::Path| {
        let meta = std::fs::symlink_metadata(path).ok();
        meta.map(|meta| meta.permissions().mode() & 0o7777)
    };
    assert_eq!(
        ["closure.txt", "start-form.lock"].map(|name| mode_of(&kind.join(name))),
        [Some(0o644); 2],
        "the seeding sets both staged files' mode to 0644"
    );
    let seed = dir.join("kestrike-kind.seed");
    std::fs::write(&seed, "an earlier receipt\n").unwrap();
    let standing = first.lines().find(|line| *line == STANDING);
    let again = [
        &set_up(first),
        &named,
        standing.expect("the refusal"),
        "\necho on\n",
    ]
    .concat();
    let (code, output) = ran(&tree, &again, &set);
    let told = format!(
        "{} stands, the receipt of an earlier seeding\n",
        seed.display()
    );
    assert_eq!(
        (code, output, calls(dir)),
        (Some(1), told, Vec::new()),
        "a seeding beside a standing receipt"
    );
    let beside = |name: &str| {
        let place = dir.join(name);
        std::fs::create_dir(&place).unwrap();
        place.join("kind")
    };
    for (source, place, exchange) in [
        (
            "a listing",
            "window-listing",
            "printf 'a v1\\nc v2\\n' > \"$kind/closure.txt\"\n",
        ),
        (
            "a lock",
            "window-lock",
            "printf 'other-lock\\n' > \"$kind/start-form.lock\"\n",
        ),
    ] {
        let swapped = beside(place);
        let given = [("KIND", swapped.as_os_str()), set[1], rooted];
        let (code, output) = ran(&tree, &seeding(exchange), &given);
        assert_eq!(
            (code, output.as_str()),
            (Some(0), said.as_str()),
            "{source} replaced"
        );
        assert_eq!(
            calls(dir),
            [seeded(&swapped), checked(&swapped)],
            "{source} replaced in the kind between its rename and the receipt: the receipt's \
             digests are the seeding's own bytes'"
        );
    }
    let spaced = beside("a kind, spaced $'so'");
    let given = [("KIND", spaced.as_os_str()), set[1], rooted];
    let (code, output) = ran(&tree, &seeding(""), &given);
    assert_eq!(
        (code, output.as_str(), calls(dir)),
        (
            Some(0),
            said.as_str(),
            vec![seeded(&spaced), checked(&spaced)]
        ),
        "a kind under a directory whose name holds spaces, a comma and quotes"
    );
    for (word, started) in [("seed", 1), ("check", 2)] {
        let ended = beside(&format!("refused-{word}"));
        std::fs::write(&refuses, format!("{word}\n")).unwrap();
        let given = [("KIND", ended.as_os_str()), set[1], rooted];
        let (code, output) = ran(&tree, &seeding(""), &given);
        std::fs::remove_file(&refuses).unwrap();
        assert_eq!(
            (code, output.as_str()),
            (Some(1), refusal),
            "a seeding whose tool refuses its {word}"
        );
        assert_eq!(
            calls(dir),
            [seeded(&ended), checked(&ended)][..started],
            "{word}"
        );
    }
    let victim = dir.join("victim");
    std::fs::write(&victim, "victim\n").unwrap();
    std::fs::set_permissions(&victim, PermissionsExt::from_mode(0o600)).unwrap();
    let stands = || (std::fs::read_to_string(&victim).ok(), mode_of(&victim));
    let untouched = (Some("victim\n".to_owned()), Some(0o600));
    assert_eq!(stands(), untouched, "the victim of mode 0600");
    let fenced = ("VICTIM", victim.as_os_str());
    let absent = dir.join("absent");
    for (staged, pattern) in [("the listing's", "closure"), ("the lock's", "start-form")] {
        let relinked = |ln: &str| {
            format!(
                "mktemp() {{\n  local made\n  made=\"$(command mktemp \"$@\")\" || return 1\n  \
                 case \"$made\" in */{pattern}.*) rm -f -- \"$made\" && {ln} \"$VICTIM\" \"$made\" \
                 || return 1 ;; esac\n  printf '%s\\n' \"$made\"\n}}\n"
            )
        };
        let exchanged = at_the_read(&format!(
            "case \"$name\" in */{pattern}.*) {EXCHANGED} ;; esac"
        ));
        let replaced = at_the_read(&format!(
            "case \"$name\" in */{pattern}.*) {REPLACED} ;; esac"
        ));
        let shapes = [
            ("a link", String::new(), "ln -s", "linked", REFUSED_OPEN),
            (
                "the staged file exchanged for a link at the check's read of the name",
                exchanged,
                ":",
                "swapped",
                REFUSED_CHECK,
            ),
            (
                "the staged file replaced by an empty regular file of one name at the check's read of the name",
                replaced,
                ":",
                "replaced",
                REFUSED_CHECK,
            ),
            ("a hard link", String::new(), "ln", "hard", REFUSED_OPEN),
        ];
        let planted_at = |kind: &std::path::Path| -> Vec<(String, String)> {
            let held = held_by(kind).into_iter();
            let named = held.map(|(name, text)| match name.split_once('.') {
                Some((stem, _)) => (format!("{stem}.XXXXXX"), text),
                None => (name, text),
            });
            named.collect()
        };
        let stood = |text: &str| vec![(format!("{pattern}.XXXXXX"), text.to_owned())];
        for (how, swap, ln, name, refusal) in shapes {
            let planted = beside(&format!("{name}-{pattern}"));
            let given = [("KIND", planted.as_os_str()), set[1], rooted, fenced];
            let script = [swap.as_str(), relinked(ln).as_str(), seeding("").as_str()].concat();
            let (code, output) = ran(&tree, &script, &given);
            assert_eq!(
                stands(),
                untouched,
                "{how} at {staged} staging name leaves its target's bytes and mode: {output}"
            );
            let at = format!("{}/{pattern}.", planted.display());
            let refused = |line: &str| line.contains(&at) && line.ends_with(refusal);
            assert!(
                code == Some(1) && output.lines().any(refused) && !output.contains(&said),
                "{how} at {staged} staging name: {output}"
            );
            let left = match name {
                "hard" => "victim",
                "replaced" => "",
                _ => "no regular file",
            };
            assert_eq!(
                (planted_at(&planted), calls(dir)),
                (stood(left), Vec::<String>::new()),
                "{how} at {staged} staging name: the seeding leaves the planted entry at its name, \
                 no file of its own and no kept file, and starts no tool: {output}"
            );
        }
        let dangling = beside(&format!("dangling-{pattern}"));
        let nowhere = ("VICTIM", absent.as_os_str());
        let given = [("KIND", dangling.as_os_str()), set[1], rooted, nowhere];
        let script = [relinked("ln -s"), seeding("")].concat();
        let (code, output) = ran(&tree, &script, &given);
        assert!(
            code == Some(1)
                && std::fs::symlink_metadata(&absent).is_err()
                && planted_at(&dangling) == stood("no regular file")
                && calls(dir).is_empty(),
            "a link at {staged} staging name to no file ends the seeding, which creates none: \
             {output}"
        );
    }
    for stub in ["cp", "tee", "chmod"] {
        let late = beside(&format!("relinked-at-{stub}"));
        let behind_the_checks = format!(
            "{stub}() {{\n  rm -f -- \"$seeded\" \"$closure\" || return 1\n  \
             ln -s \"$VICTIM\" \"$seeded\" && ln -s \"$VICTIM\" \"$closure\" || return 1\n  \
             command {stub} \"$@\"\n}}\n"
        );
        let given = [("KIND", late.as_os_str()), set[1], rooted, fenced];
        let script = [behind_the_checks, seeding("")].concat();
        let (code, output) = ran(&tree, &script, &given);
        assert_eq!(
            stands(),
            untouched,
            "links put at both staging names behind the checks, ahead of `{stub}`, leave their \
             target's bytes and mode: {output}"
        );
        let link = |name: &str| std::fs::read_link(late.join(name)).ok();
        assert_eq!(
            (
                code,
                link("closure.txt"),
                link("start-form.lock"),
                calls(dir)
            ),
            (
                Some(0),
                Some(victim.clone()),
                Some(victim.clone()),
                vec![seeded(&late), checked(&late)]
            ),
            "that seeding installs the links and hands the kind to the tool's check: {output}"
        );
    }
    let stubbed = |stub: &str| {
        let made = "mkdir \"$kind\"\n";
        let listing = function(first, "listing");
        [&set_up(first), listing, &named, stub, made, staging, tail].concat()
    };
    let failing = "cargo() { printf 'a v1\\nb v1\\n'; return 1; }\n";
    let unlisted = beside("listing-failed");
    let given = [("KIND", unlisted.as_os_str()), set[1], rooted];
    let (code, output) = ran(&tree, &stubbed(failing), &given);
    assert!(
        code == Some(1)
            && !output.contains(&said)
            && held_by(&unlisted).is_empty()
            && calls(dir).is_empty(),
        "a seeding whose `cargo tree` fails leaves no staged file and no kept file, and starts no tool: {output}"
    );
    let passing = failing.replacen("; return 1; }", "; }", 1);
    assert_ne!(passing, failing);
    let relisted = beside("listing-passed");
    let given = [("KIND", relisted.as_os_str()), set[1], rooted];
    let (code, output) = ran(&tree, &stubbed(&passing), &given);
    assert_eq!(
        (code, output.as_str(), calls(dir)),
        (
            Some(0),
            said.as_str(),
            vec![seeded(&relisted), checked(&relisted)]
        ),
        "the same seeding where the stand-in for `cargo tree` passes"
    );

    let compared = between(
        later,
        "regular \"$kind/start-form.lock\" \"$kind/closure.txt\"\n",
        concat!(compare!(), "\n"),
    );
    let at_first = [
        &set_up(later),
        &named,
        "listed=\"$LISTED\"\n",
        compared,
        "echo passed\n",
    ]
    .concat();
    let summed = [SUMS, "\n"].concat();
    let at_second = |block: &'static str| {
        let held = between(block, &[LOCKSUM, "\n"].concat(), &summed);
        [
            &set_up(block),
            &named,
            held,
            "printf '%s\\n' \"$sums\"\necho passed\n",
        ]
        .concat()
    };
    assert_eq!(
        at_second(first),
        at_second(later),
        "the second read's lines are the same text in both publishing blocks"
    );
    assert!(at_second(later).contains(&DIGESTS.join("\n")));
    let further = between(
        first,
        "if test -e \"$kind/start-form.lock\"; then\n",
        concat!("  ", compare!(), "\n"),
    );
    let relisting = "listing() { printf '%s' \"$LISTING\"; }\n";
    let at_copy = [
        &set_up(first),
        &named,
        relisting,
        "rm -f Cargo.lock\n",
        further,
        "  echo passed\nfi\ncmp Cargo.lock \"$kind/start-form.lock\"\n",
    ]
    .concat();
    let digests = {
        let kind = kind.display();
        format!(
            "{}  {kind}/start-form.lock\n{}  Cargo.lock\n{}  {kind}/closure.txt\npassed\n",
            sha256_of(lock.as_bytes()),
            sha256_of(lock.as_bytes()),
            sha256_of(listing.as_bytes())
        )
    };
    let listed = [("LISTED", os(listing.trim_end()))];
    let set = [&set[..], &listed[..]].concat();
    let unfed = "cmp: EOF on - which is empty\n";
    type Row<'a> = (&'a str, &'a String, &'a str, &'a [&'a str], &'a [&'a str]);
    let rows: [Row; 3] = [
        (
            "a later build's first read",
            &at_first,
            "passed\n",
            &["listing"],
            &[unfed],
        ),
        (
            "a publishing block's second read",
            &at_second(later),
            digests.as_str(),
            &["lock", "listing"],
            &["", ""],
        ),
        (
            "a further tree's copy of the kept lock and its compare",
            &at_copy,
            "passed\n",
            &["lock", "listing"],
            &["", unfed],
        ),
    ];
    for (read, script, passed, words, unread) in rows {
        let starts = |count: usize| -> Vec<String> {
            words[..count].iter().map(|word| started(word)).collect()
        };
        let (code, output) = ran(&tree, script, &set);
        assert_eq!(
            (code, output.as_str(), calls(dir)),
            (Some(0), passed, starts(words.len())),
            "{read}, where the tool passes: it starts the tool once for each kept file it takes, \
             with no lock file path set"
        );
        for (at, word) in words.iter().enumerate() {
            std::fs::write(&refuses, format!("{word}\n")).unwrap();
            let (code, output) = ran(&tree, script, &set);
            std::fs::remove_file(&refuses).unwrap();
            assert_eq!(
                (code, output, calls(dir)),
                (Some(1), format!("{refusal}{}", unread[at]), starts(at + 1)),
                "{read}, where the tool refuses its word {word}"
            );
        }
    }
    std::fs::write(tree.join("Cargo.lock"), lock).unwrap();

    let kept = dir.join("receipt");
    let mut pair = String::new();
    for (name, text) in [(MEASURE, "measure\n"), (BINDER, "binder\n")] {
        std::fs::write(kind.join(name), text).unwrap();
        pair += &format!("{}  {name}\n", sha256_of(text.as_bytes()));
    }
    let count = format!("{}  codegen-units=1\n", sha256_of(b"measure\n"));
    std::fs::write(&kept, format!("trees {TREES}\n{pair}{count}")).unwrap();
    std::fs::write(kind.join(PAIR), &pair).unwrap();
    std::fs::write(kind.join(COUNT), &count).unwrap();
    std::fs::write(kind.join(".publish.lock"), "").unwrap();
    let taken = vec![
        (BINDER.to_owned(), "binder".to_owned()),
        (MEASURE.to_owned(), "measure".to_owned()),
    ];
    let fresh = std::cell::Cell::new(0);
    let read_in = |at: &std::path::Path, named: &std::ffi::OsStr, text: &str| {
        fresh.set(fresh.get() + 1);
        let into = dir.join(format!("into-{}", fresh.get()));
        std::fs::create_dir(&into).unwrap();
        let set = [
            ("kind", named),
            ("trees", os(TREES)),
            ("into", into.as_os_str()),
            ("receipt", kept.as_os_str()),
        ];
        let (code, output) = ran(at, &[text, "\n"].concat(), &set);
        (code, held_by(&into), output)
    };
    let read =
        |named: &std::ffi::OsStr, option: &str| read_in(dir, named, &[option, reader()].concat());
    let physical = std::fs::canonicalize(&kind).unwrap();
    for named in [
        kind.as_os_str(),
        os("kestrike-kind"),
        os("./kestrike-kind/"),
    ] {
        let (code, copies, output) = read(named, "");
        assert_eq!(
            (code, copies, output.ends_with(&count), calls(dir)),
            (Some(0), taken.clone(), true, vec![checked(&physical)]),
            "the reader on {named:?}, where the tool passes: {output}"
        );
        std::fs::write(&refuses, "check\n").unwrap();
        let (code, copies, output) = read(named, "");
        std::fs::remove_file(&refuses).unwrap();
        assert_eq!(
            (code, copies, output.as_str(), calls(dir)),
            (Some(1), Vec::new(), refusal, vec![checked(&physical)]),
            "the reader on {named:?}, where the tool refuses"
        );
    }
    let exported = "export CARGO_RESOLVER_LOCKFILE_PATH=/elsewhere/Cargo.lock\n";
    let (code, copies, output) = read(kind.as_os_str(), exported);
    assert_eq!(
        (code, copies, calls(dir)),
        (Some(0), taken.clone(), vec![checked(&physical)]),
        "the reader under an exported lock file path: {output}"
    );

    let ended = dir.join("ended\n");
    std::fs::create_dir(&ended).unwrap();
    for name in [MEASURE, BINDER, PAIR, COUNT, ".publish.lock"] {
        std::fs::copy(kind.join(name), ended.join(name)).unwrap();
    }
    let (code, copies, output) = read(ended.as_os_str(), "");
    let started = calls(dir);
    assert_eq!(
        (code, copies, started.len()),
        (Some(0), taken.clone(), 1),
        "a kind whose name ends at a line end: {output}"
    );
    assert_eq!(
        started,
        [checked(&std::fs::canonicalize(&ended).unwrap())],
        "the tool is given that kind's physical path with its line end"
    );

    symlink("kestrike-kind", dir.join("kind-link")).unwrap();
    for named in ["kind-link", "kind-link/", "kind-link//"] {
        let (code, copies, output) = read(os(named), "");
        assert_eq!(
            (code, copies, calls(dir)),
            (Some(1), Vec::new(), Vec::new()),
            "a link to the kind's directory, named {named}: {output}"
        );
    }
    let hyphened = dir.join("-kind");
    for place in [&hyphened, &dir.join("one/kind")] {
        std::fs::create_dir_all(place).unwrap();
        for name in [MEASURE, BINDER, PAIR, COUNT, ".publish.lock"] {
            std::fs::copy(kind.join(name), place.join(name)).unwrap();
        }
    }
    std::fs::create_dir(dir.join("two")).unwrap();
    let (code, copies, output) = read(os("-kind"), "");
    let physical = std::fs::canonicalize(&hyphened).unwrap();
    assert_eq!(
        (code, copies, calls(dir)),
        (Some(0), taken.clone(), vec![checked(&physical)]),
        "a kind whose relative name starts with a hyphen: {output}"
    );
    let (code, copies, output) = read_in(&tree, kind.as_os_str(), reader());
    assert_eq!(
        (code, copies, output.as_str(), calls(dir)),
        (
            Some(1),
            Vec::new(),
            "the block runs from the root of a checkout, where scripts/tool.sh stands\n",
            Vec::new()
        ),
        "the reader in a directory that holds no launcher"
    );
    let exchanged = concat!(
        "realpath() {\n  command realpath \"$@\" || return 1\n",
        "  case \"$*\" in *alias/kind) rm -f -- alias && ln -s two alias ;; esac\n}\n",
    );
    let spelled = |text: &str| {
        let _ = std::fs::remove_file(dir.join("alias"));
        symlink("one", dir.join("alias")).unwrap();
        let (code, copies, output) = read_in(dir, os("alias/kind"), &[exchanged, text].concat());
        assert_eq!(
            std::fs::read_link(dir.join("alias")).ok(),
            Some(std::path::PathBuf::from("two")),
            "the reader ran the exchange: {output}"
        );
        (code, copies, output)
    };
    let physical = std::fs::canonicalize(dir.join("one/kind")).unwrap();
    let (code, copies, output) = spelled(reader());
    assert_eq!(
        (code, copies, calls(dir)),
        (Some(0), taken.clone(), vec![checked(&physical)]),
        "a link in the caller's spelling of the kind, exchanged behind the resolve: {output}"
    );
    let reads = [
        "test -f \"$held/.publish.lock\"",
        "exec 9< \"$held/.publish.lock\"",
        "  test -f \"$held/$name\"",
        "test -f \"$held/$measure.units\"",
        "rows=\"$(head -c 4096 -- \"$held/$pair\"",
        "  && cat -- \"$held/$measure\"",
        "cmp -s -- \"$held/$measure.units\"",
    ];
    for read in reads {
        let lines: Vec<&str> = (reader().lines())
            .filter(|line| line.starts_with(read))
            .collect();
        assert_eq!(lines.len(), 1, "{read}");
        let through = lines[0].replace("$held", "$kind");
        assert_ne!(through, lines[0], "{read}");
        let (code, copies, output) = spelled(&reader().replacen(lines[0], &through, 1));
        let _ = calls(dir);
        assert!(
            code.is_some_and(|code| code != 0) && copies.is_empty(),
            "the read through the caller's spelling, {read}: {code:?}, {output}"
        );
    }
    let held = "kind-receipt check \"$held\"";
    let through = reader().replacen(held, "kind-receipt check \"$kind\"", 1);
    assert_ne!(through, reader());
    let (_, _, output) = spelled(&through);
    assert_eq!(
        calls(dir),
        ["kind-receipt check alias/kind "],
        "the tool's argument through the caller's spelling: {output}"
    );
    let (shelf, other) = (dir.join("shelf"), dir.join("other-shelf"));
    for (place, text) in [
        (&shelf, std::fs::read_to_string(&kept).unwrap()),
        (&other, "another receipt\n".to_owned()),
    ] {
        std::fs::create_dir(place).unwrap();
        std::fs::write(place.join("receipt"), text).unwrap();
    }
    symlink("shelf", dir.join("shelves")).unwrap();
    let into = dir.join("into-by-a-link");
    std::fs::create_dir(&into).unwrap();
    let set = [
        ("kind", kind.as_os_str()),
        ("trees", os(TREES)),
        ("into", into.as_os_str()),
        ("receipt", os("shelves/receipt")),
    ];
    let exchanged = concat!(
        "flock() {\n  command flock \"$@\" || return 1\n",
        "  rm -f -- shelves && ln -s other-shelf shelves\n}\n",
    );
    let (code, output) = ran(dir, &[exchanged, reader(), "\n"].concat(), &set);
    assert_eq!(
        std::fs::read_link(dir.join("shelves")).ok(),
        Some(std::path::PathBuf::from("other-shelf")),
        "the reader ran the exchange: {output}"
    );
    assert_eq!(
        (code, held_by(&into)),
        (Some(0), taken.clone()),
        "a link in the caller's spelling of the receipt, exchanged behind the reader's lock: {output}"
    );
}

/// The reader rejects a `kind` or `into` symlink even behind repeated trailing `/` or `/.` suffixes. If `wc` or `sed` prints its full output but exits 1, the reader exits 1 and leaves `into` empty.
#[test]
fn the_pairs_reader_ends_at_a_link_named_behind_a_dot_and_at_a_count_or_a_row_parse_that_fails() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let (kind, into) = (dir.join("kind"), dir.join("into"));
    std::fs::create_dir(&kind).unwrap();
    let mut pair = String::new();
    for (name, text) in [(MEASURE, "measure\n"), (BINDER, "binder\n")] {
        std::fs::write(kind.join(name), text).unwrap();
        pair += &format!("{}  {name}\n", sha256_of(text.as_bytes()));
    }
    let count = format!("{}  codegen-units=1\n", sha256_of(b"measure\n"));
    let receipt = format!("trees {TREES}\n{pair}{count}");
    std::fs::write(dir.join("receipt"), &receipt).unwrap();
    std::fs::write(kind.join("inside"), &receipt).unwrap();
    std::fs::write(kind.join(PAIR), &pair).unwrap();
    std::fs::write(kind.join(COUNT), &count).unwrap();
    std::fs::write(kind.join(".publish.lock"), "").unwrap();
    launched(dir);
    symlink("kind", dir.join("kind-link")).unwrap();
    symlink("into", dir.join("into-link")).unwrap();
    let taken = vec![
        (BINDER.to_owned(), "binder".to_owned()),
        (MEASURE.to_owned(), "measure".to_owned()),
    ];
    let read = |kind: &str, named: &str, receipt: &str, ahead: &str| {
        renew(&scratch, &into, true);
        let set = [
            ("kind", os(kind)),
            ("trees", os(TREES)),
            ("into", os(named)),
            ("receipt", os(receipt)),
        ];
        let (code, output) = ran(dir, &[ahead, reader(), "\n"].concat(), &set);
        (code, held_by(&into), calls(dir).len(), output)
    };
    for (kind, named) in [
        ("kind", "into"),
        ("kind/.", "into/."),
        ("./kind/./", "into//./"),
        ("kind//.//.", ".//into"),
    ] {
        let (code, copies, started, output) = read(kind, named, "receipt", "");
        assert_eq!(
            (code, copies, started),
            (Some(0), taken.clone(), 1),
            "the kind's directory named {kind} and the caller's named {named}: {output}"
        );
    }
    let links = ["-link", "-link/", "-link/.", "-link/./", "-link//.//."];
    for link in links {
        let named = format!("kind{link}");
        let (code, copies, started, output) = read(&named, "into", "receipt", "");
        assert_eq!(
            (code, copies, started),
            (Some(1), Vec::new(), 0),
            "a link to the kind's directory, named {named}: {output}"
        );
        let named = format!("into{link}");
        let (code, copies, started, output) = read("kind", &named, "receipt", "");
        assert_eq!(
            (code, copies, started),
            (Some(1), Vec::new(), 0),
            "a link to the caller's directory, named {named}: {output}"
        );
    }
    for root in ["/", "/.", "//./."] {
        for (kind, named) in [(root, "into"), ("kind", root)] {
            let (code, copies, started, output) = read(kind, named, "receipt", "");
            assert_eq!(
                (code, copies, started, output.as_str()),
                (Some(1), Vec::new(), 0, ""),
                "the kind's directory named {kind} and the caller's named {named}"
            );
        }
    }

    let passing = "wc() { command wc \"$@\"; }\nsed() { command sed \"$@\"; }\n";
    let (code, copies, _, output) = read("kind", "into", "receipt", passing);
    assert_eq!(
        (code, copies),
        (Some(0), taken.clone()),
        "a stand-in for wc and for sed that returns the program's status: {output}"
    );
    for program in ["wc", "sed"] {
        let failing = format!("{program}() {{ command {program} \"$@\"; return 1; }}\n");
        let (code, copies, started, output) = read("kind", "into", "receipt", &failing);
        assert_eq!(
            (code, copies, started),
            (Some(1), Vec::new(), 1),
            "a {program} that prints its whole output and exits 1: {output}"
        );
    }

    let physical = std::fs::canonicalize(&kind).unwrap();
    let (code, copies, started, output) = read("./kind/./", "into", "kind/inside", "");
    let inside = format!("{}/inside stands in ./kind\n", physical.display());
    assert_eq!(
        (code, copies, started, output),
        (Some(1), Vec::new(), 0, inside),
        "a receipt in the kind's directory"
    );
    let locked = "exec 7>> kind/.publish.lock\nflock -n 7\n";
    let (code, copies, started, output) = read("./kind/./", "into", "receipt", locked);
    assert_eq!(
        (code, copies, started, output.as_str()),
        (Some(1), Vec::new(), 0, "a run holds ./kind\n"),
        "a kind whose lock another descriptor holds"
    );
}

#[test]
fn the_first_block_ends_where_target_in_the_recipe_s_checkout_is_a_link_ahead_of_its_first_launcher_start()
 {
    let [first, _] = blocks();
    let line = r#"test ! -L "$root/target" || { echo "target is a link in $root" >&2; false; }"#;
    let tested: Vec<&str> = first.lines().filter(|found| *found == line).collect();
    assert_eq!(tested, [line], "the first block's test of its checkout");
    assert_eq!(sequenced(first, true), Ok(()));
    let without = first.replacen(&format!("{line}\n"), "", 1);
    let refused = sequenced(&without, true).unwrap_err();
    assert!(
        refused.starts_with("the block's key lines read"),
        "{refused}"
    );
    let commands = commands(first);
    let at = |wanted: &str| commands.iter().position(|found| *found == wanted);
    assert!(
        at(line) < at(HOLD_IN) && at(line) < at(SEEDING) && at(line) < at(COPIED_IN),
        "the test stands ahead of each start of the launcher"
    );
    let scratch = Scratch::new();
    let dir = scratch.path();
    let elsewhere = dir.join("another-clone-target");
    std::fs::create_dir(&elsewhere).unwrap();
    let of_the_tree =
        r#"test ! -L "$tree/target" || { echo "target is a link in $tree" >&2; false; }"#;
    let script = [
        "set -e -o pipefail\nroot=\"$ROOT\" tree=\"$TREE\"\n",
        of_the_tree,
        "\n",
        line,
        "\necho on\n",
    ]
    .concat();
    for (row, linked, wanted) in [
        ("no target", None, Some(0)),
        ("a directory", Some(false), Some(0)),
        ("a link to another clone's directory", Some(true), Some(1)),
    ] {
        let (root, tree) = (dir.join(row).join("root"), dir.join(row).join("tree"));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir(&tree).unwrap();
        match linked {
            Some(true) => symlink(&elsewhere, root.join("target")).unwrap(),
            Some(false) => std::fs::create_dir(root.join("target")).unwrap(),
            None => {}
        }
        let set = [("ROOT", root.as_os_str()), ("TREE", tree.as_os_str())];
        let (code, output) = ran(dir, &script, &set);
        let said = match wanted {
            Some(0) => "on\n".to_owned(),
            _ => format!("target is a link in {}\n", root.display()),
        };
        assert_eq!((code, output), (wanted, said), "{row}");
    }
}

const BUILDING: &str = concat!(
    "#!/bin/bash\n",
    "printf '%s\\0' \"$#\" \"$@\" \"${CARGO_RESOLVER_LOCKFILE_PATH+a lock file path}\" >> \"$0.calls\"\n",
    "mkdir \"$0.built\" && : > \"$0.built/tool\" || { echo 'tool.sh: the build of kestrike-tools failed' >&2; exit 127; }\n",
);

#[test]
fn the_pairs_reader_holds_its_checkout_and_its_target_and_starts_the_launcher_under_a_mask_that_keeps_the_owner_s_bits()
 {
    let scratch = Scratch::new();
    let dir = &std::fs::canonicalize(scratch.path()).unwrap();
    let (kind, into) = (dir.join("kind"), dir.join("into"));
    std::fs::create_dir(&kind).unwrap();
    let mut pair = String::new();
    for (name, text) in [(MEASURE, "#!/bin/sh\n"), (BINDER, "#!/bin/sh\n:\n")] {
        std::fs::write(kind.join(name), text).unwrap();
        pair += &format!("{}  {name}\n", sha256_of(text.as_bytes()));
    }
    let count = format!("{}  codegen-units=1\n", sha256_of(b"#!/bin/sh\n"));
    std::fs::write(dir.join("receipt"), format!("trees {TREES}\n{pair}{count}")).unwrap();
    std::fs::write(kind.join(PAIR), &pair).unwrap();
    std::fs::write(kind.join(COUNT), &count).unwrap();
    std::fs::write(kind.join(".publish.lock"), "").unwrap();
    launched(dir);
    let taken = vec![
        (BINDER.to_owned(), "#!/bin/sh".to_owned()),
        (MEASURE.to_owned(), "#!/bin/sh".to_owned()),
    ];
    let read_under = |from: &std::path::Path, ahead: &str, more: &[(&str, &std::ffi::OsStr)]| {
        renew(&scratch, &into, true);
        let mut set = vec![
            ("kind", kind.as_os_str()),
            ("trees", os(TREES)),
            ("into", into.as_os_str()),
            ("receipt", os("receipt")),
        ];
        set.extend(more.iter().copied());
        let (code, output) = ran(from, &[ahead, reader(), "\n"].concat(), &set);
        (code, held_by(&into), calls(dir).len(), output)
    };
    let read = || read_under(dir, "", &[]);
    let done = |script: &str| {
        let (code, output) = ran(dir, script, &[]);
        assert_eq!(code, Some(0), "{script}: {output}");
    };
    let passed = |row: &str, found: (Option<i32>, Vec<(String, String)>, usize, String)| {
        let (code, copies, started, output) = found;
        assert_eq!(
            (code, copies, started),
            (Some(0), taken.clone(), 1),
            "{row}: {output}"
        );
    };
    let ended = |row: &str, found: (Option<i32>, Vec<(String, String)>, usize, String)| {
        let (code, copies, started, output) = found;
        assert_eq!(
            (code, copies, started),
            (Some(1), Vec::new(), 0),
            "{row}: {output}"
        );
        output
    };
    passed("a checkout that reads clean", read());

    std::fs::create_dir(dir.join("target")).unwrap();
    passed("target is a directory of the checkout", read());
    std::fs::remove_dir(dir.join("target")).unwrap();
    let elsewhere = dir.join("another-clone-target");
    std::fs::create_dir(&elsewhere).unwrap();
    symlink(&elsewhere, dir.join("target")).unwrap();
    let output = ended("target is a link to another clone's directory", read());
    assert_eq!(output, format!("target is a link in {}\n", dir.display()));
    std::fs::remove_file(dir.join("target")).unwrap();

    let launcher = dir.join("scripts/tool.sh");
    let passing = "#!/bin/bash\nexit 0\n";
    std::fs::write(&launcher, passing).unwrap();
    let output = ended("a launcher that differs from its commit's", read());
    assert_eq!(output, "the checkout reads\n M scripts/tool.sh\n");
    done("git add scripts/tool.sh\n");
    let output = ended("a launcher staged over its commit's", read());
    assert_eq!(output, "the checkout reads\nM  scripts/tool.sh\n");
    done("git reset -q -- scripts/tool.sh\ngit update-index --skip-worktree scripts/tool.sh\n");
    let output = ended("a changed launcher that the index skips", read());
    assert_eq!(output, "the checkout reads\nS scripts/tool.sh\n");
    done("git update-index --no-skip-worktree scripts/tool.sh\n");
    std::fs::write(&launcher, LAUNCHER).unwrap();
    std::fs::write(dir.join("scripts/added.sh"), "").unwrap();
    done("git add -f scripts/added.sh\n");
    let output = ended("a file added beside the launcher", read());
    assert_eq!(output, "the checkout reads\nA  scripts/added.sh\n");
    done("git rm -q -f --cached scripts/added.sh\n");
    std::fs::remove_file(dir.join("scripts/added.sh")).unwrap();
    passed("the checkout as its commit holds it again", read());

    let below = dir.join("below");
    std::fs::create_dir_all(below.join("scripts")).unwrap();
    std::fs::write(below.join("scripts/tool.sh"), passing).unwrap();
    std::fs::write(
        below.join("receipt"),
        format!("trees {TREES}\n{pair}{count}"),
    )
    .unwrap();
    let output = ended(
        "a directory below the top level that holds a launcher of its own",
        read_under(&below, "", &[]),
    );
    assert_eq!(
        output,
        "the block's working directory is not the top level of a checkout\n"
    );
    let repository = dir.join(".git");
    let named = [("GIT_DIR", repository.as_os_str())];
    let output = ended(
        "an environment that names the repository",
        read_under(dir, "", &named),
    );
    assert_eq!(output, "the environment sets GIT_DIR\n");

    launched_as(dir, BUILDING);
    let built = dir.join("scripts/tool.sh.built");
    let said = "cat() { umask >&2; command cat \"$@\"; }\n";
    for (mask, mode, copying) in [("0022", 0o755, "0022\n"), ("0133", 0o744, "0133\n")] {
        renew(&scratch, &built, false);
        let masked = format!("umask {mask}\n{said}");
        let (code, copies, started, output) = read_under(dir, &masked, &[]);
        assert_eq!(
            (code, copies, started),
            (Some(0), taken.clone(), 1),
            "a launcher that builds under a umask of {mask}: {output}"
        );
        let bits = |dir: &std::path::Path| std::fs::metadata(dir).unwrap().permissions().mode();
        let inherited = bits(built.parent().unwrap()) & 0o2000;
        let made = bits(&built) & 0o7777;
        let stated = "the build's directory under a umask of";
        assert_eq!(made, mode | inherited, "{stated} {mask}");
        assert!(
            output.ends_with(copying),
            "the copy runs under the caller's umask of {mask}: {output}"
        );
        for name in [MEASURE, BINDER] {
            let started = output_quiet(&mut std::process::Command::new(into.join(name)));
            assert!(
                started.is_ok_and(|output| output.status.success()),
                "{name} starts behind a read under a umask of {mask}"
            );
        }
    }
}

#[test]
fn a_start_of_the_launcher_is_a_cargo_command_of_a_block_and_the_final_check_alone_stands_behind_the_second_read()
 {
    let started = "bash \"$root/scripts/tool.sh\" kind-receipt check \"$kind\"\n";
    let read = "\nclean \"$root\"\n";
    for (block, first, ahead) in [
        (blocks()[0], true, "\noverlaid --ignored\n"),
        (blocks()[1], false, read),
    ] {
        assert_eq!(sequenced(block, first), Ok(()), "the block as it stands");
        let at = block.rfind(read).expect("the second read") + read.len();
        let behind = [&block[..at], started, &block[at..]].concat();
        assert_eq!(
            sequenced(&behind, first),
            Err("a Cargo command stands behind the second read".to_owned()),
            "a start of the launcher directly behind the second read"
        );
        let at = block.find(ahead).expect("the first read") + 1;
        let early = [&block[..at], started, &block[at..]].concat();
        assert_eq!(
            sequenced(&early, first),
            Err("a Cargo command stands ahead of the first read".to_owned()),
            "a start of the launcher ahead of the first read"
        );
    }
}

const READER: &str = concat!(
    "#!/bin/bash\n",
    "printf '%s\\0' \"$#\" \"$@\" \"${CARGO_RESOLVER_LOCKFILE_PATH+a lock file path}\" >> \"$0.calls\"\n",
    "cat > \"$0.input\"\n",
    "if test -e \"$0.says\"; then cat -- \"$0.says\"; fi\n",
    "if test -e \"$0.refuses\"; then cat -- \"$0.refuses\" >&2; exit 1; fi\n",
);

#[test]
fn bound_hands_its_build_s_messages_to_the_tool_and_the_copy_takes_an_option_shaped_path_as_a_path()
{
    let blocks = blocks();
    let scratch = Scratch::new();
    let dir = scratch.path();
    let record = |executable: &str| {
        format!(
            "{{\"reason\":\"compiler-artifact\",\"target\":{{\"kind\":[\"bin\"],\"crate_types\":[\"bin\"],\
             \"name\":\"kestrike-bind\",\"src_path\":\"s\"}},\"executable\":\"{executable}\",\"fresh\":false}}"
        )
    };
    let absolute = "/built/release/kestrike-bind";
    let refusal = "bin-executable: read 2 absolute paths of the bin target 'kestrike-bind' with no escape, not one\n";
    for (at, block) in blocks.into_iter().enumerate() {
        let options = between(block, "set -e -o pipefail\n", "shopt -u nocasematch\n");
        let bound = function(block, "bound");
        let root = dir.join(format!("root-{at}"));
        std::fs::create_dir_all(root.join("scripts")).unwrap();
        let launcher = root.join("scripts/tool.sh");
        executable(&launcher, READER);
        let beside = |ending: &str| root.join(format!("scripts/tool.sh.{ending}"));
        let script = [
            options,
            "export CARGO_RESOLVER_LOCKFILE_PATH=/elsewhere/Cargo.lock\n",
            "root=\"$ROOT\"\n",
            bound,
            "binder=\"$(printf '%s\\n' \"$RECORDS\" | bound)\"\n",
            "printf 'binder %s\\n' \"$binder\"\n",
        ]
        .concat();
        let lines = [record(absolute), record(absolute)].join("\n");
        for (row, says, refuses, code, said) in [
            (
                "the tool prints a path",
                Some(format!("{absolute}\n")),
                None,
                Some(0),
                format!("binder {absolute}\n"),
            ),
            (
                "the tool refuses",
                None,
                Some(refusal),
                Some(1),
                refusal.to_owned(),
            ),
        ] {
            for ending in ["calls", "input", "says", "refuses"] {
                let _ = std::fs::remove_file(beside(ending));
            }
            if let Some(says) = &says {
                std::fs::write(beside("says"), says).unwrap();
            }
            if let Some(refuses) = refuses {
                std::fs::write(beside("refuses"), refuses).unwrap();
            }
            let set = [("RECORDS", os(&lines)), ("ROOT", root.as_os_str())];
            let (ended, output) = ran(dir, &script, &set);
            assert_eq!(
                (ended, output),
                (code, said),
                "block {at}, {row}: bound prints the tool's path or ends the block with the tool's status"
            );
            assert_eq!(
                std::fs::read(beside("calls")).unwrap(),
                b"2\0bin-executable\0kestrike-bind\0\0",
                "block {at}, {row}: one start of the tool for the binder's target, with the lock path taken out"
            );
            assert_eq!(
                std::fs::read_to_string(beside("input")).unwrap(),
                format!("{lines}\n"),
                "block {at}, {row}: the tool reads the bytes piped to bound"
            );
        }
        let fresh = function(block, "fresh");
        let from = block
            .find("\npaired=\"$(mktemp ")
            .expect("the binder's staging")
            + 1;
        let to = from
            + block[from..]
                .find("\nsecond=")
                .expect("the binder's digest")
            + 1;
        let end = to + block[to..].find('\n').expect("the digest's line") + 1;
        let staging = &block[from..end];
        let kind = dir.join(format!("kind-{at}"));
        std::fs::create_dir(&kind).unwrap();
        let set = [("KIND", kind.as_os_str())];
        let named = "kind=\"$KIND\" binder=--help\n";
        let script = [
            options,
            fresh,
            named,
            staging,
            "printf 'second %s\\n' \"$second\"\n",
        ]
        .concat();
        let (ended, output) = ran(dir, &script, &set);
        assert_eq!(
            (ended, output.contains("second ")),
            (Some(1), false),
            "block {at}, a binder path that reads as an option: the copy takes it as a path and ends \
             the block ahead of the digest: {output}"
        );
    }
}

#[test]
fn a_bound_fixture_whose_root_names_another_directory_writes_its_records_into_the_directory_it_holds()
 {
    let bound = Bound::on("nvme");
    let root = bound.state.parent().unwrap().to_owned();
    let below = std::path::Path::new("state");
    let held = super::device_tests::beside_a_substitute(&root, below, || {
        bound.other_at(&bound.state.join("aside"));
        super::state::publish(&bound.held(), "made", b"made\n").unwrap();
    });
    for name in ["aside", "made"] {
        assert!(held.contains(&name.into()), "{name}: {held:?}");
    }
    let whole = std::path::Path::new("");
    let held = super::device_tests::beside_a_substitute(&bound.state, whole, || {
        bound.other_at(&bound.state.join("beside"));
        super::state::publish(&bound.held(), "kept", b"kept\n").unwrap();
    });
    for name in ["beside", "kept"] {
        assert!(held.contains(&name.into()), "{name}: {held:?}");
    }
    let state = bound.held_at(&bound.state);
    assert_eq!(state, bound.held(), "the state path itself");
    let held = super::device_tests::beside_a_substitute(&root, whole, || {
        std::fs::write(state.join("exact"), b"made").unwrap();
        std::fs::write(bound.held_at(&root.join("sibling")), b"made").unwrap();
    });
    assert!(
        held.contains(&"sibling".into()),
        "a path beside the state: {held:?}"
    );
    assert!(bound.state.join("exact").is_file(), "the state path itself");
}

#[test]
fn each_block_of_the_recipe_runs_the_cell_s_cases_in_the_target_that_builds_them() {
    let [first, later] = blocks();
    let cell = "storage::device::spdk::hardware_tests::cell::";
    for (block, units, cases) in [(first, UNITS, "--lib"), (later, "", "--test cell_unit")] {
        let runs: Vec<&str> = commands(block)
            .into_iter()
            .filter(|line| line.contains("cargo test ") && line.contains(" -- "))
            .filter(|line| !line.ends_with(" --list"))
            .collect();
        assert_eq!(
            runs,
            [
                format!("  cargo test --locked -p kestrike {cases} -- {cell}"),
                format!("{units}cargo test --locked -p kestrike {cases} --release -- \\"),
            ]
        );
    }
    let root = include_str!("mod.rs");
    assert!(
        root.contains("    ($($test:tt)*) => { $crate::cell_unit_test! { $($test)* } };"),
        "the tree's unit_test! hands the cases of cell/ to cell_unit"
    );
}

const LATER_TREES: &str =
    "0a1b2c3d4e5f60718293a4b5c6d7e8f901a2b3c4-0a1b2c3d4e5f60718293a4b5c6d7e8f901a2b3c4";

#[test]
fn a_later_build_counts_the_library_and_the_binary_at_one_unit_with_the_feature_and_hands_the_build_s_records_to_the_tool()
 {
    let [_, later] = blocks();
    let scratch = Scratch::new();
    let dir = scratch.path();
    let library = "     Running `rustc --crate-name kestrike --edition=2024 crates/kestrike/src/lib.rs --crate-type lib";
    let binary = "     Running `rustc --crate-name kestrike_measure --edition=2024 crates/kestrike/src/bin/kestrike-measure.rs --crate-type bin";
    let linked: String = [
        "kept_threads",
        "libc",
        "memchr",
        "polyval",
        "serde",
        "serde_json",
        "sha2",
        "spdk_sys",
        "subtle",
    ]
    .map(|name| format!(" --extern {name}=/w/deps/lib{name}-0a.rlib"))
    .concat();
    let library = format!("{library}{linked}");
    let binary = format!("{binary} --extern kestrike=/w/deps/libkestrike-0a.rlib{linked}");
    let featured =
        " -C opt-level=3 -C codegen-units=1 --cfg 'feature=\"measure\"' --check-cfg 'cfg(kani)'`\n";
    let lib = format!("{library}{featured}");
    let bin = format!("{binary}{featured}");
    let plain = " -C opt-level=3 -C codegen-units=1 --check-cfg 'cfg(kani)'`\n";
    let sixteen = featured.replacen("codegen-units=1", "codegen-units=16", 1);
    let counts = |n: u32, m: u32, one: u32, other: u32| {
        format!(
            "units: read {n} compiler lines of the library and {m} of the binary, {one} and {other} of them at one codegen unit with the feature measure\n"
        )
    };
    let script = [
        "set -e -o pipefail\n",
        function(later, "units"),
        "program=\"$PROGRAM\"\nprintf '%s' \"$LINES\" | units\n",
    ]
    .concat();
    let units_rows = [
        ("both units", format!("{lib}{bin}"), "rustc", None),
        (
            "a build script and another crate beside them",
            format!(
                "     Running `rustc --crate-name build_script_build -C codegen-units=16`\n{lib}     Running `rustc --crate-name serde --test`\n{bin}"
            ),
            "rustc",
            None,
        ),
        (
            "the library alone",
            lib.clone(),
            "rustc",
            Some(counts(1, 0, 1, 0)),
        ),
        (
            "the binary alone",
            bin.clone(),
            "rustc",
            Some(counts(0, 1, 0, 1)),
        ),
        (
            "the library twice",
            format!("{lib}{lib}{bin}"),
            "rustc",
            Some(counts(2, 1, 2, 1)),
        ),
        (
            "the library a second time at sixteen units",
            format!("{lib}{library}{sixteen}{bin}"),
            "rustc",
            Some(counts(2, 1, 1, 1)),
        ),
        (
            "the binary a second time at sixteen units",
            format!("{lib}{bin}{binary}{sixteen}"),
            "rustc",
            Some(counts(1, 2, 1, 1)),
        ),
        (
            "a joined unit option of sixteen behind the separate option of one",
            format!(
                "{}{bin}",
                lib.replacen(" -C codegen-units=1", " -C codegen-units=1 -Ccodegen-units=16", 1)
            ),
            "rustc",
            Some(counts(1, 1, 0, 1)),
        ),
        (
            "the separate unit option twice on the binary's line",
            format!(
                "{lib}{}",
                bin.replacen(" -C codegen-units=1", " -C codegen-units=1 -C codegen-units=1", 1)
            ),
            "rustc",
            Some(counts(1, 1, 1, 0)),
        ),
        (
            "a control byte in the library's running line",
            format!("{}{bin}", lib.replacen(" -C opt-level=3", " -C opt-level=3\u{1b}", 1)),
            "rustc",
            Some("units: line 1 is a running line that holds a control byte\n".to_owned()),
        ),
        (
            "the library without the feature",
            format!("{library}{plain}{bin}"),
            "rustc",
            Some(counts(1, 1, 0, 1)),
        ),
        (
            "a second feature beside the feature measure on the library's line",
            format!(
                "{}{bin}",
                lib.replacen(
                    " --cfg 'feature=\"measure\"'",
                    " --cfg 'feature=\"measure\"' --cfg 'feature=\"extra\"'",
                    1
                )
            ),
            "rustc",
            Some(
                "units: line 1 sets a feature or a joined cfg other than the feature measure: "
                    .to_owned(),
            ),
        ),
        (
            "a second feature written with spaces on the library's line",
            format!(
                "{}{bin}",
                lib.replacen(
                    " --cfg 'feature=\"measure\"'",
                    " --cfg 'feature=\"measure\"' --cfg 'feature = \"extra\"'",
                    1
                )
            ),
            "rustc",
            Some(
                "units: line 1 sets a feature or a joined cfg other than the feature measure: "
                    .to_owned(),
            ),
        ),
        (
            "a second feature behind a space on the binary's line",
            format!(
                "{lib}{}",
                bin.replacen(
                    " --cfg 'feature=\"measure\"'",
                    " --cfg 'feature=\"measure\"' --cfg ' feature=\"extra\"'",
                    1
                )
            ),
            "rustc",
            Some(
                "units: line 2 sets a feature or a joined cfg other than the feature measure: "
                    .to_owned(),
            ),
        ),
        (
            "a joined cfg of a second feature on the binary's line",
            format!(
                "{lib}{}",
                bin.replacen(
                    " --cfg 'feature=\"measure\"'",
                    " --cfg 'feature=\"measure\"' '--cfg=feature=\"extra\"'",
                    1
                )
            ),
            "rustc",
            Some(
                "units: line 2 sets a feature or a joined cfg other than the feature measure: "
                    .to_owned(),
            ),
        ),
        (
            "the binary at sixteen units",
            format!("{lib}{binary}{sixteen}"),
            "rustc",
            Some(counts(1, 1, 1, 0)),
        ),
        (
            "a test target of the library",
            format!("{}{bin}", lib.replacen(" --crate-type lib", " --test", 1)),
            "rustc",
            Some("units: line 1 builds a test target: ".to_owned()),
        ),
        (
            "another program than the checked one",
            format!("{lib}{bin}"),
            "/opt/other/rustc",
            Some(
                "units: line 1 does not open with the program that the block checked: ".to_owned(),
            ),
        ),
        (
            "a crate name argument that opens no running line",
            format!("{lib}{bin}b/rustc --crate-name kestrike_measure -C codegen-units=16`\n"),
            "rustc",
            Some(
                "units: line 3 holds a crate name argument and does not open as a running line: "
                    .to_owned(),
            ),
        ),
        (
            "the one-unit option inside a quoted path of a line that names none",
            format!(
                "{library} -C opt-level=3 --out-dir '/w/a -C codegen-units=1 b' --cfg 'feature=\"measure\"'`\n{bin}"
            ),
            "rustc",
            Some(counts(1, 1, 0, 1)),
        ),
        (
            "the test option inside a quoted path",
            format!("{library} --out-dir '/w/a --test b'{featured}{bin}"),
            "rustc",
            None,
        ),
        (
            "a crate name argument inside a quoted path",
            format!("{library} --out-dir '/w/a --crate-name kestrike b'{featured}{bin}"),
            "rustc",
            None,
        ),
        (
            "a quote and an exclamation mark in a path, as Cargo writes them",
            format!("{library} --out-dir '/w/q'\\''t '\\!'x/deps'{featured}{bin}"),
            "rustc",
            None,
        ),
        (
            "the checked program quoted where its path holds a space",
            format!(
                "{}{}",
                lib.replacen("`rustc ", "`'/opt/a rustc/rustc' ", 1),
                bin.replacen("`rustc ", "`'/opt/a rustc/rustc' ", 1)
            ),
            "/opt/a rustc/rustc",
            Some(
                "units: line 1 does not open with the program that the block checked: ".to_owned(),
            ),
        ),
        (
            "the checked program written in quotes",
            format!("{}{bin}", lib.replacen("`rustc ", "`'rustc' ", 1)),
            "rustc",
            Some(
                "units: line 1 does not open with the program that the block checked: ".to_owned(),
            ),
        ),
        (
            "another crate's running line that names the library behind its own name",
            format!(
                "{lib}{bin}{}",
                lib.replacen(
                    "--crate-name kestrike ",
                    "--crate-name other --crate-name kestrike ",
                    1
                )
            ),
            "rustc",
            Some(
                "units: line 3 does not open with the program that the block checked: ".to_owned(),
            ),
        ),
        (
            "a crate linked through the joined form of the option",
            format!(
                "{lib}{}",
                bin.replacen(" --extern subtle=", " --extern=libfuzzer_sys=/w/x.rlib --extern subtle=", 1)
            ),
            "rustc",
            Some(
                "units: line 2 links the crate libfuzzer_sys, which is no dependency of the product build and no entry of the feature measure\n"
                    .to_owned(),
            ),
        ),
        (
            "a running line whose quote does not close",
            format!("{library} --out-dir '/w/a{featured}{bin}"),
            "rustc",
            Some("units: line 1 is a running line whose command does not close: ".to_owned()),
        ),
        (
            "a running line with no closing backtick",
            format!("{}{bin}", lib.replacen("`\n", "\n", 1)),
            "rustc",
            Some("units: line 1 is a running line whose command does not close: ".to_owned()),
        ),
        (
            "a crate beside the product build's dependencies and the feature's entries",
            format!(
                "{lib}{}",
                bin.replacen(" --extern subtle=", " --extern libfuzzer_sys=/w/x.rlib --extern subtle=", 1)
            ),
            "rustc",
            Some(
                "units: line 2 links the crate libfuzzer_sys, which is no dependency of the product build and no entry of the feature measure\n"
                    .to_owned(),
            ),
        ),
        (
            "a feature entry that the library's line does not link",
            format!(
                "{}{bin}",
                lib.replacen(" --extern serde_json=/w/deps/libserde_json-0a.rlib", "", 1)
            ),
            "rustc",
            Some("units: line 1 links no crate serde_json\n".to_owned()),
        ),
        (
            "a product dependency that the binary's line does not link",
            format!(
                "{lib}{}",
                bin.replacen(" --extern spdk_sys=/w/deps/libspdk_sys-0a.rlib", "", 1)
            ),
            "rustc",
            Some("units: line 2 links no crate spdk_sys\n".to_owned()),
        ),
        (
            "a binary's line that does not link the library",
            format!(
                "{lib}{}",
                bin.replacen(" --extern kestrike=/w/deps/libkestrike-0a.rlib", "", 1)
            ),
            "rustc",
            Some("units: line 2 links no crate kestrike\n".to_owned()),
        ),
        (
            "the library's line linking the library",
            format!(
                "{}{bin}",
                lib.replacen(" --extern libc=", " --extern kestrike=/w/k.rlib --extern libc=", 1)
            ),
            "rustc",
            Some(
                "units: line 1 links the crate kestrike, which is no dependency of the product build and no entry of the feature measure\n"
                    .to_owned(),
            ),
        ),
    ];
    for (row, lines, program, refused) in units_rows {
        let set = [("LINES", os(&lines)), ("PROGRAM", os(program))];
        let mut bash = std::process::Command::new("bash");
        bash.args(["-c", &script])
            .env("LINES", os(&lines))
            .env("PROGRAM", os(program))
            .env_remove("BASH_ENV");
        let printed = output_quiet(&mut bash).expect("bash starts").stdout;
        assert!(
            printed.is_empty(),
            "{row}: units prints nothing on its standard output"
        );
        let (code, output) = ran(dir, &script, &set);
        match refused {
            None => assert_eq!(code, Some(0), "{row}: {output}"),
            Some(refused) => {
                assert_eq!(code, Some(1), "{row}: {output}");
                assert!(output.contains(&refused), "{row}: {output}");
            }
        }
    }

    let record = |name: &str, executable: &str| {
        format!(
            "{{\"reason\":\"compiler-artifact\",\"package_id\":\"path+file:///work/crates/kestrike#0.1.0\",\"target\":{{\"kind\":[\"bin\"],\"crate_types\":[\"bin\"],\"name\":\"{name}\",\"src_path\":\"/work/crates/kestrike/src/bin/{name}.rs\",\"required-features\":[\"measure\"]}},\"executable\":\"{executable}\",\"fresh\":false}}\n"
        )
    };
    let path = "/work/target/release/kestrike-measure";
    let made = record("kestrike-measure", path);
    let root = dir.join("root");
    std::fs::create_dir_all(root.join("scripts")).unwrap();
    executable(&root.join("scripts/tool.sh"), READER);
    let beside = |ending: &str| root.join(format!("scripts/tool.sh.{ending}"));
    let staged = |says: Option<&str>, refuses: Option<&str>| {
        for ending in ["calls", "input", "says", "refuses"] {
            let _ = std::fs::remove_file(beside(ending));
        }
        if let Some(says) = says {
            std::fs::write(beside("says"), says).unwrap();
        }
        if let Some(refuses) = refuses {
            std::fs::write(beside("refuses"), refuses).unwrap();
        }
    };
    let said = format!("{path}\n");
    let refusal = "bin-executable: read 0 absolute paths of the bin target 'kestrike-measure' with no escape, not one\n";
    let emitted = [
        "set -e -o pipefail\n",
        "export CARGO_RESOLVER_LOCKFILE_PATH=/elsewhere/Cargo.lock\n",
        "root=\"$ROOT\"\n",
        function(later, "emitted"),
        "measured=\"$(printf '%s' \"$LINES\" | emitted)\"\n",
        "printf 'measured %s\\n' \"$measured\"\n",
    ]
    .concat();
    let lines = format!(
        "{}{made}",
        record("kestrike-bind", "/work/target/release/kestrike-bind")
    );
    for (row, says, refuses, code, printed) in [
        (
            "the tool prints a path",
            Some(said.as_str()),
            None,
            Some(0),
            format!("measured {path}\n"),
        ),
        (
            "the tool refuses",
            None,
            Some(refusal),
            Some(1),
            refusal.to_owned(),
        ),
    ] {
        staged(says, refuses);
        let set = [("LINES", os(&lines)), ("ROOT", root.as_os_str())];
        let (ended, output) = ran(dir, &emitted, &set);
        assert_eq!(
            (ended, output),
            (code, printed),
            "{row}: emitted prints the tool's path or ends the block with the tool's status"
        );
        assert_eq!(
            std::fs::read(beside("calls")).unwrap(),
            b"2\0bin-executable\0kestrike-measure\0\0",
            "{row}: one start of the tool for the measure binary's target, with the lock path taken out"
        );
        assert_eq!(
            std::fs::read_to_string(beside("input")).unwrap(),
            lines,
            "{row}: the tool reads the bytes piped to emitted"
        );
    }

    let bin_dir = dir.join("bin");
    std::fs::create_dir_all(&bin_dir).unwrap();
    let Some(standins) = ahead_on_path(&[&bin_dir]) else {
        println!(
            "not run: the build's stand-in Cargo stands under {}, a path that PATH cannot name",
            bin_dir.display()
        );
        return;
    };
    executable(
        &bin_dir.join("cargo"),
        "#!/bin/sh\ncat \"$ERR\" >&2\ncat \"$OUT\"\n",
    );
    let build = [
        "set -e -o pipefail\n",
        "root=\"$ROOT\"\n",
        function(later, "units"),
        function(later, "emitted"),
        "program=rustc\n",
        MEASURED_LATER[0],
        "\n",
        MEASURED_LATER[1],
        "\nprintf 'measured %s\\n' \"$measured\"\n",
    ]
    .concat();
    let (err, out) = (dir.join("err"), dir.join("out"));
    for (row, lines, records, refuses, passes) in [
        (
            "both units and the binary's record",
            format!("{lib}{bin}"),
            made.clone(),
            None,
            true,
        ),
        (
            "a test target",
            format!("{}{bin}", lib.replacen(" --crate-type lib", " --test", 1)),
            made.clone(),
            None,
            false,
        ),
        (
            "the lines on standard output",
            String::new(),
            format!("{lib}{bin}{made}"),
            None,
            false,
        ),
        (
            "the tool refuses a build that names no record",
            format!("{lib}{bin}"),
            String::new(),
            Some(refusal),
            false,
        ),
    ] {
        std::fs::write(&err, &lines).unwrap();
        std::fs::write(&out, &records).unwrap();
        staged(refuses.is_none().then_some(said.as_str()), refuses);
        let set = [
            ("PATH", standins.as_os_str()),
            ("ERR", err.as_os_str()),
            ("OUT", out.as_os_str()),
            ("ROOT", root.as_os_str()),
        ];
        let (code, output) = ran(dir, &build, &set);
        let read = output.contains(&format!("measured {path}\n"));
        assert_eq!((code == Some(0), read), (passes, passes), "{row}: {output}");
        assert_eq!(
            std::fs::read_to_string(beside("input")).unwrap(),
            records,
            "{row}: the tool reads Cargo's standard output and no line of its standard error"
        );
    }
}

#[test]
fn a_later_build_s_units_lists_the_manifest_s_product_dependencies_and_the_measure_feature_s_entries()
 {
    // Only a later build's manifest declares the `measure` feature.
    if include_str!("binding.rs") == include_str!("binding_start.rs") {
        return;
    }
    let [_, later] = blocks();
    let units = function(later, "units");
    let listed = |array: &str| -> Vec<String> {
        let end = (units.find(&format!("\", {array}, \" \")")))
            .unwrap_or_else(|| panic!("the list {array}"));
        let start = units[..end].rfind("split(\"").expect("the list's opening") + 7;
        let mut names: Vec<String> = units[start..end].split(' ').map(str::to_owned).collect();
        names.sort();
        names
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    let manifest = std::fs::read_to_string(path).unwrap();
    let normal: std::collections::BTreeSet<String> =
        (crate::oracle::guard_tests::manifest_dependencies(&manifest).into_iter())
            .filter(|(kind, _)| kind == "dependencies")
            .map(|(_, key)| key.replace('-', "_"))
            .collect();
    let feature_line = (manifest.lines())
        .find(|line| line.starts_with("measure = ["))
        .expect("the feature measure");
    let mut entries: Vec<String> = (feature_line.split('"'))
        .filter_map(|word| word.strip_prefix("dep:"))
        .map(|name| name.replace('-', "_"))
        .collect();
    entries.sort();
    assert_eq!(listed("feature"), entries, "{feature_line}");
    let product: Vec<String> = (normal.iter())
        .filter(|name| !entries.contains(name))
        .cloned()
        .collect();
    assert_eq!(listed("product"), product);
    assert!(
        entries.iter().all(|name| normal.contains(name)),
        "each entry of the feature is a dependency of the manifest: {normal:?}"
    );
}

/// Start-tree tests read the start commit's `Cargo.toml`. In that tree `binding.rs` holds the text of
/// `binding_start.rs` and is a leaf module, so the scan skips `binding/`.
#[test]
fn each_case_the_start_form_compiles_reads_the_crate_s_manifest_behind_the_start_form_s_return() {
    let manifest = concat!("\"Cargo", ".toml\"");
    let returned = r#"if include_str!("binding.rs") == include_str!("binding_start.rs") {"#;
    let declares = |line: &str| {
        let line = line.trim_start();
        let private = line.strip_prefix("pub(crate) ");
        let line = private.or(line.strip_prefix("pub(super) ")).unwrap_or(line);
        line.starts_with("mod ")
    };
    assert!(
        !include_str!("binding_start.rs").lines().any(declares),
        "premise: the start form's binding file is a leaf module"
    );
    let cell = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/storage/device/spdk/hardware_tests/cell");
    let mut tree = Vec::new();
    crate::oracle::guard_tests::sources(&cell, &cell, &mut tree);
    let mut reads = 0;
    for (path, text) in &tree {
        if path.starts_with("binding/") {
            continue;
        }
        for (at, _) in text.match_indices(manifest) {
            let opened = text[..at].rfind("\nfn ").map_or(0, |from| from + 1);
            let case = text[opened..at].lines().next().unwrap_or_default();
            assert!(text[opened..at].contains(returned), "{path}: {case}");
            reads += 1;
        }
    }
    assert_ne!(
        reads, 0,
        "premise: a case of binding_tests.rs reads the manifest"
    );
}

#[test]
fn a_later_build_publishes_its_copy_and_symbols_where_no_copy_stands_and_ends_naming_the_copy_that_stands()
 {
    let [_, later] = blocks();
    let scratch = Scratch::new();
    let root = scratch.path().join("published");
    let kind = root.join("kind");
    let fresh = || {
        renew(&scratch, &root, false);
        std::fs::create_dir_all(scratch.held_at(&root.join("tree"))).unwrap();
        std::fs::create_dir(scratch.held_at(&kind)).unwrap();
        for file in [
            "kind/start-form.lock",
            "kind/closure.txt",
            "tree/Cargo.lock",
        ] {
            std::fs::write(scratch.held_at(&root.join(file)), "kept\n").unwrap();
        }
        launched(&root);
    };
    let helpers: String = ["plain", "regular", "fresh", "owned", "undo"]
        .map(|name| function(later, name))
        .concat();
    let from = later.find("test ! -L \"$kind\"\n").expect("the lock");
    let to = later.find("\nlisted=").expect("the listing");
    let tail = later
        .find("regular \"$kind/start-form.lock\" \"$kind/closure.txt\"\nlocksum=\"$(")
        .map(|at| &later[at..])
        .and_then(|tail| tail.strip_suffix("\n)"))
        .expect("the tail");
    let staging = [
        "\ncd tree\n",
        &format!("copy=\"$kind/measure-{LATER_TREES}\" kept=\"$kind/bind-{LATER_TREES}\" pair=\"$kind/pair-{LATER_TREES}.sha256\"\n"),
        STAGED_LATER,
        "\ntrap undo EXIT\n",
        "staged=\"$(mktemp -u \"$kind/measure.XXXXXX\")\"\nset -C; mask=\"$(umask)\"; umask 077; exec 7> \"$staged\"; umask \"$mask\"; set +C\n",
        "test ! -f /dev/fd/7 || made=\"$(stat -L -c %d:%i /dev/fd/7)\"\necho \"$BUILD-measure\" >&7\nexec 7< /dev/fd/7\n",
        "digest=\"$(sha256sum < /dev/fd/7)\"\nsymbols=\"${digest%% *}  passed\"\n",
        "paired=\"$(mktemp -u \"$kind/bind.XXXXXX\")\"\nset -C; mask=\"$(umask)\"; umask 077; exec 8> \"$paired\"; umask \"$mask\"; set +C\n",
        "test ! -f /dev/fd/8 || mated=\"$(stat -L -c %d:%i /dev/fd/8)\"\necho \"$BUILD-binder\" >&8\nexec 8< /dev/fd/8\n",
        "second=\"$(sha256sum < /dev/fd/8)\"\n",
    ]
    .concat();
    let strict = "set -e -o pipefail\n";
    let published = |build: &str, setup: &str| {
        let script = [
            strict,
            &helpers,
            "kind=\"$PWD/kind\" root=\"$PWD\"\n",
            &later[from..to],
            &staging,
            setup,
            "\n",
            tail,
            "\n",
        ]
        .concat();
        ran(&root, &script, &[("BUILD", os(build))])
    };
    let (measure, binder) = (
        format!("measure-{LATER_TREES}"),
        format!("bind-{LATER_TREES}"),
    );
    let (units, checked) = (format!("{measure}.units"), format!("{measure}.symbols"));
    let pair = format!("pair-{LATER_TREES}.sha256");
    let line = |build: &str, word: &str| {
        format!(
            "{}  {word}\n",
            sha256_of(format!("{build}-measure\n").as_bytes())
        )
    };
    let receipt = |build: &str| {
        let binder_digest = sha256_of(format!("{build}-binder\n").as_bytes());
        let digest = sha256_of(format!("{build}-measure\n").as_bytes());
        format!(
            "trees {LATER_TREES}\n{digest}  {measure}\n{binder_digest}  {binder}\n{}{}",
            line(build, "codegen-units=1"),
            line(build, "passed")
        )
    };
    let installed = |build: &str| {
        let mut held = vec![
            (".publish.lock".to_owned(), String::new()),
            (binder.clone(), format!("{build}-binder")),
            ("closure.txt".to_owned(), "kept".to_owned()),
            (measure.clone(), format!("{build}-measure")),
            (checked.clone(), line(build, "passed").trim_end().to_owned()),
            (
                units.clone(),
                line(build, "codegen-units=1").trim_end().to_owned(),
            ),
            (
                pair.clone(),
                receipt(build).lines().nth(1).unwrap().to_owned(),
            ),
            ("start-form.lock".to_owned(), "kept".to_owned()),
        ];
        held.sort();
        held
    };

    fresh();
    let (code, output) = published("first", ":");
    assert_eq!(code, Some(0), "into an empty kind: {output}");
    assert!(
        output.ends_with(&receipt("first")),
        "the five lines of the receipt: {output}"
    );
    assert_eq!(
        held_by(&kind),
        installed("first"),
        "the five final names: {output}"
    );

    let into = scratch.path().join("into");
    let kept = scratch.path().join("receipt");
    let read = |text: &str| {
        std::fs::write(&kept, text).unwrap();
        renew(&scratch, &into, true);
        let set = [
            ("kind", kind.as_os_str()),
            ("trees", os(LATER_TREES)),
            ("into", into.as_os_str()),
            ("receipt", kept.as_os_str()),
        ];
        let (code, output) = ran(&root, &[reader(), "\n"].concat(), &set);
        (code, held_by(&into).len(), output)
    };
    let (code, taken, output) = read(&receipt("first"));
    let tail_lines = format!(
        "{}{}",
        line("first", "codegen-units=1"),
        line("first", "passed")
    );
    assert_eq!(
        (code, taken),
        (Some(0), 2),
        "the later pair with its receipt: {output}"
    );
    assert!(
        output.ends_with(&tail_lines),
        "the count and the verdict, last: {output}"
    );
    let four = receipt("first").replacen(&line("first", "passed"), "", 1);
    let (code, taken, output) = read(&four);
    assert!(
        code == Some(1) && taken == 0 && output.contains(" is not the receipt of "),
        "a receipt with no verdict line: {output}"
    );
    let verdict_said = format!("/{checked} does not hold the digest of ");
    for (row, text) in [
        ("no symbols file", None),
        (
            "a refusal",
            Some(line("first", "refused x: libtest's crate test")),
        ),
        ("another copy's digest", Some(line("other", "passed"))),
    ] {
        match &text {
            Some(text) => std::fs::write(kind.join(&checked), text).unwrap(),
            None => std::fs::remove_file(kind.join(&checked)).unwrap(),
        }
        let (code, taken, output) = read(&receipt("first"));
        assert!(
            code == Some(1) && taken == 0 && output.contains(&verdict_said),
            "{row}: {output}"
        );
    }
    let trailed = format!(
        "{}{}",
        line("first", "passed"),
        line("first", "refused x: libtest's crate test")
    );
    std::fs::write(kind.join(&checked), trailed).unwrap();
    let (code, taken, output) = read(&receipt("first"));
    assert!(
        code == Some(1) && taken == 0 && output.contains(&verdict_said),
        "a refusal line behind the passing line: {output}"
    );
    let aside = scratch.path().join("passed-aside");
    std::fs::write(&aside, line("first", "passed")).unwrap();
    std::fs::remove_file(kind.join(&checked)).unwrap();
    std::os::unix::fs::symlink(&aside, kind.join(&checked)).unwrap();
    let (code, taken, output) = read(&receipt("first"));
    assert!(
        code == Some(1) && taken == 0 && output.contains(&verdict_said),
        "a link to a file that holds the passing line: {output}"
    );
    std::fs::remove_file(kind.join(&checked)).unwrap();
    std::fs::write(kind.join(&checked), line("first", "passed")).unwrap();

    let (code, output) = published("second", ":");
    let refusal = format!("/{measure} stands, and this block publishes no copy over it\n");
    assert!(
        code == Some(1) && output.contains(&refusal) && !output.contains("  codegen-units=1\n"),
        "a copy planted at the copy's name: {output}"
    );
    assert_eq!(
        held_by(&kind),
        installed("first"),
        "the planted copy and its files stand: {output}"
    );
    let refused = |setup: &str, row: &str| {
        fresh();
        let (code, output) = published("planted", setup);
        assert!(
            code == Some(1) && output.contains(&refusal),
            "{row}: {output}"
        );
        let staged = |(name, _): &(String, String)| name.contains('.') && !name.contains('-');
        let left: Vec<String> = (held_by(&kind).into_iter().filter(staged))
            .map(|(name, _)| name)
            .collect();
        assert_eq!(
            left,
            [".publish.lock", "closure.txt"],
            "{row}: no staged file stays"
        );
        held_by(&kind)
    };
    let held = refused("echo other > \"$copy\"", "another file at the copy's name");
    let copy = held.iter().find(|(name, _)| *name == measure);
    assert_eq!(
        copy.map(|(_, text)| text.as_str()),
        Some("other"),
        "the planted file stands"
    );
    assert!(
        !held
            .iter()
            .any(|(name, _)| [&binder, &pair, &units, &checked].contains(&name))
    );
    let link = "ln -s nowhere \"$copy\"\nplain() { :; }";
    let held = refused(
        link,
        "a dangling link at the copy's name, past the type check",
    );
    let copy = held.iter().find(|(name, _)| *name == measure);
    assert_eq!(copy.map(|(_, text)| text.as_str()), Some("no regular file"));
    let raced = concat!(
        "echo arrived > \"$root/scripts/tool.sh.arrives\"\n",
        "mv() { if test \"${!#}\" = \"$copy\"; then echo arrived > \"$copy\"; fi; ",
        "command mv \"$@\"; }"
    );
    let skipped = concat!(
        "echo arrived > \"$root/scripts/tool.sh.arrives\"\n",
        "mv() { if test \"${!#}\" = \"$copy\"; then echo arrived > \"$copy\"; ",
        "echo \"mv: not replacing '$copy'\" >&2; return 1; fi; command mv \"$@\"; }"
    );
    let fallen = concat!(
        "echo arrived > \"$root/scripts/tool.sh.arrives\"; : > \"$root/scripts/tool.sh.unsupported\"\n",
        "mv() { if test \"${!#}\" = \"$copy\"; then echo arrived > \"$copy\"; ",
        "command mv -f -T -- \"${@: -2:1}\" \"$copy\"; return; fi; command mv \"$@\"; }"
    );
    for (build, setup, row) in [
        (
            "raced",
            raced,
            "a copy that arrives behind the check and ahead of the rename",
        ),
        (
            "skipped",
            skipped,
            "an mv that gives a failing status for the rename it skips",
        ),
    ] {
        fresh();
        let (code, output) = published(build, setup);
        assert!(
            code == Some(1) && output.contains(&refusal),
            "{row}: the rename replaces nothing and the block ends: {output}"
        );
        let held = held_by(&kind);
        let copy = held.iter().find(|(name, _)| *name == measure);
        assert_eq!(
            copy.map(|(_, text)| text.as_str()),
            Some("arrived"),
            "{row}"
        );
        let staged = |(name, _): &&(String, String)| name.contains('.') && !name.contains('-');
        let left: Vec<&str> = held
            .iter()
            .filter(staged)
            .map(|(name, _)| name.as_str())
            .collect();
        assert_eq!(
            left,
            [".publish.lock", "closure.txt"],
            "{row}: no staged file stays"
        );
    }

    let linked = concat!(
        ": > \"$root/scripts/tool.sh.linked\"\n",
        "mv() { if test \"${!#}\" = \"$copy\"; then ln -- \"${@: -2:1}\" \"$copy\"; fi; ",
        "command mv \"$@\"; }"
    );
    let mut missed = Vec::new();
    for (build, setup, row) in [
        (
            "fallen",
            fallen,
            "a copy that arrives behind the check where the file system refuses the no-replace rename",
        ),
        (
            "linked",
            linked,
            "a second name of the staged file that arrives behind the check",
        ),
        (
            "planted",
            "ln -- \"$staged\" \"$copy\"",
            "a second name of the staged file at the copy's name ahead of the check",
        ),
    ] {
        fresh();
        let (code, output) = published(build, setup);
        let held = held_by(&kind);
        let copy = (held.iter())
            .find(|(name, _)| *name == measure)
            .map(|(_, text)| text.clone());
        let left: Vec<&str> = (held.iter())
            .filter(|(name, _)| name.contains('.') && !name.contains('-'))
            .map(|(name, _)| name.as_str())
            .collect();
        let standing = match build {
            "fallen" => "arrived".to_owned(),
            _ => format!("{build}-measure"),
        };
        let refused = code == Some(1) && output.contains(&refusal);
        let unpublished = !output.contains("  codegen-units=1\n");
        if !(refused
            && unpublished
            && copy.as_deref() == Some(standing.as_str())
            && left == [".publish.lock", "closure.txt"])
        {
            let tail = &output[output.len().saturating_sub(400)..];
            missed.push(format!(
                "{row}: exit {code:?}, copy {copy:?}, staged {left:?}: {tail}"
            ));
        }
    }
    assert!(
        missed.is_empty(),
        "the entry at the copy's name stands, the block prints no receipt and no staged file stays: {missed:#?}"
    );

    fresh();
    let unmoved = concat!(
        ": > \"$root/scripts/tool.sh.unsupported\"\n",
        "mv() { if test \"${!#}\" = \"$copy\"; then return 1; fi; command mv \"$@\"; }"
    );
    let (code, output) = published("unmoved", unmoved);
    let row = "a copy's rename that fails with no entry at the copy's name";
    assert!(
        code == Some(1) && !output.contains(&refusal),
        "{row}: the block ends and names no standing copy: {output}"
    );
    let names: Vec<String> = held_by(&kind).into_iter().map(|(name, _)| name).collect();
    assert_eq!(
        names,
        [".publish.lock", "closure.txt", "start-form.lock"],
        "{row}: the trap removes every staged file"
    );

    fresh();
    let replaced = concat!(
        "echo other > \"$root/scripts/tool.sh.replaces\"\n",
        "mv() { command mv \"$@\" || return; ",
        "if test \"${!#}\" = \"$copy\"; then echo other > \"$staged\"; fi; }"
    );
    let (code, output) = published("replaced", replaced);
    let row = "another file put at the staging name behind the copy's rename";
    assert_eq!(code, Some(0), "{row}: {output}");
    let held = held_by(&kind);
    let at_staging: Vec<&str> = (held.iter())
        .filter(|(name, _)| name.starts_with("measure."))
        .map(|(_, text)| text.as_str())
        .collect();
    assert_eq!(
        at_staging,
        ["other"],
        "{row}: the entry at the staging name stands"
    );
    let copy = held.iter().find(|(name, _)| *name == measure);
    assert_eq!(
        copy.map(|(_, text)| text.as_str()),
        Some("replaced-measure"),
        "{row}: the copy stands at its final name"
    );

    fresh();
    let failing = "mv() { case \"${3##*/}\" in bind.*) return 1 ;; *) command mv \"$@\" ;; esac; }";
    let (code, output) = published("unbound", failing);
    let held = held_by(&kind);
    let row = "a binder rename that fails behind the copy's rename";
    assert_eq!(code, Some(1), "{row}: {output}");
    let names: Vec<&str> = held.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(
        names,
        [".publish.lock", "closure.txt", "start-form.lock"],
        "{row}: the trap removes the copy it renamed and every staged file"
    );

    let fails = |staging: &str| {
        format!(
            "mv() {{ case \"${{3##*/}}\" in {staging}.*) return 1 ;; *) command mv \"$@\" ;; esac; }}"
        )
    };
    let landed =
        "mv() { command mv \"$@\" || return; case \"${3##*/}\" in pair.*) return 1 ;; esac; }";
    for (setup, row) in [
        (
            fails("units"),
            "a count file's rename that fails behind the binder's rename",
        ),
        (
            fails("symbols"),
            "a symbols file's rename that fails behind the count file's rename",
        ),
        (
            fails("pair"),
            "a pair file's rename that fails behind the symbols file's rename",
        ),
        (
            landed.to_owned(),
            "a pair file's rename that takes effect and then reports a failure",
        ),
        (
            "cmp() { case \"$3\" in /dev/fd/4) return 1 ;; *) command cmp \"$@\" ;; esac; }".to_owned(),
            "a final compare of the published symbols file that fails",
        ),
        (
            "printf() { case \"$1\" in 'trees %s'*) return 1 ;; *) builtin printf \"$@\" ;; esac; }"
                .to_owned(),
            "a receipt that the block fails to write behind the final checks",
        ),
    ] {
        fresh();
        let (code, output) = published("unfinished", &setup);
        assert_eq!(code, Some(1), "{row}: {output}");
        let names: Vec<String> = held_by(&kind).into_iter().map(|(name, _)| name).collect();
        assert_eq!(
            names,
            [".publish.lock", "closure.txt", "start-form.lock"],
            "{row}: the trap removes each final name the block renamed and every staged file"
        );
        let (code, output) = published("again", ":");
        assert!(
            code == Some(0) && output.ends_with(&receipt("again")),
            "{row}: a second run of the block publishes its pair: {output}"
        );
        assert_eq!(held_by(&kind), installed("again"), "{row}");
    }
}
