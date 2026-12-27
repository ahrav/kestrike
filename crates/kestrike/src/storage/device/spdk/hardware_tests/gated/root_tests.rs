use std::io;
use std::path::Path;
use std::sync::Arc;

use super::super::super::cell::inputs::Base;
use super::super::super::cell::owner::FORM;
use super::super::super::cell::state;
use super::super::super::cell::tools::{hex, sha256_of};
use super::super::authority::based;
use super::super::instants::line;
use super::super::replace::ROOT_BYTES;
use super::super::zone_tests::numbered;
use super::{Area, Kept, Nodes, Raw, backed, direct, zeroed};
use crate::bind::authority_tests::Setup;

const NODE: &str = "/dev/nvme1n1";
const SERIAL: &str = "vol0123456789abcdef0";

fn area_of(nodes: &Nodes, serial: &str) -> Result<(Area, Vec<u8>), String> {
    nodes.area((Path::new(NODE), serial), true, 60)
}

#[test]
fn a_root_area_is_read_and_written_through_one_opened_disk_of_the_stated_serial() {
    let setup = Setup::new();
    let (sys, node) = (
        setup.state.with_extension("sys"),
        setup.state.with_extension("disk"),
    );
    let bytes: Vec<u8> = (0..2 * ROOT_BYTES).map(|at| (at % 251) as u8).collect();
    std::fs::write(&node, &bytes).unwrap();
    let nodes = numbered(&sys, SERIAL, &node);
    let raw = |rdev, block| {
        let node = node.clone();
        let open = move |_: &Path, write: bool| -> io::Result<Raw> {
            let raw = direct(&node, write)?;
            Ok(Raw { rdev, block, ..raw })
        };
        Nodes {
            open: Arc::new(open),
            ..nodes.clone()
        }
    };
    let own = libc::makedev(259, 7);
    let twin = sys.join("dev/block/259:8/device");
    std::fs::create_dir_all(&twin).unwrap();
    std::fs::write(twin.join("serial"), format!("{SERIAL}\n")).unwrap();
    for (what, nodes, serial) in [
        ("a regular file", raw(own, false), SERIAL),
        ("another number", raw(libc::makedev(259, 8), true), SERIAL),
        ("another serial", nodes.clone(), "vol0fedcba9876543210"),
    ] {
        let refused = area_of(&nodes, serial).map(drop).expect_err(what);
        assert!(
            refused.contains("is no block device of"),
            "{what}: {refused}"
        );
    }

    let (area, read) = area_of(&nodes, SERIAL).unwrap();
    assert!(read == bytes[..ROOT_BYTES], "the first bytes of the disk");
    let away = node.with_extension("away");
    std::fs::rename(&node, &away).unwrap();
    std::fs::write(&node, &bytes).unwrap();
    area.overwritten(&[0; ROOT_BYTES]).unwrap();
    assert!(
        std::fs::read(&node).unwrap() == bytes,
        "the disk that took the name behind the read"
    );
    let written = std::fs::read(&away).unwrap();
    assert!(written[..ROOT_BYTES].iter().all(|byte| *byte == 0));
    assert!(
        written[ROOT_BYTES..] == bytes[ROOT_BYTES..],
        "bytes behind the area"
    );
}

#[test]
fn an_area_is_zeroed_beside_its_record_alone_and_written_back_where_the_record_goes() {
    let setup = Setup::new();
    let (sys, node) = (
        setup.state.with_extension("sys"),
        setup.state.with_extension("disk"),
    );
    let whole = [0x5a; ROOT_BYTES];
    std::fs::write(&node, whole).unwrap();
    let nodes = numbered(&sys, SERIAL, &node);
    let (area, _) = area_of(&nodes, SERIAL).unwrap();
    let blank = || std::fs::read(&node).unwrap().iter().all(|byte| *byte == 0);
    let held = || std::fs::read(&node).unwrap() == whole;

    assert!(zeroed(&area, &whole, &|| Err("gone".to_owned())).is_err());
    assert!(held(), "no write ahead of a record that stands");
    let seen = std::cell::Cell::new(false);
    let goes = || match blank() {
        true => {
            seen.set(true);
            Err("gone".to_owned())
        }
        false => Ok(()),
    };
    let why = zeroed(&area, &whole, &goes).expect_err("the record went behind the write");
    assert!(
        seen.get() && held() && why.contains("written back"),
        "{why}"
    );

    let base = Base {
        run: "run".to_owned(),
        cycle: 3,
        ..based(setup.state.clone())
    };
    let kept = |bytes: &[u8]| Kept {
        form: FORM,
        run: base.run.clone(),
        cycle: base.cycle,
        ordinal: 1,
        serial: SERIAL.to_owned(),
        sha256: sha256_of(bytes),
        area: hex(bytes),
    };
    let own = kept(&whole);
    let stands = || backed(&setup.state, &base, (&own, &whole));
    assert!(stands().is_err(), "no record");
    let publish = |kept: &Kept| state::publish(&setup.state, "cell-root.1", line(kept).as_bytes());
    publish(&kept(&[0x5b; ROOT_BYTES])).unwrap();
    assert!(stands().is_err(), "a record of other bytes");
    publish(&own).unwrap();
    assert_eq!(zeroed(&area, &whole, &stands), Ok(()));
    assert!(blank());
}
