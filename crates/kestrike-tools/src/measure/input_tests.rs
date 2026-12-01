use super::{supported, target};

#[test]
fn the_target_is_64_bit_linux_on_x86_64_or_aarch64() {
    assert!(target("linux", "x86_64", 64) && target("linux", "aarch64", 64));
    for (os, arch, bits) in [
        ("linux", "x86_64", 32),
        ("linux", "aarch64", 32),
        ("linux", "riscv64", 64),
        ("macos", "aarch64", 64),
    ] {
        assert!(!target(os, arch, bits), "{os} {arch} {bits}");
    }
    assert_eq!(
        supported(std::env::consts::OS, std::env::consts::ARCH),
        target(std::env::consts::OS, std::env::consts::ARCH, usize::BITS)
    );
}

/// These cases hold where a pointer has 64 bits: `supported` is true for Linux on aarch64, and
/// `u64::MAX / 2` fits a `usize`.
#[cfg(target_pointer_width = "64")]
mod on_64_bit_pointers {
    use std::path::Path;

    use super::super::{open_on, reserved};

    #[test]
    fn the_open_refuses_another_target_before_it_opens_the_path() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        for (os, arch) in [("macos", "aarch64"), ("linux", "riscv64")] {
            let refused = open_on(&path, os, arch).expect_err("another target is refused");
            assert_eq!(refused.kind(), std::io::ErrorKind::Unsupported);
        }
        assert!(open_on(&path, "linux", "aarch64").is_ok());
        let absent = path.with_file_name("no-such-file");
        let refused = open_on(&absent, "macos", "aarch64").expect_err("refused");
        assert_eq!(refused.kind(), std::io::ErrorKind::Unsupported);
        let opened = open_on(&absent, "linux", "aarch64").expect_err("no such file");
        assert_eq!(opened.kind(), std::io::ErrorKind::NotFound);
    }

    /// A length of `u64::MAX / 2` asks for `isize::MAX + 1` bytes. `Vec::try_reserve_exact` fails
    /// that request in its capacity check, ahead of the allocator, and `reserved` returns the
    /// failure as `ErrorKind::OutOfMemory`.
    #[test]
    fn a_reservation_above_the_largest_capacity_of_a_vector_reads_as_out_of_memory() {
        let refused = reserved(u64::MAX / 2)
            .expect("the length fits a usize")
            .expect_err("the reservation is refused");
        assert_eq!(refused.kind(), std::io::ErrorKind::OutOfMemory);
        let small = reserved(10).expect("fits").expect("reserved");
        assert!(small.capacity() >= 11 && small.is_empty());
    }
}
