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
//! It prints the function's shape, its command register ahead of the first open, and for each of two opens the command register and the low word of the controller's capabilities, its configuration and its status behind the open, then the command register behind the close. It stops behind the first two lines, ahead of the first open, where the function's shape reads function-level reset or cannot be read, as the proof stops at its step 2. A stop at any line leaves every descriptor closed with the process and nothing written by the case.

use super::super::quiet::{Controller, OnHost, QUEUE_ENTRIES, Registers};
use crate::bind::{Host, SysfsKernel};
use crate::native::{BUS_MASTER, MEMORY};

/// The function's shape reads no function-level reset, which the proof judges ahead of any open, and a shape that cannot be read fails the case there. Behind each of two opens of the device file the function's memory decoding reads set beside bus mastering clear, as the proof's step 4 asks, and the controller's three registers read valid, with a queue size in the capabilities' low word, as the proof's step 5 asks. Behind each close bus mastering reads clear. The second open, behind the close of every descriptor of the first, is not refused: the group is free again for the driver's own open in the same process.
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
    let flr = config.flr();
    eprintln!("shape: function-level reset {flr:?}");
    eprintln!("ahead of the first open: command {:x?}", config.command());
    let flr = flr.expect("the function's shape, ahead of the first open");
    assert!(!flr, "the function-level-reset bit reads set");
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
        let behind_close = config.command();
        eprintln!("behind the close: command {behind_close:x?}");
        closed.unwrap();
        assert_eq!(
            command.unwrap() & (MEMORY | BUS_MASTER),
            MEMORY,
            "memory decoding set and bus mastering clear behind {open}"
        );
        let capabilities = capabilities.unwrap();
        assert_ne!(
            capabilities,
            u32::MAX,
            "the capabilities' low word behind {open}"
        );
        assert_ne!(
            capabilities & QUEUE_ENTRIES,
            0,
            "the queue size of the capabilities' low word behind {open}"
        );
        assert_ne!(
            configuration.unwrap(),
            u32::MAX,
            "the configuration behind {open}"
        );
        assert_ne!(status.unwrap(), u32::MAX, "the status behind {open}");
        assert_eq!(
            behind_close.unwrap() & BUS_MASTER,
            0,
            "bus mastering behind the close of {open}"
        );
    }
    config.close().unwrap();
}
