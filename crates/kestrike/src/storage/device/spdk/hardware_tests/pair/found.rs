//! What the bound function shows ahead of an attach: its power state, its reset methods, its command register and,
//! where the function decodes memory, the controller's CC and CSTS registers.
//!
//! - READS-NO-COMMAND: every read is of the function's sysfs directory. The registers are read through a read-only
//!   shared mapping of `resource0`, the function's first memory region, which sends the controller no command and
//!   opens the function through neither the library nor VFIO. A caller reads ahead of the environment's
//!   initialization, so both resets of an open, the kernel's at the VFIO open and the library's own, stand behind
//!   this read, and the words are what the last user of the controller left.
//! - LEAVES-THE-POWER-STATE: the configuration space and the registers are read only where sysfs shows the function
//!   in D0, so no read here wakes a function or changes its power state. The registers are mapped only where the
//!   command register's memory space bit is set as well. A function in another power state, or one that decodes
//!   no memory, answers no register read: the line then says why the bits are unread.

use std::io::Read;
use std::path::Path;

use crate::bind::Host;
use crate::native::first_region::{self, Refused};

/// The controller configuration register's offset in the NVMe register map.
const CC: usize = 0x14;
/// The controller status register's offset.
const CSTS: usize = 0x1c;

/// The command register's offset in the configuration space.
const COMMAND: usize = 4;
/// The command register's memory space enable bit.
const MEMORY_SPACE: u16 = 1 << 1;
/// The longest attribute text the read takes.
const ATTRIBUTE: u64 = 64;

/// What sysfs shows of a function ahead of an attach. An attribute that does not read is `None`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Found {
    pub(super) power_state: Option<String>,
    pub(super) reset_method: Option<String>,
    pub(super) command: Option<u16>,
    /// The CC and CSTS words, or why they are unread.
    pub(super) bits: Result<(u32, u32), String>,
}

impl Found {
    /// Reads `function`, the sysfs directory of a PCI function (READS-NO-COMMAND, LEAVES-THE-POWER-STATE).
    pub(super) fn read(function: &Path) -> Self {
        let attribute = |name: &str| Host::read_within(&function.join(name), ATTRIBUTE);
        let power_state = attribute("power_state");
        let awake = power_state.as_deref() == Some("D0");
        let command = awake.then(|| command(&function.join("config"))).flatten();
        let bits = match (power_state.as_deref(), command) {
            (None, _) => Err("the function shows no power state".to_owned()),
            (Some(state), _) if !awake => Err(format!(
                "the function stands in {}, not in D0",
                joined(state)
            )),
            (_, None) => Err("the configuration space does not read".to_owned()),
            // A function that does not answer reads as all ones, which is no command register: its set bits
            // say nothing of what the function decodes.
            (_, Some(u16::MAX)) => Err("the configuration space reads all ones".to_owned()),
            (_, Some(command)) if command & MEMORY_SPACE == 0 => {
                Err("the function decodes no memory".to_owned())
            }
            (Some(_), Some(_)) => registers(&function.join("resource0")),
        };
        Self {
            power_state,
            reset_method: attribute("reset_method"),
            command,
            bits,
        }
    }

    /// Whether the registers read with CC.EN set, under the mask `en`; `None` where they are unread.
    pub(super) fn enabled(&self, en: u32) -> Option<bool> {
        self.bits.as_ref().ok().map(|(cc, _)| cc & en != 0)
    }

    /// The `found` line's fields behind its name: the power state, the reset methods joined by commas, the command
    /// register, then the two words with their enable and ready bits under the masks `(en, rdy)`, or the reason
    /// the bits are unread.
    pub(super) fn fields(&self, (en, rdy): (u32, u32)) -> String {
        let text = |value: &Option<String>| match value.as_deref() {
            None => "-".to_owned(),
            Some("") => "none".to_owned(),
            Some(value) => joined(value),
        };
        let command = self
            .command
            .map_or("-".to_owned(), |command| format!("{command:#06x}"));
        let bits = match &self.bits {
            Ok((cc, csts)) => format!(
                "cc {cc:#010x} csts {csts:#010x} en {} rdy {}",
                u8::from(cc & en != 0),
                u8::from(csts & rdy != 0)
            ),
            Err(why) => format!("bits unread: {why}"),
        };
        format!(
            "power-state {} reset-method {} command {command} {bits}",
            text(&self.power_state),
            text(&self.reset_method)
        )
    }
}

/// An attribute's words joined by commas, so a value of several words or lines stays one field of one line.
fn joined(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(",")
}

/// The command register of the configuration space file at `config`.
fn command(config: &Path) -> Option<u16> {
    let mut head = [0; COMMAND + 2];
    Host::regular(config).ok()?.read_exact(&mut head).ok()?;
    Some(u16::from_le_bytes([head[COMMAND], head[COMMAND + 1]]))
}

/// The CC and CSTS words of the memory region file at `resource`, each read once.
///
/// # Errors
///
/// The reason in words: a file that does not open as a regular file, one shorter than the register map through
/// CSTS, one that does not map, or words that read all ones, which a function that does not answer gives.
fn registers(resource: &Path) -> Result<(u32, u32), String> {
    // Reading either register changes nothing in the controller.
    let [cc, csts] = first_region::read(resource, [CC, CSTS]).map_err(|refused| match refused {
        Refused::Short { holds, needs } => format!(
            "resource0 holds {holds} bytes, fewer than the {needs} of the registers through CSTS"
        ),
        refused => format!("resource0 {refused}"),
    })?;
    if cc == u32::MAX || csts == u32::MAX {
        return Err(format!(
            "the registers read all ones (cc {cc:#010x} csts {csts:#010x})"
        ));
    }
    Ok((cc, csts))
}
