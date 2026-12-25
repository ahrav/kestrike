//! The proof's route to a controller against the running kernel, on a host of the kind with no IOMMU: what the kernel's acts at the open of the function's device file leave of the function and of its controller, and that the group opens again behind the route's close, in one process.
//!
//! The case writes nothing: no register of the controller and no byte of the function's configuration space. What changes under it is the kernel's doing at each open and each close of the device file.
//!
//! The function is a spare controller of the kind that no owner holds: no mount and no holder of its namespace, its kernel driver unbound and the function on `vfio-pci`, which is the operator's bind. Run the case as root, alone in its process, with the function reserved for it:
//!
//! ```text
//! KESTRIKE_QUIET_FUNCTION=<the function's PCI address> \
//!     cargo test -p kestrike --lib storage::device::spdk::hardware_tests::quiet_route -- --ignored --nocapture
//! ```
//!
//! It prints the function's shape, its command register ahead of the first open, and for each of two opens the command register and the low word of the controller's capabilities, its configuration and its status behind the open, then the command register behind the close. A stop at any line leaves every descriptor closed with the process and nothing written by the case.

use super::super::quiet::{Config, Controller, OnHost, Registers};
use crate::bind::{Host, SysfsKernel};
use crate::native::BUS_MASTER;

/// Behind each of two opens of the device file the function's bus mastering reads clear and the controller's three registers read valid, and the second open, behind the close of every descriptor of the first, is not refused: the group is free again for the driver's own open in the same process.
#[test]
#[ignore = "needs a cell: root and a spare controller of the kind on vfio-pci with no IOMMU behind it and no holder, named by KESTRIKE_QUIET_FUNCTION of the module documentation"]
fn the_route_reads_a_controller_no_owner_holds_and_opens_again_behind_its_close() {
    let bdf = std::env::var("KESTRIKE_QUIET_FUNCTION")
        .expect("set KESTRIKE_QUIET_FUNCTION; see the module docs");
    let (host, kernel) = (Host::system(), SysfsKernel);
    let controller = OnHost {
        host: &host,
        kernel: &kernel,
        bdf: &bdf,
    };
    let config = controller.config().unwrap();
    eprintln!("shape: function-level reset {:?}", config.flr());
    eprintln!("ahead of the first open: command {:x?}", config.command());
    for open in ["the first open", "the open behind the close"] {
        let registers = (controller.registers())
            .unwrap_or_else(|unopened| panic!("{open} of the device file: {unopened}"));
        let command = config.command();
        let capabilities = registers.capabilities();
        let configuration = registers.configuration();
        let status = registers.status();
        eprintln!(
            "behind {open}: command {command:x?}, capabilities' low word {capabilities:x?}, configuration {configuration:x?}, status {status:x?}"
        );
        let closed = registers.close();
        eprintln!("behind the close: command {:x?}", config.command());
        closed.unwrap();
        assert_eq!(
            command.unwrap() & BUS_MASTER,
            0,
            "bus mastering behind {open}"
        );
        assert_ne!(
            capabilities.unwrap(),
            u32::MAX,
            "the capabilities' low word behind {open}"
        );
        assert_ne!(
            configuration.unwrap(),
            u32::MAX,
            "the configuration behind {open}"
        );
        assert_ne!(status.unwrap(), u32::MAX, "the status behind {open}");
    }
    config.close().unwrap();
}
