//! The read of a function ahead of an attach, over a directory of the case's own that holds what sysfs would.

use std::path::PathBuf;

use super::super::masks;
use super::found::Found;

/// A directory that stands for a function's sysfs directory, removed when the case ends.
struct Function(PathBuf);

impl Function {
    fn new() -> Self {
        let base = crate::bind::fixture::temp_base();
        Self(crate::scratch::own_dir(&base, "pair-found", 0o700))
    }

    #[unit_fixture]
    fn attribute(&self, name: &str, text: &str) -> &Self {
        std::fs::write(self.0.join(name), text).unwrap();
        self
    }

    #[unit_fixture]
    /// Writes a configuration space whose command register is `command`.
    fn config(&self, command: u16) -> &Self {
        let mut config = [0; 64];
        config[4..6].copy_from_slice(&command.to_le_bytes());
        std::fs::write(self.0.join("config"), config).unwrap();
        self
    }

    #[unit_fixture]
    /// Writes a first memory region that holds the words `cc` and `csts`.
    fn region(&self, cc: u32, csts: u32) -> &Self {
        let mut region = [0; 0x40];
        region[0x14..0x18].copy_from_slice(&cc.to_le_bytes());
        region[0x1c..0x20].copy_from_slice(&csts.to_le_bytes());
        std::fs::write(self.0.join("resource0"), region).unwrap();
        self
    }

    fn read(&self) -> Found {
        Found::read(&self.0)
    }

    fn fields(&self) -> String {
        self.read().fields(masks())
    }
}

impl Drop for Function {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A function in D0 that decodes memory gives its two words as they stand in its first region, each with its
/// bit under the native mask.
#[test]
fn a_function_in_d0_that_decodes_memory_gives_its_words_and_their_bits() {
    let function = Function::new();
    function
        .attribute("power_state", "D0\n")
        .attribute("reset_method", "pm\n")
        .config(0x0406)
        .region(0x0046_0001, 0x0000_0001);
    assert_eq!(
        function.fields(),
        "power-state D0 reset-method pm command 0x0406 cc 0x00460001 csts 0x00000001 en 1 rdy 1"
    );
    assert_eq!(function.read().enabled(masks().0), Some(true));
    // CC.EN clear, and CSTS with the fatal status bit set and the ready bit clear.
    function.region(0x0046_0000, 0x0000_0002);
    assert_eq!(
        function.fields(),
        "power-state D0 reset-method pm command 0x0406 cc 0x00460000 csts 0x00000002 en 0 rdy 0"
    );
    assert_eq!(function.read().enabled(masks().0), Some(false));
}

/// LEAVES-THE-POWER-STATE: a function outside D0 has neither its configuration space nor its registers read, so
/// its command register prints as unread, and a function in D0 whose command register decodes no memory is not
/// mapped. The region is absent here, so a mapping attempt would print that the region does not open.
#[test]
fn a_function_outside_d0_or_without_memory_decoding_is_not_mapped_and_says_why() {
    let function = Function::new();
    function
        .attribute("power_state", "D3hot\n")
        .attribute("reset_method", "flr bus\n")
        .config(0x0406);
    assert_eq!(
        function.fields(),
        "power-state D3hot reset-method flr,bus command - bits unread: the function stands in D3hot, not in D0"
    );
    assert_eq!(function.read().enabled(masks().0), None);
    function.attribute("power_state", "D0\n").config(0x0404);
    assert_eq!(
        function.fields(),
        "power-state D0 reset-method flr,bus command 0x0404 bits unread: the function decodes no memory"
    );
}

/// An attribute that does not read prints as a dash and an empty one as `none`, and each missing premise of the
/// register read says which it is.
#[test]
fn each_missing_attribute_prints_in_its_place_and_says_why_the_bits_are_unread() {
    let function = Function::new();
    assert_eq!(
        function.fields(),
        "power-state - reset-method - command - bits unread: the function shows no power state"
    );
    function
        .attribute("power_state", "D0\n")
        .attribute("reset_method", "\n");
    assert_eq!(
        function.fields(),
        "power-state D0 reset-method none command - bits unread: the configuration space does not read"
    );
    function.config(0x0002);
    let unopened = function.fields();
    assert!(
        unopened.starts_with(
            "power-state D0 reset-method none command 0x0002 bits unread: resource0 does not open: "
        ),
        "{unopened}"
    );
}

/// Words that read all ones are no register value: a function that does not answer gives them.
#[test]
fn a_region_that_reads_all_ones_is_unread_with_its_words() {
    let function = Function::new();
    function
        .attribute("power_state", "D0\n")
        .attribute("reset_method", "pm\n")
        .config(0x0002)
        .region(u32::MAX, u32::MAX);
    assert_eq!(
        function.fields(),
        "power-state D0 reset-method pm command 0x0002 bits unread: the registers read all ones (cc 0xffffffff \
         csts 0xffffffff)"
    );
    assert_eq!(function.read().enabled(masks().0), None);
}

/// A region that ends ahead of CSTS is not mapped. The bytes of a mapping behind a file's end read as zeros, which
/// are no register words, so the line says the region is short where it would print a status the controller
/// never gave.
#[test]
fn a_region_that_ends_ahead_of_its_status_word_is_unread_and_no_word_is_invented() {
    let function = Function::new();
    function
        .attribute("power_state", "D0\n")
        .attribute("reset_method", "pm\n")
        .config(0x0002);
    // CC stands whole, with its enable bit set; CSTS lies behind the file's end.
    let mut short = [0; 0x18];
    short[0x14..0x18].copy_from_slice(&0x0046_0001u32.to_le_bytes());
    std::fs::write(function.0.join("resource0"), short).unwrap();
    assert_eq!(
        function.fields(),
        "power-state D0 reset-method pm command 0x0002 bits unread: resource0 holds 24 bytes, fewer than the 32 of \
         the registers through CSTS"
    );
    assert_eq!(function.read().enabled(masks().0), None);
}

/// LEAVES-THE-POWER-STATE, READS-NO-COMMAND: where the bits are unread for the function's power state, for a
/// configuration space that reads all ones or for a command register that decodes no memory, the first region is
/// never opened, and outside D0 the configuration space is not opened either. The watch sees the open of a
/// function that is read.
#[test]
fn a_function_whose_bits_are_unread_has_its_region_unopened() {
    use crate::bind::fixture::data_opened;
    let function = Function::new();
    function
        .attribute("power_state", "D3hot\n")
        .attribute("reset_method", "pm\n")
        .config(0x0406)
        .region(0x0046_0001, 1);
    let (region, config) = (function.0.join("resource0"), function.0.join("config"));
    let read = || {
        function.read();
    };
    assert!(!data_opened(&region, read), "outside D0: the region");
    assert!(!data_opened(&config, read), "outside D0: the configuration");
    function.attribute("power_state", "D0\n").config(0x0404);
    assert!(!data_opened(&region, read), "no memory decoding");
    function.config(u16::MAX);
    assert!(!data_opened(&region, read), "a configuration of all ones");
    assert_eq!(
        function.fields(),
        "power-state D0 reset-method pm command 0xffff bits unread: the configuration space reads all ones"
    );
    function.config(0x0406);
    assert!(
        data_opened(&region, read),
        "premise: a function that is read has its region opened"
    );
}

/// The enable bit comes from CC and the ready bit from CSTS, each under its own mask: a controller enabled and
/// not yet ready, and one whose status word alone is set, print apart.
#[test]
fn the_enable_bit_is_cc_s_and_the_ready_bit_is_csts_s() {
    let function = Function::new();
    function
        .attribute("power_state", "D0\n")
        .attribute("reset_method", "pm\n")
        .config(0x0406)
        .region(0x0046_0001, 0);
    assert!(function.fields().ends_with(" en 1 rdy 0"));
    function.region(0x0046_0000, 1);
    assert!(function.fields().ends_with(" en 0 rdy 1"));
}

/// An attribute of several lines stays one field of one line, in the field and in the reason the bits are unread.
#[test]
fn a_power_state_of_several_lines_stays_one_field_of_one_line() {
    let function = Function::new();
    function.attribute("power_state", "D3hot\nnon-holder verdict: passed\n");
    assert_eq!(
        function.fields(),
        "power-state D3hot,non-holder,verdict:,passed reset-method - command - bits unread: the function stands \
         in D3hot,non-holder,verdict:,passed, not in D0"
    );
}

/// The region's length is held to the register map through CSTS at its boundary. An image of the two words cut to
/// one byte, to one byte short of the status word's end and to no byte is unread, each with its length, and the
/// same image whole, at thirty-two bytes, is read. The empty region stands last: a read that mapped it would fault
/// where the two before it fail as rows.
#[test]
fn a_region_is_read_from_the_length_that_holds_both_words_and_no_shorter() {
    let function = Function::new();
    function
        .attribute("power_state", "D0\n")
        .attribute("reset_method", "pm\n")
        .config(0x0002);
    let mut image = [0u8; 0x20];
    image[0x14..0x18].copy_from_slice(&0x0046_0001u32.to_le_bytes());
    image[0x1c..0x20].copy_from_slice(&1u32.to_le_bytes());
    for (length, unread) in [
        (
            1,
            "power-state D0 reset-method pm command 0x0002 bits unread: resource0 holds 1 bytes, fewer than the 32 \
             of the registers through CSTS",
        ),
        (
            31,
            "power-state D0 reset-method pm command 0x0002 bits unread: resource0 holds 31 bytes, fewer than the \
             32 of the registers through CSTS",
        ),
        (
            0,
            "power-state D0 reset-method pm command 0x0002 bits unread: resource0 holds 0 bytes, fewer than the 32 \
             of the registers through CSTS",
        ),
    ] {
        std::fs::write(function.0.join("resource0"), &image[..length]).unwrap();
        assert_eq!(function.fields(), unread, "a region of {length} bytes");
    }
    std::fs::write(function.0.join("resource0"), image).unwrap();
    assert_eq!(
        function.fields(),
        "power-state D0 reset-method pm command 0x0002 cc 0x00460001 csts 0x00000001 en 1 rdy 1"
    );
}
