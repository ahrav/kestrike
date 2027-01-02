//! The module's functions, constants and macros beside the ones they repeat: those of the kind `io2`'s driver, and those of the two forms of `cell_form.rs`.

use super::super::cell::exercise::OWNER_LOCK;
use super::super::io2::tenure_tests::{block_commented, doubled, form_functions, signature_tokens};

const COMPILED: &str = include_str!("cell_form.rs");
const START: &str = include_str!("cell_form.start.rs");
const DRIVER: &str = include_str!("../io2/characterize.rs");
const MEASURE: &str = include_str!("../io2/measure.rs");
const KIND_START: &str = include_str!("../io2/cell_form.start.rs");
const CELL: &str = include_str!("../cell/measure.rs");

/// The calls that the kind's files make by another path than this module's, each with its form here, and the rows that the kind's conversion makes from finished ones, which a table names itself.
const CALLS: [(&str, &str); 13] = [
    // A sum, an end and a collected run are read through functions, so that no other file makes one.
    (
        r#"let mut rates = json!({"bodies": sums.bodies, "blocks": sums.blocks});"#,
        r#"let (bodies, blocks) = sums.both(); let mut rates = json!({"bodies": bodies, "blocks": blocks});"#,
    ),
    ("stopped.writer", "stopped.writer()"),
    ("stopped.why.clone()", "stopped.why().to_owned()"),
    ("&collected.lines", "collected.lines()"),
    (
        "raw.map(|raw| &raw.output_sha256)",
        "raw.map(Collected::output_sha256)",
    ),
    (
        "raw.map(|raw| &raw.receipt_sha256)",
        "raw.map(Collected::receipt_sha256)",
    ),
    ("raw.map(|raw| &raw.lines)", "raw.map(Collected::lines)"),
    ("Some(&admission.lock)", "Some(admission.lock())"),
    (
        "let twins = renamed(&lines, kind, (&CAPTURED[..], SUFFIX)); lines.extend(twins); Ok((lines, rates))",
        "Ok((lines, rates))",
    ),
    (
        "unresolved(state, error.kind())",
        "cell_form::misplaced(state, error.kind())",
    ),
    ("fitted(bytes, size)", "cell_form::fitted(bytes, size)"),
    ("super::cell_form::serial_shown", "serial_shown"),
    ("super::measure::held_apart", "held_apart"),
];

/// The places where the copy departs from the kind's driver to cure a fault of it, each with the kind's text and the text here. The kind's driver keeps them while its files are sealed.
const CURED: [(&str, &str); 51] = [
    // The run starts fio's program and the tools as root by their paths and writes in the state directory, so no other account may put another entry there.
    (
        "settled(&inputs.state, 0)?;",
        r#"settled(&inputs.state, 0)?; held_alone("STATE", &inputs.state)?;"#,
    ),
    (
        "fio_placed(state, &path)?;",
        r#"fio_placed(state, &path)?; held_alone("FIO", &path)?;"#,
    ),
    (
        r#"let first = var("KESTRIKE_CELL_WORKLOAD")"#,
        r#"if let Some(tools) = var("KESTRIKE_CELL_TOOLS") { held_alone("TOOLS", Path::new(&tools))?; } let first = var("KESTRIKE_CELL_WORKLOAD")"#,
    ),
    // A caller that names no serial is refused ahead of the state directory.
    (
        "fio_named(var)?; let spans",
        "fio_named(var)?; let named = serial.as_deref().ok_or(UNNAMED)?; let spans",
    ),
    // The name that the mark's removal takes is free ahead of the run.
    (
        "custody_begun(&self.held(), self.boot, true)",
        "self.aside_free()?; let state = (self.inputs.state.as_path(), self.sealing); let node = OwnNode::made_by(self.make, state, self.owner, self.rdev)?; custody_begun(&self.held(), self.boot, true)",
    ),
    // The removal of the mark by hand is offered at the state path, and a refusal under the mark is claimed for it, so only where that path is read to name the locked directory.
    (
        "match custody_ended(&self.held(), self.boot, true, Ok(((), stop)))",
        "let ended = custody_ended(&self.held(), self.boot, true, Ok(((), stop))); let named = binding::state_held(self.sealing, &self.inputs.state).is_ok(); match ended",
    ),
    (
        "match own { true => UNSTOPPED_NOTE, false => UNOWNED_NOTE, }",
        "match (own, named) { (_, false) => MOVED_NOTE, (true, true) => UNSTOPPED_NOTE, (false, true) => UNOWNED_NOTE, }",
    ),
    (
        r#"=> Ok(Some(format!("{what}: {UNWRITTEN_NOTE}"))),"#,
        r#"=> { let path = if named { "" } else { UNNAMED_NOTE }; Ok(Some(format!("{what}: {UNWRITTEN_NOTE}{path}"))) }"#,
    ),
    // A time is held to the one form in which the raw judge prints it.
    (
        "false => rest.to_owned(),",
        r#"false if one_time(rest) => rest.to_owned(), false => { return Err(format!("measure-judge printed {counterpart} in another form")); }"#,
    ),
    // `fio-run` can exit 0 with a process of fio still at work, so the mark leaves only behind a wait for each.
    (
        "let stated = Stated",
        "let adopted = match adopting() { Ok(adopted) => adopted, Err(reason) => return usage(&reason), }; let stated = Stated",
    ),
    (
        "node: &|| node_of(&admission.host, named, &node_opened),",
        "node: &|| node_of(&admission.host, named, &node_opened), childless: &|clock| adopted.childless(clock),",
    ),
    (
        "held(&mut *clock).map_err(Stopped::behind_exit_0)?; match (self.node)()",
        "(self.childless)((&mut *clock, limit_us)).map_err(|why| { let writer = Writer::Exited; Stopped { why, writer } })?; held(&mut *clock).map_err(Stopped::behind_exit_0)?; match (self.node)()",
    ),
    // A look at the node's name that fails behind the writing says what may have been written.
    (
        r#"let other = "the node at the device's name shows another device number behind fio-run";"#,
        r#"let other = "the node at the device's name shows another device number behind fio-run, so the writes may have reached another device";"#,
    ),
    (
        r#"format!("{refused}, behind fio-run")"#,
        r#"format!("{refused}, behind fio-run, so the writes may have reached another device")"#,
    ),
    // A print that standard output does not take holds no write of the mark, and holds the locks for no longer than its bound, and one that ends behind that bound is dated so by its own thread.
    (
        "match raw.run(&stated, &mut clock_us, &load)",
        "let mut pause = || std::thread::sleep(MARK_PAUSE / 10); match raw.run(&stated, &mut clock_us, &load)",
    ),
    (
        "Ok((ended, proven)) => { let exit = printed(&ended, &mut Printed); if !proven { raw.mark_held(&mut || std::thread::sleep(MARK_PAUSE)); } exit }",
        "Ok((ended, proven)) => reported(ended, (Printed, clock_us), (&mut clock_us, &mut pause), || { if !proven { raw.mark_held(&mut || std::thread::sleep(MARK_PAUSE)); } },),",
    ),
    // The volume is read by this module's probe, which reads the serial as the node's check does and holds the volume to the serial that the caller names, by the driver's one read of it. `PROBED` lists where it departs from the cell's.
    (
        r#"let read = unmarked(binder.host(), |lock| { device(serial.as_deref(), &inputs, &binder, lock) }); let device = read(&lock).map_err(|why| format!("KESTRIKE_CELL_DEVICE: {why}"))?; volume_admitted((device.step, device.size), inputs.bytes)?;"#,
        "let device = probed(&inputs.base(), OsStr::new(named), &binder, &lock)?;",
    ),
    // The root of an attribute is a directory, and the attribute is opened for data only behind a read of its type and its mount.
    (
        "let root = File::open(sys).ok()?;",
        "let mut options = std::fs::OpenOptions::new(); let root = options.read(true).custom_flags(libc::O_DIRECTORY); let root = root.open(sys).ok()?;",
    ),
    (
        "let flags = libc::O_NOFOLLOW | libc::O_NONBLOCK; let mut options = std::fs::OpenOptions::new(); let file = options.read(true).custom_flags(flags).open(path).ok()?; if !file.metadata().ok()?.is_file() || mount(&file)?.0 != base { return None; }",
        "let on_base = |pin: &File| mount(pin).is_some_and(|(id, _)| id == base); let file = regular_opened(path, libc::O_NOFOLLOW, on_base)?;",
    ),
    // The owner lock's acquisition can remove or move an input, so more entries than its file are compared ahead of it.
    (
        r#"use std::os::unix::fs::MetadataExt; let named = match std::fs::symlink_metadata(held.join(OWNER_LOCK)) {
            Ok(entry) => std::collections::HashSet::from([(entry.dev(), entry.ino())]),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
            Err(_) => return Some("KESTRIKE_CELL_STATE"),
        };"#,
        r#"let Ok(named) = acquired_numbers(held) else { return Some("KESTRIKE_CELL_STATE"); };"#,
    ),
    (
        r#""a path that the check reads to an entry other than the owner lock's file in the state directory""#,
        r#""a path that the check reads to an entry apart from the owner lock's file and from each entry of the state directory that the lock's acquisition can remove or move""#,
    ),
    // The stop mark's type is read by its name ahead of the cell's read of the mark for the start tree alone, whose cell opens the mark for data ahead of a read of its type. This tree's cell reads the type on a pin.
    (
        "marked(&binding::held_state(lock), &boot)?;",
        r#"let held = binding::held_state(lock);
        match std::fs::symlink_metadata(held.join("cell-unstopped")) {
            Ok(mark) if mark.is_file() => {}
            Ok(_) => return Err("cell-unstopped: an entry that is no regular file".to_owned()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(format!("cell-unstopped: {:?}", error.kind())),
        }
        marked(&held, &boot)?;"#,
    ),
    // The program is opened for data only behind a read of its type.
    (
        "let opened = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK).open(path); let file = opened.ok()?;",
        "let file = regular_opened(path, 0, |_| true)?;",
    ),
    // The run starts fio's program as root, so no other account may own it or write it.
    (
        "if !meta.is_file() || meta.mode() & 0o111 == 0 || meta.len() > FIO_BYTES",
        "let caller = unsafe { libc::geteuid() }; let supplied = cell_form::supplied(meta.uid(), meta.mode(), caller); if !meta.is_file() || meta.mode() & 0o111 == 0 || !supplied || meta.len() > FIO_BYTES",
    ),
    (
        r#""a regular file with an execute bit of at most {FIO_BYTES} bytes that the command reads""#,
        r#""a regular file with an execute bit of at most {FIO_BYTES} bytes that root or the command's user owns, that neither its group nor others can write and that the command reads""#,
    ),
    // The node's type and number are read with no open for data, which could wait on the device under both locks.
    (
        "libc::O_NOFOLLOW | libc::O_NONBLOCK; let mut options = std::fs::OpenOptions::new(); let opened",
        "libc::O_PATH | libc::O_NOFOLLOW; let mut options = std::fs::OpenOptions::new(); let opened",
    ),
    // The node is held open until the run ends, so its number passes to no other volume in the run, and the serial that the run states is the one read under the number of the open node.
    (
        "let rdev = node_of(&host, (&device.serial, &device.namespace), &node_opened)?;",
        "let node = node_held(&host, (&device.serial, &device.namespace), &node_kept)?;",
    ),
    (
        "serial: device.serial, namespace: device.namespace, host,",
        "namespace: device.namespace, host,",
    ),
    (
        "boot: device.boot, rdev, _guard: guard,",
        "boot: device.boot, length: device.size, node, _guard: guard,",
    ),
    (
        "serial: &admission.serial,",
        "serial: &admission.node.serial,",
    ),
    (
        "let named = (admission.serial.as_str(), admission.namespace.as_str());",
        "let named = (admission.node.serial.as_str(), admission.namespace.as_str());",
    ),
    (
        "rdev: admission.rdev,",
        "rdev: admission.node.rdev, make: &made, owner: 0,",
    ),
    // `RECORD` states the depth of the raw rates beside them.
    (
        "sums, workload: sealed,",
        "sums, raw_depth: raw_depth(&bytes), workload: sealed,",
    ),
    (
        "load_start: load(),",
        "load_start: load(), host_class: host_class(admission.host.sys()), length: admission.length, wall_start_us: wall_us(), raw_depth: &admission.raw_depth,",
    ),
    (
        r#""rates": rates,"#,
        r#""rates": rates, "depth": stated.raw_depth,"#,
    ),
    // `RECORD` tells a run from one on another host, in another boot or at another time, and states the volume's length.
    (
        "boot: &admission.boot,",
        "boot: &admission.boot, wall: &wall_us,",
    ),
    (
        r#""load_start": stated.load_start,"#,
        r#""load_start": stated.load_start, "host": {"class": stated.host_class, "boot": self.boot}, "wall_start_us": stated.wall_start_us,"#,
    ),
    (
        r#""rdev": self.rdev"#,
        r#""rdev": self.rdev, "length": stated.length,"#,
    ),
    (
        r#"record["load_end"] = json!(load_end);"#,
        r#"record["load_end"] = json!(load_end); record["wall_end_us"] = json!((self.wall)());"#,
    ),
    // The judge's lines stand in the record of a run with exit 0 alone.
    (
        r#""lines": raw"#,
        r#""lines": raw.filter(|_| cut.is_none())"#,
    ),
    // A path that the walk for a procfs mount cannot follow to its end is not shown to be clear of one.
    (
        r#"symlink_metadata(at.join(".")).is_err() => { return false; }"#,
        r#"symlink_metadata(at.join(".")).is_err() => { return true; }"#,
    ),
    (
        "let Ok(entry) = std::fs::symlink_metadata(&at) else { return false; };",
        "let Ok(entry) = std::fs::symlink_metadata(&at) else { return true; };",
    ),
    (
        "let Ok(target) = std::fs::read_link(&at) else { return false; }; if links > 40 { return false; }",
        "let Ok(target) = std::fs::read_link(&at) else { return true; }; if links > 40 { return true; }",
    ),
    (
        r#"refused("a path that leads through no procfs mount")"#,
        r#"refused("a path that leads through no procfs mount and that the walk for one follows to its end, with every level read and at most 40 links",)"#,
    ),
    // The writer is handed a node of the run's own, whose number no other device takes while the run holds the admitted one, and not the caller's name, which can lead to another device by the writer's open.
    (
        "(&self, clock: &mut dyn FnMut() -> Option<u64>) -> Result<Collected, Stopped>",
        "(&self, node: &OwnNode, clock: &mut dyn FnMut() -> Option<u64>) -> Result<Collected, Stopped>",
    ),
    (
        r#""--device".as_ref(), inputs.device.as_os_str(),"#,
        r#""--device".as_ref(), node.handed().as_os_str(),"#,
    ),
    (
        "[fio, &inputs.device, &job, &output]",
        "[fio, node.handed(), &job, &output]",
    ),
    (
        "let collected = self.collected(clock);",
        "let collected = node_removed(self.collected(&node, clock), node);",
    ),
    (
        r#""node": inputs.device,"#,
        r#""node": inputs.device, "handed": inputs.state.join(OWN_NODE),"#,
    ),
    // The number's attribute is read as the serial's is, over zeroed records and with the root held open.
    (
        r#"shown_attribute(sys, &sys.join("block").join(namespace).join("dev"))"#,
        r#"serial_shown(sys, &sys.join("block").join(namespace).join("dev"))"#,
    ),
    (
        "named.as_deref() == Some(number.as_str())",
        "named.as_deref().map(str::trim) == Some(number.as_str())",
    ),
];

/// The places where the module's probe departs from the cell's, `device_by` of `cell/measure.rs`, each with the cell's text and the text here.
const PROBED: [(&str, &str); 6] = [
    // `probed` compares the serial behind the probe and reads the stop mark ahead of it, so the probe is handed neither.
    (
        "inputs: &Base, admitted: Option<&str>, kind",
        "inputs: &Base, kind",
    ),
    (
        "lock: &OwnerLock, read: impl FnOnce(&Path, &str) -> Result<(), String>",
        "lock: &OwnerLock",
    ),
    (
        r#"let same = |serial: &str| match admitted {
            Some(admitted) if admitted != serial => Err(format!(
                "the volume's serial reads {serial:?}, and KESTRIKE_CELL_ADMITTED_SERIAL names another"
            )),
            _ => Ok(()),
        };
        let host = kind.host();"#,
        "let host = kind.host();",
    ),
    // The read of a record refuses an entry at the discarded record's name where no record stands. Any record that stands refuses the run.
    (
        r#"let state = match inputs.launch {
            Some(_) => inputs.state.clone(),
            None => binding::held_state(lock),
        };
        read(&state, &boot)?;
        binding::discard_vacant(lock).map_err(|refused| format!("the mappings file: {refused}"))?;
        let held = kind.held"#,
        "let held = kind.held",
    ),
    // A binding of this boot is refused by its step, so nothing of sysfs is read for it.
    (
        r#"same(nvme.serial())?;
        if let Err(error) = shown_directory(host.sys(), &host.sys().join("block")) {
            return Err(format!("the block listing: {:?}", error.kind()));
        }
        match fs::symlink_metadata(&named) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Ok(_) => {
                return Err(format!(
                    "{namespace} is a live node beside the bound volume"
                ));
            }
            Err(error) => return Err(format!("{namespace}: {:?}", error.kind())),
        }
        if !host.on_vfio(nvme.bdf()) {
            return Err(format!(
                "the recorded controller {} is off vfio-pci beside the bound volume",
                nvme.bdf()
            ));
        }
        return Ok"#,
        "return Ok",
    ),
    // The serial is read as the node's check reads it, over zeroed records and with the root of sysfs held open.
    (
        r#"let serial = shown_attribute(host.sys(), &named.join("device/serial"));
        let serial = serial.ok_or("the serial is unreadable")?;
        same(&serial)?;"#,
        r#"let serial = serial_shown(host.sys(), &named.join("device/serial"));
        let serial = serial.ok_or("the serial is unreadable")?;"#,
    ),
];

/// The items that the cures and the table add, and the functions that read an end, a run or the lock for another file: the kind's files have none of them.
const ADDED: [&str; 44] = [
    "KERNEL_OWNED",
    "kernel_owned",
    "level",
    "held_alone",
    "held_alone_by",
    "alone",
    "ALONE",
    "UNNAMED",
    "one_time",
    "Raw <'_ >::aside_free",
    "adopting",
    "Adopting::childless",
    "PRINT_WAIT_US",
    "lines_written",
    "reported",
    "UNNAMED_NOTE",
    "MOVED_NOTE",
    "JUDGED",
    "table_admitted",
    "Stopped::why",
    "Stopped::writer",
    "Collected::lines",
    "Collected::output_sha256",
    "Collected::receipt_sha256",
    "Admission::lock",
    "probed",
    "serial_admitted",
    "DISCARD",
    "acquired_numbers",
    "regular_opened",
    "pinned_opened",
    "node_kept",
    "node_held",
    "raw_depth",
    "host_class",
    "wall_us",
    "OWN_NODE",
    "STANDS",
    "nodev",
    "made",
    "OwnNode::made_by",
    "OwnNode::handed",
    "OwnNode::removed",
    "node_removed",
];

/// The operator's texts that are written anew and compared with no text of the kind: the note names no case and no ids and states what the cures ask of the operator, and the three others say what lifts a mark by who wrote it and when its write failed.
const ANEW: [&str; 4] = ["NOTE", "UNSTOPPED_NOTE", "UNOWNED_NOTE", "UNWRITTEN_NOTE"];

/// What the caller's table adds to the functions that take it or hand it on, each with the kind's text in its place.
const TABLED: [(&str, &str); 6] = [
    (
        "if let Err(reason) = table_admitted(table) { return usage(&reason); } let admission",
        "let admission",
    ),
    ("table: Table, raw", "raw"),
    (
        "for &(measure, counterpart) in table",
        "for (measure, counterpart) in RAW",
    ),
    ("table: Table, var", "var"),
    (
        "table, inputs: &admission.inputs",
        "inputs: &admission.inputs",
    ),
    (
        "=> under_targets(self.table, collected.lines(), self.kind, self.sums, self.install_run,),",
        "=> { under_targets(collected.lines(), self.kind, self.sums, self.install_run) }",
    ),
];

/// `text` with one spacing of its tokens and no comment.
fn tokens(text: &str) -> String {
    let tokens: proc_macro2::TokenStream = text.parse().expect("the text tokenizes");
    tokens.to_string()
}

/// Each function of `source` with the tokens of its signature and its body, and each constant with those of its type and its value, and each macro with those of its rules. A function of an inherent impl stands under its type's name and its own. An attribute and a visibility are left out, and so is an item of another kind: an import, a type, a static and an impl of a trait.
fn items(source: &str) -> Vec<(String, String)> {
    use syn::spanned::Spanned;
    let file = syn::parse_file(source).expect("the source parses");
    let text = |span: proc_macro2::Span| tokens(&source[span.byte_range()]);
    let function = |signature: &syn::Signature, block: &syn::Block| {
        let signature = signature_tokens(&source[signature.span().byte_range()]);
        let block = text(block.brace_token.span.join());
        format!("{} {block}", signature.expect("a signature"))
    };
    let mut found = Vec::new();
    for item in &file.items {
        match item {
            syn::Item::Fn(item) => {
                found.push((item.sig.ident.to_string(), function(&item.sig, &item.block)));
            }
            syn::Item::Const(item) => {
                let (of, value) = (text(item.ty.span()), text(item.expr.span()));
                found.push((item.ident.to_string(), format!("{of} = {value}")));
            }
            syn::Item::Macro(syn::ItemMacro {
                ident: Some(name),
                mac,
                ..
            }) => found.push((name.to_string(), mac.tokens.to_string())),
            syn::Item::Impl(item) if item.trait_.is_none() => {
                let of = text(item.self_ty.span());
                for item in &item.items {
                    if let syn::ImplItem::Fn(item) = item {
                        let name = format!("{of}::{}", item.sig.ident);
                        found.push((name, function(&item.sig, &item.block)));
                    }
                }
            }
            _ => {}
        }
    }
    found
}

/// The names of `own`'s functions, constants and macros that no one item of `sealed` equals by name and tokens, but for [`CALLS`], [`CURED`], [`PROBED`], [`TABLED`], [`ADDED`] and [`ANEW`].
fn departures(own: &str, sealed: &[&str]) -> Vec<String> {
    let mut sealed: Vec<_> = sealed.iter().flat_map(|source| items(source)).collect();
    for (from, to) in CALLS.iter().chain(&CURED).chain(&PROBED) {
        let (from, to) = (tokens(from), tokens(to));
        for (_, text) in &mut sealed {
            *text = text.replace(&from, &to);
        }
    }
    let mut own = items(own);
    assert!(!own.is_empty(), "premise: the file holds a function");
    for (_, text) in &mut own {
        for (from, to) in TABLED {
            *text = text.replace(&tokens(from), &tokens(to));
        }
    }
    let departed = |(name, text): &(String, String)| {
        let named: Vec<_> = sealed.iter().filter(|(held, _)| held == name).collect();
        !matches!(named[..], [(_, held)] if held == text)
    };
    own.into_iter()
        .filter(departed)
        .map(|(name, _)| name)
        .filter(|name| !ADDED.contains(&name.as_str()) && !ANEW.contains(&name.as_str()))
        .collect()
}

/// Each function, constant and macro of the driver's files equals, token for token, the one of the same name in the kind `io2`'s driver or its measure as this tree holds them, but for the listed calls, the listed cures, the caller's table and the operator's note: elsewhere the copy refuses what that driver refuses, in its order and its words. The read of an attribute equals the one of the kind's start form, and the probe equals the cell's but for its own listed differences. The files and the five beside them are all that the module's root declares, each by a plain `mod` line. Each listed difference stands in the text it departs from, so none outlives the text that it was written for. The one name that the copy imports where the measure states it, the lock's, has the measure's value. The rule on the supplier of a program and the discarded record's name are the cell's, and the start form's read of the named serial has the body of the measure's but for the path of its refusal. As controls, a parameter of another type, a function of another name, a changed comparison and an attribute's read over an unwritten record are each found.
#[test]
fn each_function_of_the_driver_is_the_io2_kind_s_but_for_the_listed_calls() {
    let (admission, held) = (include_str!("admission.rs"), include_str!("held.rs"));
    let node = include_str!("node.rs");
    let files = [
        ("admission.rs", admission, &[DRIVER][..]),
        ("alone.rs", include_str!("alone.rs"), &[]),
        ("conversion.rs", include_str!("conversion.rs"), &[DRIVER]),
        ("driver.rs", include_str!("driver.rs"), &[DRIVER]),
        ("end.rs", include_str!("end.rs"), &[DRIVER]),
        ("fio.rs", include_str!("fio.rs"), &[DRIVER]),
        ("held.rs", held, &[DRIVER, MEASURE]),
        ("left.rs", include_str!("left.rs"), &[]),
        ("node.rs", node, &[DRIVER, KIND_START]),
        ("notes.rs", include_str!("notes.rs"), &[DRIVER]),
        ("own_node.rs", include_str!("own_node.rs"), &[]),
        ("pinned.rs", include_str!("pinned.rs"), &[]),
        ("probe.rs", include_str!("probe.rs"), &[CELL]),
        ("raw.rs", include_str!("raw.rs"), &[DRIVER]),
        ("receipt.rs", include_str!("receipt.rs"), &[DRIVER]),
        (
            "reserved.rs",
            include_str!("reserved.rs"),
            &[DRIVER, MEASURE],
        ),
        ("sums.rs", include_str!("sums.rs"), &[DRIVER]),
    ];
    let root = syn::parse_file(include_str!("mod.rs")).expect("the root parses");
    let declared: Vec<String> = (root.items.iter())
        .filter_map(|item| match item {
            syn::Item::Mod(item) => {
                let plain = item.attrs.is_empty() && item.content.is_none();
                assert!(plain, "{} is no plain `mod` line", item.ident);
                Some(format!("{}.rs", item.ident))
            }
            _ => None,
        })
        .collect();
    let mut held_files = files.map(|(file, ..)| file).to_vec();
    held_files.extend([
        "admission_tests.rs",
        "cell_form.rs",
        "forms_tests.rs",
        "own_node_tests.rs",
        "run_tests.rs",
        "stand_in.rs",
    ]);
    held_files.sort_unstable();
    assert_eq!(declared, held_files, "the root's files");
    let kind: Vec<_> = ([DRIVER, MEASURE, KIND_START].iter())
        .flat_map(|source| items(source))
        .collect();
    let cell = items(CELL);
    let rows = (CALLS.iter().chain(&CURED)).map(|row| (row, &kind));
    for ((from, _), texts) in rows.chain(PROBED.iter().map(|row| (row, &cell))) {
        let stands = |(_, text): &(String, String)| text.contains(&tokens(from));
        assert!(texts.iter().any(stands), "no text of its source: {from}");
    }
    for name in ADDED {
        let stands = kind.iter().any(|(held, _)| held == name);
        assert!(!stands, "{name} stands in the kind's files: compare it");
    }
    for (file, own, sealed) in files {
        assert_eq!(departures(own, sealed), Vec::<String>::new(), "{file}");
    }
    let lock = items(&format!("const OWNER_LOCK: &str = {OWNER_LOCK:?};"));
    assert!(items(MEASURE).contains(&lock[0]), "{lock:?}");
    let named = |source: &str, name: &str| {
        let mut found = items(source).into_iter();
        (found.find(|(held, _)| held == name)).expect("the item")
    };
    let (tools, binding) = (
        include_str!("../cell/tools.rs"),
        include_str!("../cell/binding.rs"),
    );
    assert_eq!(named(START, "supplied"), named(tools, "supplied"));
    let body = |source: &str| {
        let (_, text) = named(source, "serial_named");
        text[text.find('{').expect("a body")..].to_owned()
    };
    // The kind's measure takes the refusal by its form's path, and the start form states its own.
    let (from, to) = (tokens("cell_form::refused"), tokens("refused"));
    let kind_s = body(MEASURE);
    assert!(kind_s.contains(&from), "no text of its source: {from}");
    assert_eq!(body(START), kind_s.replace(&from, &to), "serial_named");
    let reserved = include_str!("reserved.rs");
    assert_eq!(named(reserved, "DISCARD"), named(binding, "DISCARD"));
    for (own, sealed, from, to, name) in [
        (
            held,
            &[DRIVER, MEASURE][..],
            "owner: u32)",
            "owner: u64)",
            "held_admitted",
        ),
        (
            held,
            &[DRIVER, MEASURE],
            "fn held_apart(",
            "fn held_aside(",
            "held_aside",
        ),
        (
            admission,
            &[DRIVER],
            "> timed_s",
            ">= timed_s",
            "limit_admitted",
        ),
        (
            node,
            &[DRIVER, KIND_START],
            "::zeroed()",
            "::uninit()",
            "serial_shown",
        ),
    ] {
        let changed = own.replacen(from, to, 1);
        assert_eq!(departures(&changed, sealed), [name], "{to}");
    }
}

/// The two forms hold the same functions with the same signatures. The start form names none of the six items that the start commit lacks. As controls, a start form with a function commented out or doubled differs from the compiled one.
#[test]
fn the_two_forms_of_the_cell_s_calls_hold_the_same_functions_with_the_same_signatures() {
    let forms = [COMPILED, START];
    let [compiled, start] = forms.map(|form| form_functions(form).unwrap());
    assert_eq!(compiled, start);
    let names: Vec<&str> = start.iter().map(|(name, _)| name.as_str()).collect();
    let held = [
        "refused",
        "misplaced",
        "path_of",
        "fitted",
        "supplied",
        "swept",
        "serial_named",
    ];
    assert_eq!(names, held);
    for lacked in [
        "Reader::refused",
        "Reader::misplaced",
        "measure::fitted",
        "tools::supplied",
        "binding::swept",
        "measure::serial_named",
    ] {
        assert!(!START.contains(lacked), "the start form names {lacked}");
    }
    for changed in [block_commented(START, "fitted"), doubled(START, "fitted")] {
        assert_ne!(form_functions(&changed).unwrap(), compiled, "a control");
    }
}
