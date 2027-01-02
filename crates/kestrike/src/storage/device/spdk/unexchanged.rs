//! A controller held, behind the open of its device file, to the instance its record's bind bound.
//!
//! A claim of a recorded address reads the host's instance mark there once, under the address lock, and a proof then opens the function's device file by the address. The lock pins no function, so another one can stand at the address by that open. [`Bound`] names the recorded function, and [`Unexchanged`], which [`Bound::on`] makes, is the controller a proof walks in its place.
//!
//! - BEHIND-THE-OPEN: [`Unexchanged`] hands on the opened registers only where the host shows the bound mark at the address behind the open. Every other reading, a function with no mark among them, is `Unopened::Exchanged`, so a proof that walks the wrapper reads no register and writes none of a function that took the address ahead of the open.

use std::io;

use super::quiet::Controller;
use crate::bind::{Host, InstanceMark};
use crate::native::Unopened;

#[derive(Clone, Copy)]
pub(crate) struct Bound<'a> {
    pub(crate) host: &'a Host,
    pub(crate) bdf: &'a str,
    pub(crate) mark: InstanceMark,
}

impl<'a> Bound<'a> {
    pub(crate) fn on<F>(self, function: impl FnOnce(&'a str) -> F) -> Unexchanged<'a, F> {
        Unexchanged {
            function: function(self.bdf),
            bound: self,
        }
    }
}

pub(crate) struct Unexchanged<'a, F> {
    function: F,
    pub(super) bound: Bound<'a>,
}

impl<F: Controller> Controller for Unexchanged<'_, F> {
    type Config = F::Config;
    type Registers = F::Registers;

    fn config(&self) -> io::Result<F::Config> {
        self.function.config()
    }

    fn registers(&self) -> Result<F::Registers, Unopened> {
        let opened = self.function.registers()?;
        let Bound { host, bdf, mark } = self.bound;
        match host.instance_mark(bdf) == Some(mark) {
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
