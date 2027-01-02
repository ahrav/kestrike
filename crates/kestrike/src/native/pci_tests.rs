use std::fs;
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::pci::{Access, Command, Function, attribute};
use crate::bind::Host;

/// A scratch function directory, an entry of the crate's checked scratch base, whose `config` is 256 bytes with the command register `command` and, when `capabilities` is `Some(flr)`, a power-management capability then a PCI Express capability whose function-level-reset bit is `flr`. Its drop removes the directory, so one is made by [`Dir::new`] alone outside this module's cases, and a case that shares it shares the one value.
pub(crate) struct Dir(pub(super) PathBuf);

/// The command register of the scripted function in `dir`: the two bytes at offset 4 of its `config` and no byte more, so the read ends on a backing that has no end. `None` where they cannot be read.
pub(super) fn command_at(dir: &Path) -> Option<u16> {
    let config = fs::File::open(dir.join("config")).ok()?;
    let mut bytes = [0; 2];
    config.read_exact_at(&mut bytes, 4).ok()?;
    Some(u16::from_le_bytes(bytes))
}

/// Sets or clears Transactions Pending of the scripted function in `dir`, one that [`function_files`] wrote with a capability list, as a function does that has, or no longer has, a request of its own unanswered. The bit is the one of value 0x20 in Device Status, and the register's other bits are written clear.
pub(crate) fn set_pending(dir: &Path, pending: bool) {
    set_device_status(dir, if pending { 0x0020 } else { 0 });
}

/// Writes `status` as Device Status of the scripted function in `dir`, one that [`function_files`] wrote with a capability list: the register 0x0A bytes into the PCI Express capability, which that list places at 0x50.
fn set_device_status(dir: &Path, status: u16) {
    let config = fs::OpenOptions::new()
        .write(true)
        .open(dir.join("config"))
        .unwrap();
    config.write_all_at(&status.to_le_bytes(), 0x5A).unwrap();
}

/// Writes into `dir` the `config` and the write-only `reset` of a scripted function, as [`Dir::new`] describes them.
pub(super) fn function_files(dir: &Path, command: u16, capabilities: Option<bool>) {
    let mut config = [0u8; 256];
    config[4..6].copy_from_slice(&command.to_le_bytes());
    if let Some(flr) = capabilities {
        config[6] = 1 << 4;
        config[0x34] = 0x40;
        config[0x40..0x42].copy_from_slice(&[0x01, 0x50]);
        config[0x50..0x52].copy_from_slice(&[0x10, 0x00]);
        let caps: u32 = if flr { 1 << 28 } else { 0 };
        config[0x54..0x58].copy_from_slice(&caps.to_le_bytes());
    }
    fs::write(dir.join("config"), config).unwrap();
    fs::write(dir.join("reset"), "").unwrap();
    fs::set_permissions(dir.join("reset"), fs::Permissions::from_mode(0o200)).unwrap();
}

impl Dir {
    pub(crate) fn new(command: u16, capabilities: Option<bool>) -> Self {
        let base = crate::bind::fixture::temp_base();
        let dir = crate::scratch::own_dir(&base, "pci-fixture", 0o700);
        function_files(&dir, command, capabilities);
        Self(dir)
    }

    /// The function's directory, for a reader of its files.
    pub(crate) fn path(&self) -> &Path {
        &self.0
    }

    pub(crate) fn command(&self) -> u16 {
        self.command_read().unwrap()
    }

    /// The command register, or `None` where the fixture's `config` cannot be read: for a reader that must not unwind, as a drop.
    pub(crate) fn command_read(&self) -> Option<u16> {
        command_at(&self.0)
    }

    /// Writes `command` as the command register, as a function does whose register changes under its driver.
    pub(crate) fn set_command(&self, command: u16) {
        let config = fs::OpenOptions::new()
            .write(true)
            .open(self.0.join("config"));
        let written = config.and_then(|config| config.write_all_at(&command.to_le_bytes(), 4));
        written.unwrap();
    }

    pub(super) fn reset_written(&self) -> String {
        let reset = self.0.join("reset");
        fs::set_permissions(&reset, fs::Permissions::from_mode(0o600)).unwrap();
        fs::read_to_string(reset).unwrap()
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The scripted function's directory grants group and others nothing and is an entry of the checked scratch base, so no other user can replace its `config` or its `reset`, or rename it or a directory on the path to it, under a case that reads its files.
#[test]
fn the_scripted_function_s_directory_is_the_test_user_s_own() {
    const ID: &str = "native::pci_tests::the_scripted_function_s_directory_is_the_test_user_s_own";
    super::bringup_tests::also_under_a_refused_temporary_directory(ID, || {
        let dir = Dir::new(0x0406, None);
        let mode = fs::metadata(&dir.0).unwrap().permissions().mode();
        assert_eq!(mode & 0o077, 0, "the fixture's directory: {mode:o}");
        let base = crate::bind::fixture::temp_base();
        assert_eq!(dir.0.parent(), Some(base.as_path()), "the fixture's base");
    });
}

/// Clearing bus mastering clears only its bit and reads back; setting it restores the bit; the command reader reports the register either way.
#[test]
fn bus_master_changes_only_its_bit() {
    let dir = Dir::new(0x0406, Some(false));
    let function = Function::file_backed(&dir.0).unwrap();
    assert_eq!(function.command().unwrap(), 0x0406);
    function.set_bus_master(false).unwrap();
    assert_eq!(dir.command(), 0x0402);
    assert_eq!(function.command().unwrap(), 0x0402);
    function.set_bus_master(true).unwrap();
    assert_eq!(dir.command(), 0x0406);
    assert_eq!(function.command().unwrap(), 0x0406);
}

/// Function-level reset is found through the capability list, absent without the PCI Express bit or the list, and a reset without it is refused with nothing written.
#[test]
fn reset_requires_advertised_function_level_reset() {
    let capable = Dir::new(0, Some(true));
    let function = Function::file_backed(&capable.0).unwrap();
    assert!(function.flr());
    function.reset().unwrap();
    assert_eq!(capable.reset_written(), "1");
    for capabilities in [Some(false), None] {
        let dir = Dir::new(0, capabilities);
        let function = Function::file_backed(&dir.0).unwrap();
        assert!(!function.flr());
        assert_eq!(
            function.reset().unwrap_err().kind(),
            io::ErrorKind::Unsupported
        );
        assert_eq!(dir.reset_written(), "");
    }
}

/// A capability list that loops never resolves to function-level reset.
#[test]
fn a_looping_capability_list_ends() {
    let dir = Dir::new(0, None);
    let mut config = fs::read(dir.0.join("config")).unwrap();
    config[6] = 1 << 4;
    config[0x34] = 0x40;
    config[0x40..0x42].copy_from_slice(&[0x01, 0x40]);
    fs::write(dir.0.join("config"), config).unwrap();
    assert!(!Function::file_backed(&dir.0).unwrap().flr());
}

/// A function without its control files is refused at open, and through the judged open as well: where the mount table shows no cover and the host shows no `config`, the port's opener reads the absence at its own open of that path.
#[test]
fn a_missing_function_is_refused() {
    let dir = Dir::new(0, None);
    fs::remove_file(dir.0.join("reset")).unwrap();
    assert_eq!(
        Function::file_backed(&dir.0).unwrap_err().kind(),
        io::ErrorKind::NotFound
    );
    let scratch = Scratch::new("");
    fs::remove_file(scratch.host.pci(BDF).join("config")).unwrap();
    let judged = scratch.opened(Function::open).map_err(|(kind, _)| kind);
    assert_eq!(judged, Err(io::ErrorKind::NotFound), "the judged open");
}

/// A command register reading all zeroes is no live function's, so the change is refused in either direction before any write; here the backend answers every read with zeroes.
#[test]
fn an_all_zero_command_register_is_refused() {
    let dir = Dir::new(0, None);
    fs::remove_file(dir.0.join("config")).unwrap();
    std::os::unix::fs::symlink("/dev/zero", dir.0.join("config")).unwrap();
    let function = Function::file_backed(&dir.0).unwrap();
    assert_eq!(
        function.set_bus_master(true).unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );
    assert_eq!(
        function.set_bus_master(false).unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );
    assert_eq!(
        function.command().unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );
}

/// A clear whose read-back is all zeroes proves no stop: the command reader refuses that register as no live function's, so the stop proof refuses it too, though zero is what the clear wrote.
#[test]
fn an_all_zero_read_back_proves_no_stop() {
    let dir = Dir::new(0x0004, None);
    let function = Function::file_backed(&dir.0).unwrap();
    assert_eq!(
        function.set_bus_master(false).unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );
    assert_eq!(
        function.command().unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );
}

/// A command register over the scripted function in `dir` whose waits for Transactions Pending run `pause` in place of each pause, with the pause's number from 1, beside the list that keeps the command register as each pause read it, in the pauses' order.
fn paused(dir: &Dir, mut pause: impl FnMut(usize) + Send + 'static) -> (Command, Paused) {
    let command = Command::file_backed(&dir.0).unwrap();
    let seen = Paused::default();
    let (kept, path) = (Arc::clone(&seen), dir.0.clone());
    command.pause_with(move || {
        let mut kept = kept.lock().unwrap();
        kept.push(command_at(&path));
        pause(kept.len());
    });
    (command, seen)
}

/// The command register as each pause of a wait read it, in the order of the pauses.
type Paused = Arc<Mutex<Vec<Option<u16>>>>;

/// A clear waits behind its read-back until the function has no request pending. The function's Transactions Pending reads set, and one pause of the wait clears it: the third in the first row, and in the second the 99th, the last pause a wait takes. The clear returns `Ok` behind that many pauses and no further one, and the command register read bus mastering off at each of them.
///
/// The case rejects a clear that asks nothing of the bit, which takes no pause; a wait ahead of the clear, whose pauses read bus mastering on; a wait of one retry, which gives up at its second read; and a wait that pauses last and reads no more, which gives up behind its 99th pause over a bit that pause cleared.
#[test]
fn a_clear_waits_behind_its_read_back_until_no_request_is_pending() {
    for clears_at in [3, 99] {
        let dir = Dir::new(0x0406, Some(false));
        set_pending(&dir.0, true);
        let answered = dir.0.clone();
        let (command, seen) = paused(&dir, move |pause| {
            if pause == clears_at {
                set_pending(&answered, false);
            }
        });
        let cleared = command.set_bus_master(false).map_err(|e| e.kind());
        assert_eq!(cleared, Ok(()), "the bit clears at pause {clears_at}");
        assert_eq!(*seen.lock().unwrap(), vec![Some(0x0402); clears_at]);
    }
}

/// The wait ends. Over a function whose Transactions Pending never reads clear, the clear fails `TimedOut` behind 99 pauses, one between each two of its 100 reads of the bit, and the command register stays cleared. The first row's Device Status holds the bit alone; the second's reads all ones, as a failed read of the configuration space reaches its reader.
///
/// The case rejects a clear that returns `Ok` over a bit that stays set; a wait with no end, which the pause's own count fails at a pause past the bound; a clear that sets bus mastering again where its wait runs out; and, by its second row, a wait that takes a request for pending only where the whole register equals the bit, which returns `Ok` over a register of all ones.
#[test]
fn a_request_that_stays_pending_ends_the_wait_and_proves_no_stop() {
    for status in [0x0020, 0xFFFF] {
        let dir = Dir::new(0x0406, Some(false));
        set_device_status(&dir.0, status);
        let (command, seen) = paused(&dir, |_| {});
        let cleared = command.set_bus_master(false).map_err(|e| e.kind());
        let what = format!("Device Status {status:#06x}");
        assert_eq!(cleared, Err(io::ErrorKind::TimedOut), "{what}");
        assert_eq!(seen.lock().unwrap().len(), 99, "{what}");
        assert_eq!(dir.command(), 0x0402, "{what}");
    }
}

/// The control of the two cases above: over a function whose Transactions Pending reads clear, the clear returns `Ok` at its first read of the bit, with no pause. The first row's Device Status is zero; the second's holds the register's four error bits, of value 0x000F, and Transactions Pending clear.
///
/// By its second row the case rejects a wait that takes any set bit of Device Status for a request pending, which runs out over a register whose error bits stay set.
#[test]
fn a_clear_with_no_request_pending_takes_no_pause() {
    for status in [0x0000, 0x000F] {
        let dir = Dir::new(0x0406, Some(false));
        set_device_status(&dir.0, status);
        let (command, seen) = paused(&dir, |_| {});
        let cleared = command.set_bus_master(false).map_err(|e| e.kind());
        let what = format!("Device Status {status:#06x}");
        assert_eq!(cleared, Ok(()), "{what}");
        assert_eq!(*seen.lock().unwrap(), [], "{what}");
        assert_eq!(dir.command(), 0x0402, "{what}");
    }
}

/// The wait's pauses take their time. With no closure in the pause's place, a clear over a function whose Transactions Pending stays set fails `TimedOut` no sooner than 990 ms behind its start: the 99 pauses of 10 ms between its 100 reads. The bound is a lower one alone, since a host can hold the thread for longer.
///
/// The case rejects a wait whose pause is zero, which reads the bit 100 times in a row and gives up at once.
#[test]
fn a_wait_that_runs_out_takes_the_time_of_its_pauses() {
    let dir = Dir::new(0x0406, Some(false));
    set_pending(&dir.0, true);
    let command = Command::file_backed(&dir.0).unwrap();
    let began = Instant::now();
    let cleared = command.set_bus_master(false).map_err(|e| e.kind());
    let took = began.elapsed();
    assert_eq!(cleared, Err(io::ErrorKind::TimedOut));
    assert!(took >= Duration::from_millis(990), "the wait took {took:?}");
}

/// A function whose Transactions Pending cannot be read proves no stop. Each row is a `config` that shows no Device Status: one that lists no capabilities, one whose capability list loops, one whose list holds a power-management capability and no PCI Express capability, one of 64 bytes, as a `config` reads to a process the kernel shows the header alone, whose list starts past its end, one that holds the head of a PCI Express capability at 0x50 and ends at 0x58, ahead of that capability's Device Status, and one whose first entry reads all ones, as a failed read of the configuration space reaches its reader, and links to a PCI Express capability at 0x50 whose Device Status reads zero. Over each, the clear is written and reads back, and the call fails with no pause, by the kind its row names; setting bus mastering over the same `config` passes, since a set asks nothing of the bit.
///
/// The case rejects a clear that takes a function with no readable Device Status for one with nothing pending, one that takes a failed read of Device Status for a clear bit, one that asks the bit ahead of its write or of a set, and, by its last row, a wait that walks the list in a form of its own that passes over an entry of all ones: it reaches the capability behind that entry and returns `Ok`.
#[test]
fn a_function_whose_pending_transactions_cannot_be_read_proves_no_stop() {
    use io::ErrorKind::{UnexpectedEof, Unsupported};
    /// A row's name; the entries of its capability list, each at its offset as a capability's ID and the link to the next, and none for a function that lists no capabilities; the bytes of its `config`; and the kind its clear fails by.
    type Row = (
        &'static str,
        &'static [(usize, [u8; 2])],
        usize,
        io::ErrorKind,
    );
    let rows: [Row; 6] = [
        ("no capability list", &[], 256, Unsupported),
        (
            "a list that loops",
            &[(0x40, [0x01, 0x40])],
            256,
            Unsupported,
        ),
        (
            "no PCI Express capability",
            &[(0x40, [0x01, 0])],
            256,
            Unsupported,
        ),
        (
            "a `config` of 64 bytes",
            &[(0x40, [0x01, 0])],
            64,
            UnexpectedEof,
        ),
        (
            "a `config` that ends ahead of Device Status",
            &[(0x40, [0x01, 0x50]), (0x50, [0x10, 0])],
            0x58,
            UnexpectedEof,
        ),
        (
            "an entry of all ones ahead of the PCI Express capability",
            &[(0x40, [0xFF, 0x50]), (0x50, [0x10, 0])],
            256,
            Unsupported,
        ),
    ];
    let seen = rows.map(|(what, list, bytes, _)| {
        let dir = Dir::new(0x0406, None);
        let mut config = fs::read(dir.0.join("config")).unwrap();
        if let Some((first, _)) = list.first() {
            config[6] = 1 << 4;
            config[0x34] = u8::try_from(*first).unwrap();
        }
        for (at, entry) in list {
            config[*at..*at + 2].copy_from_slice(entry);
        }
        config.truncate(bytes);
        fs::write(dir.0.join("config"), config).unwrap();
        let (command, pauses) = paused(&dir, |_| {});
        let cleared = command.set_bus_master(false).map_err(|e| e.kind());
        let written = dir.command();
        let set = command.set_bus_master(true).map_err(|e| e.kind());
        let pauses = pauses.lock().unwrap().len();
        (what, cleared, written, pauses, set, dir.command())
    });
    let required = rows.map(|(what, _, _, kind)| (what, Err(kind), 0x0402, 0, Ok(()), 0x0406));
    assert_eq!(seen, required);
}

/// Rewrites the bytes of the `config` of the function in the directory `dir` by `relisted`, in the file's place: a descriptor that holds the file open reads the new bytes.
pub(crate) fn relist(dir: &Path, relisted: fn(&mut Vec<u8>)) {
    let config = dir.join("config");
    let mut bytes = fs::read(&config).unwrap();
    relisted(&mut bytes);
    fs::write(&config, bytes).unwrap();
}

/// One malformed read of a function's configuration space: what it plants, the rewrite of a `config` that [`function_files`] wrote with a capability list that advertises function-level reset, and the words the reading of the list has for it.
pub(crate) type Malformed = (&'static str, fn(&mut Vec<u8>), &'static str);

/// One rewrite of a `config` that [`function_files`] wrote with a capability list that advertises function-level reset, by what it plants.
pub(crate) type Rewrite = (&'static str, fn(&mut Vec<u8>));

/// What the reading says of a function whose list shows no PCI Express capability or does not read to its end.
const UNLISTED: &str = "the function shows no PCI Express capability: it lists none, or its capability list does not read to its end";

/// The malformed reads that a walk of the list which ends at the first PCI Express entry takes for a capability. Behind each, the bytes such a walk goes on to read would satisfy its reader: bit 28 reads set where it would read Device Capabilities, and the bit of value 0x20 reads clear where it would read Device Status. A rewrite that moves the capability plants both words at the new place, past the 256th byte where the place leads there.
///
/// The rows, in the table's order: the status word alone reads all ones; the capability stands at `0xf8`, so its Device Status would be the word at `0x102`, and at `0xfc`, so its Device Capabilities would begin at `0x100`; Device Capabilities read all ones; the capability's next pointer names `0x54`, an entry whose four bytes are then the capability's Device Capabilities, and `0x58`, an entry whose bytes run over Device Status; a vendor-specific entry at `0x40`, and an Advanced Features entry there, declares a length that runs from ahead of the capability into its registers; a second entry holds the id of PCI Express; and behind the capability the list does not read to its end, at a next pointer of all ones, at a link back to `0x40`, at an entry whose id reads all ones and at a pointer into the header.
pub(crate) const MALFORMED: [Malformed; 13] = [
    (
        "a status word of all ones",
        |config| config[0x06..0x08].fill(0xff),
        "the status word reads all ones",
    ),
    (
        "a capability at 0xf8",
        |config| {
            config[0x41] = 0xf8;
            config[0xf8..0x100].copy_from_slice(&[0x10, 0, 0, 0, 0, 0, 0, 0x10]);
            config.resize(0x104, 0);
        },
        "the PCI Express capability at 0xf8 does not hold Device Capabilities and Device Status whole below 0x100",
    ),
    (
        "a capability at 0xfc",
        |config| {
            config[0x41] = 0xfc;
            config[0xfc..0xfe].copy_from_slice(&[0x10, 0]);
            config.resize(0x108, 0);
            config[0x103] = 0x10;
        },
        "the PCI Express capability at 0xfc does not hold Device Capabilities and Device Status whole below 0x100",
    ),
    (
        "Device Capabilities of all ones",
        |config| config[0x54..0x58].fill(0xff),
        "Device Capabilities of the PCI Express capability at 0x50 read all ones",
    ),
    (
        "an entry at 0x54, over Device Capabilities",
        |config| {
            config[0x51] = 0x54;
            config[0x54..0x58].copy_from_slice(&[0x01, 0, 0, 0x10]);
        },
        "another entry of the capability list begins at 0x54, inside the registers of the PCI Express capability at 0x50",
    ),
    (
        "an entry at 0x58, over Device Status",
        |config| {
            config[0x51] = 0x58;
            config[0x58..0x5a].copy_from_slice(&[0x01, 0]);
        },
        "another entry of the capability list begins at 0x58, inside the registers of the PCI Express capability at 0x50",
    ),
    (
        "a vendor-specific entry at 0x40 that declares 32 bytes",
        |config| config[0x40..0x43].copy_from_slice(&[0x09, 0x50, 0x20]),
        "the entry at 0x40 of the capability list declares a length of 32 bytes, which reaches into the registers of the PCI Express capability at 0x50",
    ),
    (
        "an Advanced Features entry at 0x40 that declares 19 bytes",
        |config| config[0x40..0x43].copy_from_slice(&[0x13, 0x50, 0x13]),
        "the entry at 0x40 of the capability list declares a length of 19 bytes, which reaches into the registers of the PCI Express capability at 0x50",
    ),
    (
        "a second PCI Express capability",
        |config| {
            config[0x51] = 0x60;
            config[0x60..0x62].copy_from_slice(&[0x10, 0]);
        },
        "the capability list holds a second PCI Express capability at 0x60, beside the one at 0x50",
    ),
    (
        "a next pointer of all ones behind the capability",
        |config| config[0x51] = 0xff,
        UNLISTED,
    ),
    (
        "a link back behind the capability",
        |config| config[0x51] = 0x40,
        UNLISTED,
    ),
    (
        "an entry of all ones behind the capability",
        |config| {
            config[0x51] = 0x60;
            config[0x60] = 0xff;
        },
        UNLISTED,
    ),
    (
        "a pointer into the header behind the capability",
        |config| config[0x51] = 0x20,
        UNLISTED,
    ),
];

/// A scripted function whose command register reads `command` and whose `config` is the fixture's with function-level reset advertised, rewritten by `relisted`: the function of one row of [`MALFORMED`].
pub(crate) fn rewritten(command: u16, relisted: fn(&mut Vec<u8>)) -> Dir {
    let dir = Dir::new(command, Some(true));
    relist(&dir.0, relisted);
    dir
}

/// A function whose list the reading turns away keeps no reset bit at its open, over Device Capabilities that read bit 28 set where a walk that took the bad input would read them: its reset is refused `Unsupported`, and nothing is written to `reset`.
///
/// The case rejects an open that takes the bit from a word the register did not give, row by row of [`MALFORMED`]: behind a status word of all ones, past the 256th byte, from a word of all ones, from the header of another entry, under the bytes a neighbour declares its own, beside a second capability, and in a list that does not read to its end behind the capability. Such an open holds the function capable of the reset and writes the kernel's `reset` file.
#[test]
fn a_function_that_the_reading_turns_away_keeps_no_reset_bit() {
    let seen = MALFORMED.map(|(what, relisted, _)| {
        let dir = rewritten(0x0406, relisted);
        let function = Function::file_backed(&dir.0).unwrap();
        let reset = function.reset().map_err(|e| e.kind());
        (what, function.flr(), reset, dir.reset_written())
    });
    let unsupported = Err(io::ErrorKind::Unsupported);
    let required = MALFORMED.map(|(what, _, _)| (what, false, unsupported, String::new()));
    assert_eq!(seen, required);
}

/// A function whose list the reading turns away is not shown to have no request pending, over a Device Status that reads the bit clear where a walk that took the bad input would read it. Asked alone, the wait ends `Unsupported` in the words that say what was read, with no pause. Asked behind a clear of bus mastering, the clear is written and reads back, and the call ends so as well.
///
/// The case rejects a wait that says "no request pending" on a word the register did not give, row by row of [`MALFORMED`]: such a wait returns `Ok`, and the stop behind it gives the function's memory back.
#[test]
fn a_function_that_the_reading_turns_away_is_not_shown_to_have_no_request_pending() {
    let seen = MALFORMED.map(|(what, relisted, _)| {
        let dir = rewritten(0x0406, relisted);
        let (command, pauses) = paused(&dir, |_| {});
        let refusal = |asked: io::Result<()>| asked.map_err(|e| (e.kind(), e.to_string()));
        let alone = refusal(command.no_request_pending());
        let cleared = refusal(command.set_bus_master(false));
        let pauses = pauses.lock().unwrap().len();
        (what, alone, cleared, dir.command(), pauses)
    });
    let required = MALFORMED.map(|(what, _, why)| {
        let unshown = Err((io::ErrorKind::Unsupported, why.to_owned()));
        (what, unshown.clone(), unshown, 0x0402, 0)
    });
    assert_eq!(seen, required);
}

/// A function whose list the reading turns away gives a case no reading of Transactions Pending, over a Device Status that reads the bit clear where a walk that took the bad input would read it. The control: over the fixture's own list the reader gives the bit as Device Status holds it, clear and then set.
///
/// The case rejects a reader that gives "not pending" from a word the register did not give, row by row of [`MALFORMED`].
#[test]
fn a_function_that_the_reading_turns_away_gives_no_reading_of_transactions_pending() {
    let seen = MALFORMED.map(|(what, relisted, _)| {
        let dir = rewritten(0x0406, relisted);
        let function = Function::file_backed(&dir.0).unwrap();
        (what, function.request_pending())
    });
    assert_eq!(seen, MALFORMED.map(|(what, _, _)| (what, None)));
    let dir = Dir::new(0x0406, Some(true));
    let function = Function::file_backed(&dir.0).unwrap();
    assert_eq!(function.request_pending(), Some(false));
    set_pending(&dir.0, true);
    assert_eq!(function.request_pending(), Some(true));
}

/// Lists that the reading takes, each a rewrite of the fixture's `config`: the capability at `0xf4`, the last place that holds Device Capabilities and Device Status whole below `0x100`; a vendor-specific entry at `0x40` whose 18 declared bytes end where the capability's registers begin, one that declares no byte and an Advanced Features entry that declares one, each shorter than its own header; an entry at `0x5c`, the first place behind those registers; and a list that begins at the capability and links back to the entry at `0x40`.
const TAKEN: [Rewrite; 6] = [
    ("a capability at 0xf4", |config| {
        config[0x41] = 0xf4;
        config[0xf4..0xf6].copy_from_slice(&[0x10, 0]);
        config[0xfb] = 0x10;
    }),
    (
        "a vendor-specific entry at 0x40 that declares 18 bytes",
        |config| config[0x40..0x43].copy_from_slice(&[0x09, 0x50, 0x12]),
    ),
    (
        "a vendor-specific entry at 0x40 that declares no byte",
        |config| config[0x40..0x43].copy_from_slice(&[0x09, 0x50, 0]),
    ),
    (
        "an Advanced Features entry at 0x40 that declares one byte",
        |config| config[0x40..0x43].copy_from_slice(&[0x13, 0x50, 1]),
    ),
    ("an entry at 0x5c", |config| {
        config[0x51] = 0x5c;
        config[0x5c..0x5e].copy_from_slice(&[0x05, 0]);
    }),
    ("a link back to the entry at 0x40", |config| {
        config[0x34] = 0x50;
        config[0x51] = 0x40;
        config[0x41] = 0;
    }),
];

/// The control of the three cases above. Over each list of [`TAKEN`], whose other entries stand apart from the capability's registers, the three readers answer as over the fixture's own list: the open keeps the reset bit and the reset writes `reset`, the wait returns `Ok` with no pause, and the cases' reader gives the bit clear.
///
/// The case rejects a reading that turns a function away for an entry that lies apart from the registers, for a link that leads backwards, for a declared length that ends ahead of them or is shorter than its entry's own header, and for a capability at the last place that holds both.
#[test]
fn a_list_whose_other_entries_stand_apart_from_the_capability_s_registers_is_taken() {
    for (what, relisted) in TAKEN {
        let dir = rewritten(0x0406, relisted);
        let function = Function::file_backed(&dir.0).unwrap();
        assert!(function.flr(), "{what}");
        assert_eq!(function.request_pending(), Some(false), "{what}");
        function.reset().unwrap();
        assert_eq!(dir.reset_written(), "1", "{what}");
        let (command, pauses) = paused(&dir, |_| {});
        let asked = command.no_request_pending().map_err(|e| e.to_string());
        assert_eq!(asked, Ok(()), "{what}");
        assert_eq!(pauses.lock().unwrap().len(), 0, "{what}");
    }
}

/// Lists that show no PCI Express capability to any walk, one that ends at the first such entry among them, each a rewrite of the fixture's `config` ahead of the capability: the status word's capabilities bit reads clear; the first pointer reads all ones, over an entry at `0xfc` that links on to the capability; the first pointer leads into the header; the first entry's id reads all ones; its next pointer reads all ones; its next pointer links back to it; and its next pointer ends the list.
pub(crate) const UNLISTED_AHEAD: [Rewrite; 7] = [
    ("a capabilities bit that reads clear", |config| {
        config[0x06] &= !0x10
    }),
    ("a first pointer of all ones", |config| {
        config[0x34] = 0xff;
        config[0xfc..0xfe].copy_from_slice(&[0x01, 0x50]);
    }),
    ("a first pointer into the header", |config| {
        config[0x34] = 0x20
    }),
    ("a first entry of all ones", |config| config[0x40] = 0xff),
    (
        "a next pointer of all ones ahead of the capability",
        |config| config[0x41] = 0xff,
    ),
    ("a link back ahead of the capability", |config| {
        config[0x41] = 0x40
    }),
    ("a list that ends ahead of the capability", |config| {
        config[0x41] = 0
    }),
];

/// A function whose list shows no PCI Express capability ahead of that entry is turned away by each of the three readers: the open keeps no reset bit and writes nothing to `reset`, the wait ends `Unsupported` with no pause, and the cases' reader gives no reading. Each list of [`UNLISTED_AHEAD`] leaves the fixture's capability standing at `0x50`, with bit 28 of its Device Capabilities set and its Transactions Pending clear.
///
/// The case rejects a reading that follows a list past a status word that lists none, past a pointer or an id of all ones, into the header, or round a circle, and so reaches the capability behind it.
#[test]
fn a_list_that_shows_no_capability_ahead_of_it_is_turned_away_by_each_reader() {
    let seen = UNLISTED_AHEAD.map(|(what, relisted)| {
        let dir = rewritten(0x0406, relisted);
        let function = Function::file_backed(&dir.0).unwrap();
        let reset = function.reset().map_err(|e| e.kind());
        let kept = (function.flr(), reset, dir.reset_written());
        let (command, pauses) = paused(&dir, |_| {});
        let asked = command.no_request_pending().map_err(|e| e.kind());
        let pauses = pauses.lock().unwrap().len();
        (what, kept, asked, pauses, function.request_pending())
    });
    let unsupported = Err(io::ErrorKind::Unsupported);
    let required = UNLISTED_AHEAD.map(|(what, _)| {
        let kept = (false, unsupported, String::new());
        (what, kept, unsupported, 0, None)
    });
    assert_eq!(seen, required);
}

/// The wait shows nothing where the list reads otherwise behind it than ahead of it. The function's Transactions Pending reads set, and the first pause of the wait rewrites `config` and clears the word the wait polls: the list comes to lead to a capability at `0x90`, whose Transactions Pending reads set; the status word comes to read all ones; the list comes to end ahead of the capability; or the capability's reset bit comes to read set. The wait's next read finds its word clear, and the call ends `Unsupported` behind that one pause, in the words that say what the reading behind the wait read.
///
/// The case rejects a wait that finds the capability once and polls that place alone: it returns `Ok` on a word at a place the list has left, or behind a reading the function no longer gives.
#[test]
fn a_list_that_reads_otherwise_behind_the_wait_shows_nothing_of_the_word_the_wait_read() {
    type Row = (&'static str, fn(&mut Vec<u8>), &'static str);
    let rows: [Row; 4] = [
        (
            "the list leads to a capability at 0x90",
            |config| {
                config[0x41] = 0x90;
                config[0x90..0x92].copy_from_slice(&[0x10, 0]);
                config[0x9a] = 0x20;
            },
            "the capability list leads to a PCI Express capability at 0x90, where the function's shape read it at 0x50",
        ),
        (
            "the status word reads all ones",
            |config| config[0x06..0x08].fill(0xff),
            "the status word reads all ones",
        ),
        (
            "the list ends ahead of the capability",
            |config| config[0x41] = 0,
            UNLISTED,
        ),
        (
            "the reset bit reads set",
            |config| config[0x57] = 0x10,
            "the function-level-reset bit reads set",
        ),
    ];
    let seen = rows.map(|(what, relisted, _)| {
        let dir = Dir::new(0x0406, Some(false));
        set_pending(&dir.0, true);
        let moved = dir.0.clone();
        let (command, pauses) = paused(&dir, move |pause| {
            if pause == 1 {
                relist(&moved, relisted);
                set_pending(&moved, false);
            }
        });
        let asked = command.no_request_pending();
        let asked = asked.map_err(|e| (e.kind(), e.to_string()));
        (what, asked, pauses.lock().unwrap().len())
    });
    let required = rows.map(|(what, _, why)| {
        let unshown = Err((io::ErrorKind::Unsupported, why.to_owned()));
        (what, unshown, 1)
    });
    assert_eq!(seen, required);
}

/// The address of the function a [`Scratch`] host's `sys` shows.
pub(super) const BDF: &str = "0000:00:06.0";

/// The scratch host of the dataplane's cases, in a directory of the test user's own under the crate's checked scratch base. Its `sys` also shows the function at [`BDF`] as two ordinary files: a `config` whose command register holds memory decoding, bus-master enable and interrupt disable and whose capability list advertises function-level reset, and a write-only `reset`.
/// This `Scratch` stays apart from the tools crate's checked helper: that helper is a module of the tools crate's test executable, which this crate's library tests cannot take, and this type holds the dataplane cases' host, whose directory stands under this crate's own checked scratch base.
pub(super) struct Scratch {
    host: Host,
}

impl Scratch {
    /// The host under a mount table that lists a root, a `proc` and a whole `sysfs`, and behind them the lines of `mounts` in the table format of [`mountinfo`](crate::bind::fixture::mountinfo), each place taken from the host's root.
    pub(super) fn new(mounts: &str) -> Self {
        let (host, _root) = super::dataplane_tests::host();
        let function = host.pci(BDF);
        fs::create_dir_all(&function).unwrap();
        function_files(&function, 0x0406, Some(true));
        fs::create_dir_all(host.proc.join("thread-self")).unwrap();
        let table = format!(
            "/dev/nvme0n1p1 / xfs rw 0 0\nproc /proc proc rw 0 0\nsysfs /sys sysfs rw 0 0\n{mounts}"
        );
        let records = crate::bind::fixture::mountinfo(&table, "/");
        fs::write(host.proc.join("thread-self/mountinfo"), records).unwrap();
        Self { host }
    }

    /// The scratch host. A case reads it and cannot replace it: the guard's drop removes this host's root.
    pub(super) fn host(&self) -> &Host {
        &self.host
    }

    /// What `open` of the function came to: `Ok` where it gave a function, which the case drops with no act on it, or the open's refusal by its kind and its text. A case never clears or resets what an opener hands it: an opener that opened another function than the scratch host's would have a live device take the act.
    fn opened(&self, open: Opener) -> Opened {
        open(&self.host, BDF).map(drop).map_err(refusal)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.host.root);
    }
}

/// A refusal as the cases compare it: by its kind and its text.
fn refusal(refused: io::Error) -> (io::ErrorKind, String) {
    (refused.kind(), refused.to_string())
}

/// What opens the function at an address of a host for a case: the port's opener, or the planted opener of a control.
type Opener = fn(&Host, &str) -> io::Result<Function>;

/// The planted opener of the controls over a covered attribute: the port's opener with its call of [`Host::function_attributes`] removed. It opens `config` and `reset` by their unjudged paths through the opener's own [`attribute`], drops the two descriptors that would give, and builds the function through [`Function::file_backed`]. On a scratch host it ends at its first call, which refuses the ordinary `config`.
fn open_with_no_door(host: &Host, bdf: &str) -> io::Result<Function> {
    let function = host.pci(bdf);
    attribute(Access::ReadWrite, &function.join("config"))?;
    attribute(Access::Write, &function.join("reset"))?;
    Function::file_backed(&function)
}

/// The planted opener of the control over ordinary files: the port's opener with the read of each descriptor removed. It calls [`Host::function_attributes`], discards the two paths that returns, and builds the function through [`Function::file_backed`], which opens the same two files and reads neither descriptor.
fn open_with_no_descriptor_read(host: &Host, bdf: &str) -> io::Result<Function> {
    host.function_attributes(bdf)?;
    Function::file_backed(&host.pci(bdf))
}

/// What [`Scratch::opened`] reads: `Ok` for an open that gave a function, `Err` for the open's refusal.
type Opened = Result<(), (io::ErrorKind, String)>;

/// The refusal of the binder's rule for an attribute that a mount of the judged table covers.
fn covered() -> Opened {
    Err((io::ErrorKind::Other, "a mount covers the entry".to_owned()))
}

/// The refusal of the opener's own read of a descriptor that is no regular file on sysfs.
fn not_an_attribute() -> Opened {
    let text = "the descriptor is no regular file on sysfs";
    Err((io::ErrorKind::InvalidInput, text.to_owned()))
}

/// Under a mount that the host's mount table lists at the function's `config`, `open` is refused by the binder's rule of covers. The file such a mount shows takes the clear of bus mastering and gives it back on the read-back while the function keeps its enable, so an open that takes it lets a clear over the covering file read as a stop.
fn a_mount_at_config_refuses(open: Opener) {
    let scratch = Scratch::new(&format!(
        "tmpfs /sys/bus/pci/devices/{BDF}/config tmpfs rw 0 0\n"
    ));
    let opened = scratch.opened(open);
    assert!(
        opened == covered(),
        "the open under a mount at `config` came to {opened:?}"
    );
}

/// Under a mount that the host's mount table lists at the function's `reset`, `open` is refused by the same rule. The file such a mount shows takes the write that counts as the function-level reset, and the function is not reset.
fn a_mount_at_reset_refuses(open: Opener) {
    let scratch = Scratch::new(&format!(
        "tmpfs /sys/bus/pci/devices/{BDF}/reset tmpfs rw 0 0\n"
    ));
    let opened = scratch.opened(open);
    assert!(
        opened == covered(),
        "the open under a mount at `reset` came to {opened:?}"
    );
}

/// Under a mount table that shows no cover, `open` refuses the scratch host's function by its read of the descriptor: the rule of covers passes both paths, and what stands at them is two ordinary files.
fn ordinary_files_are_refused_at_the_descriptor(open: Opener) {
    let scratch = Scratch::new("");
    let opened = scratch.opened(open);
    assert!(
        opened == not_an_attribute(),
        "the open of ordinary files under a table that shows no cover came to {opened:?}"
    );
}

/// The port's opener refuses a `config` that a mount covers.
#[test]
fn a_mount_at_config_is_refused_by_the_rule_of_covers() {
    a_mount_at_config_refuses(Function::open);
}

/// The port's opener refuses a `reset` that a mount covers.
#[test]
fn a_mount_at_reset_is_refused_by_the_rule_of_covers() {
    a_mount_at_reset_refuses(Function::open);
}

/// The opener of the command register judges the function's `config` and no other entry. Under a mount that the host's mount table lists at the function's `reset`, which refuses the port's opener by the rule of covers, it gets behind that rule and is refused by its own read of the descriptor alone: the scratch host's `config` is an ordinary file. Under a mount at `config` the rule of covers refuses it as it refuses the port's opener, and [`Host::function_config`] names that one path where nothing covers it.
///
/// The case rejects an opener of the command register that asks the port's whole judgment: a `reset` that a mount covers would then refuse a clear that needs `config` alone.
#[test]
fn the_command_register_s_opener_judges_config_and_not_reset() {
    let opened = |entry: &str| {
        let scratch = Scratch::new(&format!(
            "tmpfs /sys/bus/pci/devices/{BDF}/{entry} tmpfs rw 0 0\n"
        ));
        (Command::open(&scratch.host, BDF).map(drop)).map_err(refusal)
    };
    assert_eq!(opened("reset"), not_an_attribute(), "a mount at `reset`");
    assert_eq!(opened("config"), covered(), "a mount at `config`");
    let scratch = Scratch::new("");
    let judged = scratch.host.function_config(BDF).map_err(refusal);
    assert_eq!(judged, Ok(scratch.host.pci(BDF).join("config")));
}

/// A function that has no `reset` entry still takes the clear of its bus mastering through its command register, which reads the clear back, while the port's file-backed opener refuses it for the entry it lacks.
///
/// The case rejects a command register that opens or reads the function's `reset`.
#[test]
fn a_function_with_no_reset_entry_takes_the_clear_through_its_command_register() {
    let dir = Dir::new(0x0406, Some(true));
    fs::remove_file(dir.0.join("reset")).unwrap();
    let whole = Function::file_backed(&dir.0).map(drop);
    assert_eq!(whole.map_err(|e| e.kind()), Err(io::ErrorKind::NotFound));
    let command = Command::file_backed(&dir.0).unwrap();
    command.set_bus_master(false).unwrap();
    assert_eq!(dir.command(), 0x0402);
    assert_eq!(command.command().unwrap(), 0x0402);
}

/// The rule of covers answers only under a mount table it read and checked, so the port's opener refuses a function on a host whose table cannot be read, and on one whose table is malformed, each with the table's own error. The opener asks ahead of either open: the host shows no file at the function's two places, and the refusal is the table's all the same.
#[test]
fn an_unreadable_or_a_malformed_mount_table_is_refused() {
    for (table, said) in [
        (None, "the mount table is unreadable"),
        (
            Some("a record with no separator\n"),
            "the mount table is malformed",
        ),
    ] {
        let scratch = Scratch::new("");
        let records = scratch.host.proc.join("thread-self/mountinfo");
        match table {
            Some(text) => fs::write(records, text).unwrap(),
            None => fs::remove_file(records).unwrap(),
        }
        fs::remove_dir_all(scratch.host.pci(BDF)).unwrap();
        let said = match table {
            Some(_) => said.to_owned(),
            None => format!(
                "{said}: {}: {}",
                scratch.host.proc.join("thread-self/mountinfo").display(),
                io::Error::from_raw_os_error(libc::ENOENT)
            ),
        };
        let opened = scratch.opened(Function::open);
        assert_eq!(opened, Err((io::ErrorKind::Other, said)));
    }
}

/// The port's opener refuses ordinary files at the function's two places where the mount table shows nothing over them, and it reads a descriptor ahead of the file behind it: over a `config` of no bytes, whose read would end short, the refusal is the descriptor's still. It reads the `config` descriptor itself: on a host that shows no `reset`, where an opener that left `config` unread would end at the absent `reset`, the refusal is the descriptor's again. One function opens and reads both descriptors, and it refuses the scratch `config` and the scratch `reset` alike, each opened as the opener opens it.
#[test]
fn ordinary_files_are_refused_by_the_descriptor_s_read() {
    ordinary_files_are_refused_at_the_descriptor(Function::open);
    let scratch = Scratch::new("");
    let function = scratch.host.pci(BDF);
    fs::write(function.join("config"), "").unwrap();
    let empty = scratch.opened(Function::open);
    assert_eq!(empty, not_an_attribute(), "a `config` of no bytes");
    let config = attribute(Access::ReadWrite, &function.join("config"));
    let reset = attribute(Access::Write, &function.join("reset"));
    for (name, opened) in [("config", config), ("reset", reset)] {
        let refused = opened.map(drop).map_err(refusal);
        assert_eq!(refused, not_an_attribute(), "an ordinary file at `{name}`");
    }
    fs::remove_file(function.join("reset")).unwrap();
    let alone = scratch.opened(Function::open);
    assert_eq!(alone, not_an_attribute(), "a `config` with no `reset`");
}

/// [`Host::function_attributes`] names the function's `config` and then its `reset`, in the order the port's opener takes them, where the mount table shows no cover.
#[test]
fn the_judged_paths_are_the_function_s_config_and_then_its_reset() {
    let scratch = Scratch::new("");
    let function = scratch.host.pci(BDF);
    let judged = scratch.host.function_attributes(BDF).map_err(refusal);
    let named = (function.join("config"), function.join("reset"));
    assert_eq!(judged, Ok(named));
}

/// Both judged paths are built from the address, so the port's opener refuses an address of another form than a canonical PCI address: `0000:00:06.0/physfn` would name the genuine attributes of another function, which both judgments pass. The refusal comes ahead of the mount table's read: on a host whose table cannot be read it is the address's own.
#[test]
fn an_address_that_names_a_path_is_refused_ahead_of_the_mount_table() {
    let scratch = Scratch::new("");
    fs::remove_file(scratch.host.proc.join("thread-self/mountinfo")).unwrap();
    let opened = Function::open(&scratch.host, "0000:00:06.0/physfn");
    let said = r#"function address "0000:00:06.0/physfn" is not a canonical PCI address"#;
    assert_eq!(
        opened.map(drop).map_err(refusal),
        Err((io::ErrorKind::InvalidInput, said.to_owned()))
    );
}

/// The function that refuses an ordinary file admits a real attribute of either kind. Opened for reading, the `config` of a PCI function that the host's own `sys` shows, a binary attribute, and its `vendor`, an attribute as `reset` is, are each a regular file on sysfs, and the admitted `config` is open without blocking, by the flags the kernel reports for its descriptor. The function's directory, on sysfs and no regular file, is refused. A host whose `sys` lists no PCI function gives the case nothing to read, and the case gives no verdict there; a listing that fails for another reason fails the case.
#[test]
fn a_real_function_s_attributes_are_admitted_and_its_directory_is_refused() {
    let system = Host::system();
    let shown = match fs::read_dir(system.sys.join("bus/pci/devices")) {
        Ok(mut listed) => listed.next().transpose().expect("a listed PCI function"),
        Err(absent) if absent.kind() == io::ErrorKind::NotFound => None,
        Err(error) => panic!("the host's PCI functions cannot be listed: {error}"),
    };
    let Some(function) = shown else {
        return crate::bind::fixture::not_run("the host's `sys` shows no PCI function");
    };
    let read = |path: PathBuf| attribute(Access::Read, &path).map_err(refusal);
    let function = function.path();
    let config = read(function.join("config")).expect("its `config` is admitted");
    let info = format!("thread-self/fdinfo/{}", config.as_raw_fd());
    let info = fs::read_to_string(system.proc.join(info)).unwrap();
    let flags = info.lines().find_map(|line| line.strip_prefix("flags:"));
    let flags = i32::from_str_radix(flags.unwrap().trim(), 8).unwrap();
    assert_ne!(flags & libc::O_NONBLOCK, 0, "its `config` can block");
    let vendor = read(function.join("vendor")).map(drop);
    assert_eq!(vendor, Ok(()), "its `vendor`");
    let directory = read(function).map(drop);
    assert_eq!(directory, not_an_attribute(), "the function's directory");
}

/// The control of the case over a mount at `config`. The planted opener that makes no call of [`Host::function_attributes`] meets the scratch host's ordinary `config` and refuses it at the descriptor, so the case reads another refusal than the rule's and fails.
#[test]
#[should_panic(expected = "the open under a mount at `config` came to Err((InvalidInput")]
fn negative_control_an_opener_that_asks_no_door_fails_the_case_of_a_mount_at_config() {
    a_mount_at_config_refuses(open_with_no_door);
}

/// The control of the case over a mount at `reset`, by the same planted opener: it refuses at the descriptor of the ordinary `config`, and the case fails.
#[test]
#[should_panic(expected = "the open under a mount at `reset` came to Err((InvalidInput")]
fn negative_control_an_opener_that_asks_no_door_fails_the_case_of_a_mount_at_reset() {
    a_mount_at_reset_refuses(open_with_no_door);
}

/// The control of the case over ordinary files. The planted opener that reads no descriptor takes the two files once the rule of covers has passed their paths, so the case reads an open function and fails.
#[test]
#[should_panic(
    expected = "the open of ordinary files under a table that shows no cover came to Ok(())"
)]
fn negative_control_an_opener_that_reads_no_descriptor_takes_ordinary_files() {
    ordinary_files_are_refused_at_the_descriptor(open_with_no_descriptor_read);
}
