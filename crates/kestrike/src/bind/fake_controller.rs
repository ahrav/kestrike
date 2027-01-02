//! The volume's controller that a host under a test's root shows the binder: the words of its first memory region, the bytes of its configuration space and its power control, in memory, kept by the host's root and the function's address, with a script for what the controller does at a write and with the kernel driver's removal and start played behind the driver link the host shows.
//!
//! A host under a test's root has no first memory region to read a controller's registers through, so a case reads and writes this controller in the region's place ([`Scripted::on`]), through the trait by which the binder reaches a function (`Function` in `stop_shown.rs`). The controller answers as one on a host would:
//!
//! - It takes a written configuration, reads its shutdown complete behind a request for a normal shutdown, and reads a status of 0 behind a configuration with the enable bit clear, unless its [`Script`] says otherwise. It keeps the two addresses of its admin queue as they were written, also across such a reset.
//! - A controller that is enabled reads ready at once, or, where [`State::comes_up_in`] says so, only behind that many reads of its region: until then it reads enabled and not ready. A write that clears the enable bit of a controller that reads enabled and not ready is counted in [`State::undefined`]: the specification defines no such clear. A controller under [`Script::ShutdownDropsReady`] reads enabled and not ready behind a shutdown as well.
//! - Where the function has left `nvme` since the controller last answered, the driver's removal is played first, as `nvme_dev_disable` makes it: the driver reads the status; of a controller that reads ready, with no fatal status, it asks a normal shutdown and keeps the enable bit set, and a controller that reads not ready it writes nothing; then it turns bus mastering off and frees. [`State::frees`] holds the configuration and the status that stood at each such free, so a case can read what the two registers were as the memory went back.
//! - Where the function has come onto `nvme` since, the driver's start is played: it writes its own two addresses of the admin queue and the queue's sizes, and the controller reads enabled and ready.
//! - A function asleep, whose power-management control word reads another state than D0, decodes no memory: each word of its region reads all ones and a write is lost. A write of `on` to its power control wakes one that [`State::wakes`], and the wake resets the controller.
//!
//! The controller is a script and no device. What it reads behind a write shows nothing of what a controller on a host does behind that write, and no case over it shows a controller off.
//!
//! With nothing planted the controller reads as its driver would have left it: running on `nvme`, shut down with its enable bit set on no driver, and disabled by an owner's stop on `vfio-pci`. The state lives in this process: another process on the same root starts from the unplanted controller.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use super::Host;
use super::stop_shown::Function;

/// The offsets of the controller's registers in its first memory region (NVM Express Base Specification, Controller Properties).
pub(super) const CAP: usize = 0x00;
pub(super) const CC: usize = 0x14;
pub(super) const CSTS: usize = 0x1c;
pub(super) const AQA: usize = 0x24;
pub(super) const ASQ: usize = 0x28;
pub(super) const ACQ: usize = 0x30;

/// A running controller's configuration: enabled, with its queue entry sizes set.
pub(super) const RUNNING: u32 = 0x0046_0001;
/// A running controller's status: ready.
pub(super) const READY: u32 = 0x0000_0001;
/// The configuration an owner's stop leaves: the enable bit clear beside the fields its start set.
pub(super) const OWNER_STOPPED: u32 = 0x0046_0000;
/// The request for a normal shutdown in a configuration, and the shutdown status complete in a status.
pub(super) const SHUTDOWN_NORMAL: u32 = 0b01 << 14;
pub(super) const SHUTDOWN_COMPLETE: u32 = 0b10 << 2;
/// The controller's fatal status.
pub(super) const FATAL: u32 = 0x0000_0002;
/// The low word of the capabilities: a timeout of 30 units of 500 ms in its bits 31 to 24.
pub(super) const CAPABILITIES: u32 = 0x1e00_03ff;
/// The two addresses of the admin queue and the queue's sizes that a start of the kernel's driver writes.
pub(super) const DRIVER_ASQ: u64 = 0x0000_0001_0a5c_1000;
pub(super) const DRIVER_ACQ: u64 = 0x0000_0001_0a5c_2000;
pub(super) const DRIVER_AQA: u32 = 0x001f_001f;
/// The command register's memory space and bus master bits.
pub(super) const MEMORY: u16 = 1 << 1;
pub(super) const BUS_MASTER: u16 = 1 << 2;
/// The offset of the power-management capability in the scripted configuration space.
pub(super) const POWER: usize = 0x40;
const ENABLE: u32 = 1;
const SHUTDOWN_NOTIFICATION: u32 = 0b11 << 14;
const SHUTDOWN_STATUS: u32 = 0b11 << 2;
const KERNEL_DRIVER: &str = "nvme";

/// What the controller does at a write of its registers and at its driver's removal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Script {
    /// Takes each written value, completes a shutdown it is asked for and reads a status of 0 where the enable bit is written clear.
    Obeys,
    /// As [`Self::Obeys`], but its shutdown status never reads complete.
    ShutdownStalls,
    /// As [`Self::Obeys`], and it drops ready as its shutdown completes: behind the request it reads enabled, not ready, with the shutdown complete.
    ShutdownDropsReady,
    /// As [`Self::Obeys`], but ready stays set behind a configuration with the enable bit clear.
    ReadyStays,
    /// Keeps every register whatever is written.
    Deaf,
    /// As [`Self::Obeys`], and started anew by the kernel's driver ahead of that driver's removal, as a reset of the function makes the driver do.
    Restarted,
}

/// The controller's registers, its configuration space, its script and what was done to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct State {
    pub(super) configuration: u32,
    pub(super) status: u32,
    /// The admin queue's sizes and its two addresses.
    pub(super) sizes: u32,
    pub(super) submission: u64,
    pub(super) completion: u64,
    /// The command register of the configuration space.
    pub(super) command: u16,
    /// The power-management control word: its low two bits are the power state, 0 for D0 and 3 for D3hot. `None` for a function with no power-management capability.
    pub(super) power: Option<u16>,
    /// Whether a write of `on` to the power control wakes a function that sleeps.
    pub(super) wakes: bool,
    /// Whether the function goes to sleep when it comes onto another driver than `nvme`, as `vfio-pci` lets a function do that nobody has open.
    pub(super) idles: bool,
    /// The requests the block device counts in flight, reads and writes.
    pub(super) in_flight: (u64, u64),
    /// How many reads of the region a controller that was enabled takes to read ready: until then it reads enabled and not ready. 0 for one that reads ready at once.
    pub(super) comes_up_in: u32,
    /// The reads still to come ahead of ready, behind an enable.
    coming_up: u32,
    /// How often the enable bit was written clear while the controller read enabled and not ready, which the specification does not define.
    pub(super) undefined: usize,
    pub(super) script: Script,
    /// Each word written to the region, in order: its offset, the word, and the driver the function stood on at the write.
    pub(super) writes: Vec<(usize, u32, Option<String>)>,
    /// How often the region was read.
    pub(super) reads: usize,
    /// How often `on` was written to the power control.
    pub(super) woken: usize,
    /// The count of region reads at which the thread that reads ends, as a binder killed at that read does: `Some(0)` ends it at its first read.
    pub(super) dies_at: Option<usize>,
    /// The configuration and the status that stood as the kernel's driver freed its memory, ahead of that driver's own writes, one pair for each removal played.
    pub(super) frees: Vec<(u32, u32)>,
    /// The driver the function stood on when the controller last answered.
    on: Option<String>,
}

impl State {
    /// The controller as the driver `on` would have left it: running on `nvme`, shut down with its enable bit set on no driver, and disabled by an owner's stop on any other driver.
    pub(super) fn left_by(on: Option<&str>) -> Self {
        let (configuration, status, command) = match on {
            Some(KERNEL_DRIVER) => (RUNNING, READY, MEMORY | BUS_MASTER),
            None => (RUNNING | SHUTDOWN_NORMAL, READY | SHUTDOWN_COMPLETE, MEMORY),
            Some(_) => (OWNER_STOPPED, 0, MEMORY),
        };
        Self {
            configuration,
            status,
            sizes: DRIVER_AQA,
            submission: DRIVER_ASQ,
            completion: DRIVER_ACQ,
            command,
            power: Some(0),
            wakes: true,
            idles: false,
            in_flight: (0, 0),
            comes_up_in: 0,
            coming_up: 0,
            undefined: 0,
            script: Script::Obeys,
            writes: Vec::new(),
            reads: 0,
            woken: 0,
            dies_at: None,
            frees: Vec::new(),
            on: on.map(str::to_owned),
        }
    }

    /// Whether the function decodes its memory region: awake, with the command register's memory space bit set.
    fn decodes(&self) -> bool {
        self.power.is_none_or(|word| word & 0b11 == 0) && self.command & MEMORY != 0
    }

    /// The registers a start of the kernel's driver leaves.
    fn started(&mut self) {
        (self.sizes, self.submission, self.completion) = (DRIVER_AQA, DRIVER_ASQ, DRIVER_ACQ);
        (self.configuration, self.status) = (RUNNING, READY);
        self.command |= MEMORY | BUS_MASTER;
        self.power = self.power.map(|word| word & !0b11);
    }

    /// Plays what the kernel's driver did where the function left it or came onto it since the last answer.
    fn follow(&mut self, now: Option<String>) {
        let was = self.on.as_deref() == Some(KERNEL_DRIVER);
        let is = now.as_deref() == Some(KERNEL_DRIVER);
        if was && !is {
            if self.script == Script::Restarted {
                self.started();
            }
            self.frees.push((self.configuration, self.status));
            if self.status & READY != 0 && self.status & FATAL == 0 {
                self.configuration =
                    (self.configuration & !SHUTDOWN_NOTIFICATION) | SHUTDOWN_NORMAL;
                self.status = (self.status & !SHUTDOWN_STATUS) | SHUTDOWN_COMPLETE;
            }
            self.command &= !BUS_MASTER;
        }
        if !was && is {
            self.started();
        }
        if now != self.on && now.is_some() && !is && self.idles {
            self.power = self.power.map(|word| word | 0b11);
        }
        self.on = now;
    }

    /// Takes the word `word` written at `offset` of the region.
    fn take(&mut self, offset: usize, word: u32) {
        self.writes.push((offset, word, self.on.clone()));
        if self.script == Script::Deaf || !self.decodes() {
            return;
        }
        let low = |whole: u64| (whole & !0xffff_ffff) | u64::from(word);
        let high = |whole: u64| (whole & 0xffff_ffff) | (u64::from(word) << 32);
        match offset {
            CC => {
                let enabled = self.configuration & ENABLE != 0;
                if enabled && word & ENABLE == 0 && self.status & READY == 0 {
                    self.undefined += 1;
                }
                if !enabled && word & ENABLE != 0 {
                    // An enable brings the controller up: ready follows at once, or behind the reads its state names.
                    self.coming_up = self.comes_up_in;
                    self.status = if self.coming_up == 0 { READY } else { 0 };
                }
                self.configuration = word;
                let asked = word & SHUTDOWN_NOTIFICATION == SHUTDOWN_NORMAL;
                if asked && self.script != Script::ShutdownStalls {
                    self.status = (self.status & !SHUTDOWN_STATUS) | SHUTDOWN_COMPLETE;
                    if self.script == Script::ShutdownDropsReady {
                        self.status &= !READY;
                    }
                }
                // A configuration with the enable bit clear resets the controller, and the reset clears its status.
                if word & ENABLE == 0 && self.script != Script::ReadyStays {
                    (self.status, self.coming_up) = (0, 0);
                }
            }
            AQA => self.sizes = word,
            ASQ => self.submission = low(self.submission),
            0x2c => self.submission = high(self.submission),
            ACQ => self.completion = low(self.completion),
            0x34 => self.completion = high(self.completion),
            _ => {}
        }
    }

    /// The word at `offset` of the region.
    fn word(&self, offset: usize) -> u32 {
        if !self.decodes() {
            return u32::MAX;
        }
        match offset {
            CAP => CAPABILITIES,
            CC => self.configuration,
            CSTS => self.status,
            AQA => self.sizes,
            ASQ => self.submission as u32,
            0x2c => (self.submission >> 32) as u32,
            ACQ => self.completion as u32,
            0x34 => (self.completion >> 32) as u32,
            _ => 0,
        }
    }

    /// The first 0x48 bytes of the configuration space: the command register, the status register's capabilities bit, the pointer to the power-management capability and that capability with its control word.
    fn space(&self) -> [u8; 0x48] {
        let mut space = [0; 0x48];
        space[4..6].copy_from_slice(&self.command.to_le_bytes());
        if let Some(word) = self.power {
            space[6] = 1 << 4;
            space[0x34] = POWER as u8;
            space[POWER] = 0x01;
            space[POWER + 4..POWER + 6].copy_from_slice(&word.to_le_bytes());
        }
        space
    }
}

static CONTROLLERS: Mutex<Option<HashMap<(PathBuf, String), State>>> = Mutex::new(None);

/// Changes the controller at `bdf` of `host` by `change`, behind what its driver did since its last answer.
pub(super) fn change(host: &Host, bdf: &str, change: impl FnOnce(&mut State)) {
    Scripted::of(host, bdf).with(change);
}

/// The controller at `bdf` of `host` as it stands.
pub(super) fn state(host: &Host, bdf: &str) -> State {
    Scripted::of(host, bdf).with(|state| state.clone())
}

/// The scripted controller at one address of a host under a test's root.
pub(super) struct Scripted {
    /// The host's root and the function's address, by which the controller's state is kept.
    key: (PathBuf, String),
    /// The function's sysfs directory, whose `driver` link tells the driver the function stands on.
    function: PathBuf,
}

impl Scripted {
    /// The controller at `bdf`, or `None` on the system's own root and where the function's directory holds a `resource0`: there the function's own files are what a reader takes.
    pub(super) fn on(host: &Host, bdf: &str) -> Option<Self> {
        let scripted = Self::of(host, bdf);
        let files = host.root == Path::new("/") || scripted.function.join("resource0").exists();
        (!files).then_some(scripted)
    }

    fn of(host: &Host, bdf: &str) -> Self {
        Self {
            key: (host.root.clone(), bdf.to_owned()),
            function: host.pci(bdf),
        }
    }

    /// Runs `act` over the controller, behind what its driver did since its last answer.
    fn with<T>(&self, act: impl FnOnce(&mut State) -> T) -> T {
        let link = std::fs::read_link(self.function.join("driver")).ok();
        let on = link.and_then(|driver| Some(driver.file_name()?.to_str()?.to_owned()));
        let mut controllers = CONTROLLERS.lock().unwrap_or_else(|held| held.into_inner());
        let controllers = controllers.get_or_insert_with(HashMap::new);
        let state = controllers
            .entry(self.key.clone())
            .or_insert_with(|| State::left_by(on.as_deref()));
        state.follow(on);
        act(state)
    }
}

impl Function for Scripted {
    fn words<const N: usize>(&self, offsets: [usize; N]) -> Result<[u32; N], String> {
        Ok(self.with(|state| {
            let dies = state.dies_at == Some(state.reads);
            assert!(!dies, "the reader ends at its read of the registers");
            state.reads += 1;
            if state.coming_up > 0 && state.decodes() {
                state.coming_up -= 1;
                if state.coming_up == 0 && state.configuration & ENABLE != 0 {
                    state.status |= READY;
                }
            }
            offsets.map(|offset| state.word(offset))
        }))
    }

    fn write_words(&self, words: &[(usize, u32)]) -> Result<(), String> {
        self.with(|state| {
            for (offset, word) in words {
                state.take(*offset, *word);
            }
        });
        Ok(())
    }

    fn space<const N: usize>(&self, offset: usize) -> Result<[u8; N], String> {
        self.with(|state| {
            let space = state.space();
            let bytes = space.get(offset..offset + N);
            let bytes = bytes
                .ok_or_else(|| format!("the configuration space ends ahead of {offset:#x}"))?;
            Ok(std::array::from_fn(|at| bytes[at]))
        })
    }

    fn keep_awake(&self) -> Result<(), String> {
        self.with(|state| {
            state.woken += 1;
            let asleep = state.power.is_some_and(|word| word & 0b11 != 0);
            if asleep && state.wakes {
                state.power = state.power.map(|word| word & !0b11);
                // The wake from D3hot resets the function: its controller reads disabled, with nothing written.
                (state.configuration, state.status) = (0, 0);
                (state.sizes, state.submission, state.completion) = (0, 0, 0);
            }
        });
        Ok(())
    }

    fn in_flight(&self) -> Result<(u64, u64), String> {
        Ok(self.with(|state| state.in_flight))
    }
}
