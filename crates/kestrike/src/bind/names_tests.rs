//! The check of the host's names files (`names.rs`), on the binder's
//! double: the fixture's ENI is bound or released alone over the fake
//! kernel, which notes every `ip` process, every command line and every
//! driver write, and a case plants its names files under the fixture's
//! root, where the host's `/etc/iproute2` stands.
//!
//! `ip` compares a word with every name of the word's names file before it
//! reads the word as a number. A host whose file gives another value the
//! name `4` therefore writes that value for a recorded `proto 4`, and a host
//! whose table names file gives a table the name `all` lists that one table
//! for `table all`. A bind that names a network interface, and a release of
//! a record that holds one, refuse such a host ahead of the first `ip`
//! process and of any driver write.

use std::fs;

use super::binder::mappings_path;
use super::binder_tests::{bind_eni, new_binder};
use super::fixture::{FakeKernel, FakeMetadata, Fixture};

/// The ENI's routes at a capture, listed by its name.
const ROUTES: &str = "ip -4 -o route show table all dev ens6";
/// The ENI's prefix route and a route under protocol 4 and scope 253, each
/// listed as a number, as a capture records them.
const RECORDED: &str = "10.0.1.0/24 proto kernel scope link src 10.0.1.5 metric 1003 \n\
                        10.9.0.0/16 proto 4 scope 253 \n";

/// The names files of a host, each by its place under the fixture's root
/// and its text, and the first line of the refusal of that host.
type Bent = (&'static [(&'static str, &'static str)], &'static str);

/// A host whose names files give the spellings `4` and `253` to protocol
/// 101 and to scope 51.
const NUMBERS: Bent = (
    &[
        ("etc/iproute2/rt_protos", "# local\n101\t4\n"),
        ("etc/iproute2/rt_scopes", "51\t253\n"),
    ],
    "Eni(Names(NamesRefusal { file: \"/etc/iproute2/rt_protos\", line: 2, \
     row: \"a name that spells a number\" }))",
);
/// A host whose table names file names table 7 as `0`.
const TABLE_0: Bent = (
    &[("etc/iproute2/rt_tables", "7\t0\n")],
    "Eni(Names(NamesRefusal { file: \"/etc/iproute2/rt_tables\", line: 1, \
     row: \"a name that spells a number\" }))",
);
/// A host whose table names file names table 7 as `all`.
const TABLE_ALL: Bent = (
    &[("etc/iproute2/rt_tables", "7\tall\n")],
    "Eni(Names(NamesRefusal { file: \"/etc/iproute2/rt_tables\", line: 1, \
     row: \"a table named all\" }))",
);

/// What the fake kernel noted: its command lines, its `ip` processes and
/// whether it saw no driver write.
fn noted(kernel: &FakeKernel) -> (Vec<String>, usize, bool) {
    let untouched = kernel.writes.borrow().is_empty();
    (
        kernel.runs.borrow().clone(),
        kernel.processes.borrow().len(),
        untouched,
    )
}

/// A release hands the tool each word of a recorded route. On a host whose
/// names files give a handed spelling to another value it runs no command:
/// the first assertion fails where the release replays the record, since
/// the fake kernel then holds `ip route replace 10.9.0.0/16 proto 4 scope
/// 253 dev if6` among its command lines. The record stays byte for byte.
#[test]
fn a_release_on_a_host_whose_names_bend_a_handed_word_runs_no_command_and_keeps_its_record() {
    for (files, refusal) in [NUMBERS, TABLE_0, TABLE_ALL] {
        let fixture = Fixture::new(4096);
        let binder = new_binder(&fixture);
        (binder.kernel.outputs.borrow_mut()).insert(ROUTES.into(), Some(RECORDED.into()));
        bind_eni(&binder, None, &FakeMetadata::new())
            .expect("premise: the bind on a host with no names file");
        let record = mappings_path(&fixture.state_dir());
        let written = fs::read(&record).expect("premise: the bind wrote its record");
        for (file, text) in files {
            fixture.file(file, text);
        }
        binder.kernel.runs.borrow_mut().clear();
        binder.kernel.processes.borrow_mut().clear();
        binder.kernel.writes.borrow_mut().clear();
        let answer = binder.release(&[]).map_err(|error| error.to_string());
        assert_eq!(
            noted(&binder.kernel),
            (Vec::new(), 0, true),
            "(the command lines, the ip processes, no driver write) of a release beside {files:?}"
        );
        assert_eq!(answer, Err(refusal.to_owned()));
        assert_eq!(fs::read(&record).ok(), Some(written), "{files:?}");
    }
}

/// A bind lists the ENI's routes with `table all`. On such a host it starts
/// no `ip` process: the first assertion fails where the bind makes its
/// listing, since the fake kernel then holds `ip -4 -o route show table all
/// dev ens6` among its command lines. It writes no driver file and leaves
/// no record.
#[test]
fn a_bind_on_a_host_whose_names_bend_a_handed_word_starts_no_ip_process_and_leaves_no_record() {
    for (files, refusal) in [TABLE_0, TABLE_ALL, NUMBERS] {
        let fixture = Fixture::new(4096);
        for (file, text) in files {
            fixture.file(file, text);
        }
        let binder = new_binder(&fixture);
        let answer = bind_eni(&binder, None, &FakeMetadata::new())
            .map(drop)
            .map_err(|error| error.to_string());
        assert_eq!(
            noted(&binder.kernel),
            (Vec::new(), 0, true),
            "(the command lines, the ip processes, no driver write) of a bind beside {files:?}"
        );
        assert_eq!(answer, Err(refusal.to_owned()));
        assert!(!mappings_path(&fixture.state_dir()).exists(), "{files:?}");
    }
}
