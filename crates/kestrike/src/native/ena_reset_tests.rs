use std::cell::{Cell, RefCell};
use std::io;

use super::{DEV_RESET, DeviceRegisters, QUEUE_ADDRESSES, RESET_IN_PROGRESS, Register};

const VERSION: u32 = 0x0000_000a;
const CONTROLLER: u32 = 0x0100_0001;
const CAPS: u32 = 0x0000_3002;
const READY: u32 = 0x1;

pub(crate) struct Card {
    queues: Cell<bool>,
    resetting: Cell<bool>,
    pub(crate) answers: Cell<bool>,
    pub(crate) written: RefCell<Vec<u32>>,
}

impl Card {
    pub(crate) fn serving() -> Self {
        Self {
            queues: Cell::new(true),
            resetting: Cell::new(false),
            answers: Cell::new(true),
            written: RefCell::default(),
        }
    }

    pub(crate) fn writes(&self) -> bool {
        self.queues.get()
    }
}

impl DeviceRegisters for Card {
    fn read(&self, register: Register) -> io::Result<u32> {
        Ok(match register {
            Register::Version => VERSION,
            Register::ControllerVersion => CONTROLLER,
            Register::Caps => CAPS,
            Register::DevSts if self.resetting.get() => READY | RESET_IN_PROGRESS,
            Register::DevSts => READY,
            address if QUEUE_ADDRESSES.contains(&address) && self.queues.get() => 0x7f40_1000,
            _ => 0,
        })
    }

    fn control(&self, value: u32) -> io::Result<()> {
        self.written.borrow_mut().push(value);
        if !self.answers.get() {
            return Ok(());
        }
        match value {
            DEV_RESET => self.resetting.set(true),
            _ => {
                if self.resetting.replace(false) {
                    self.queues.set(false);
                }
            }
        }
        Ok(())
    }
}

impl DeviceRegisters for std::rc::Rc<Card> {
    fn read(&self, register: Register) -> io::Result<u32> {
        (**self).read(register)
    }

    fn control(&self, value: u32) -> io::Result<()> {
        (**self).control(value)
    }
}
