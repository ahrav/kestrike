//! What a start under a stop mark of the running boot holds of the function its record names: the record to the driver's identity table, and the controller, behind the open of its device file, to the instance the record's bind bound.
//!
//! A claim of a recorded address reads the host's instance mark there once, under the address lock, and a proof then opens the function's `config` and its device file by the address. The lock pins no function, so another one can stand at the address by either open. [`Bound`] names the recorded function, and [`Unexchanged`], which [`Bound::on`] makes, is the controller a proof walks in its place.
//!
//! - BEHIND-THE-OPEN: [`Unexchanged`] hands on the opened registers only where the host shows the bound mark at the address behind the open of the device file, so a proof that walks the wrapper reads and writes the registers that the device file opens only behind that look. Every other reading, a mark that cannot be read among them, is `Unopened::Exchanged`. An open that fails ends by its own error, with no look.
//! - CONFIG-UNHELD: the wrapper opens `config` by the address with no look, so the configuration space that a proof reads ahead of the device file's open can be another function's. A proof writes nothing there. A function that takes the address ahead of those reads ends the proof at the first step that fails, which is the look only where the steps ahead of it passed.
//! - LISTED: [`listed`] holds a record to the identity table by the driver's `recorded_identity`, and its error says the refused part in the words that the measuring cell's start and the owner's start both end by.

use std::io;

use super::checks::{IdentityPart, recorded_identity};
use super::quiet::Controller;
use crate::bind::{Host, InstanceMark, NvmeBinding, format_pci};
use crate::native::Unopened;

/// `listed` holds `entry` to the driver's identity table.
///
/// # Errors
///
/// The part that `recorded_identity` refuses, in words: no row for the entry's kind and PCI pair, or a serial that breaks its row's rule.
pub(crate) fn listed(entry: &NvmeBinding) -> Result<(), String> {
    let Err(part) = recorded_identity(entry) else {
        return Ok(());
    };
    Err(match part {
        IdentityPart::Row => format!(
            "the mapped device entry: the driver's identity table holds no row for its kind and its PCI pair {}",
            format_pci(entry.pci)
        ),
        IdentityPart::SerialRule => {
            "the mapped device entry: its serial breaks the rule of its row of the driver's identity table".to_owned()
        }
        other => format!("the mapped device entry: {other}"),
    })
}

#[derive(Clone, Copy)]
pub(crate) struct Bound<'a> {
    host: &'a Host,
    bdf: &'a str,
    mark: InstanceMark,
}

impl<'a> Bound<'a> {
    /// The function at `bdf` on `host` whose instance the record's bind bound as `mark`.
    pub(crate) fn to(host: &'a Host, bdf: &'a str, mark: InstanceMark) -> Self {
        Self { host, bdf, mark }
    }

    pub(crate) fn on<F>(self, function: impl FnOnce(&'a str) -> F) -> Unexchanged<'a, F> {
        Unexchanged {
            function: function(self.bdf),
            bound: self,
        }
    }
}

pub(crate) struct Unexchanged<'a, F> {
    function: F,
    bound: Bound<'a>,
}

impl<'a, F> Unexchanged<'a, F> {
    /// The address and the instance mark that the wrapper holds its function to.
    pub(crate) fn bound(&self) -> (&'a str, InstanceMark) {
        (self.bound.bdf, self.bound.mark)
    }
}

impl<F: Controller> Controller for Unexchanged<'_, F> {
    type Config = F::Config;
    type Registers = F::Registers;

    fn config(&self) -> io::Result<F::Config> {
        self.function.config()
    }

    fn registers(&self) -> Result<F::Registers, Unopened> {
        let opened = self.function.registers()?;
        let (bdf, mark) = self.bound();
        match self.bound.host.instance_mark(bdf) == Some(mark) {
            true => Ok(opened),
            false => Err(Unopened::Exchanged),
        }
    }
}

/// A controller that a caller lends is that controller, so [`Bound::on`] takes one by reference.
impl<C: Controller> Controller for &C {
    type Config = C::Config;
    type Registers = C::Registers;

    fn config(&self) -> io::Result<C::Config> {
        (**self).config()
    }

    fn registers(&self) -> Result<C::Registers, Unopened> {
        (**self).registers()
    }
}
