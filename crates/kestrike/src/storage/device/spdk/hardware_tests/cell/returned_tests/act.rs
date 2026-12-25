super::super::binding::head_form! {
use std::collections::VecDeque;
use std::rc::Rc;

use super::*;
use super::super::owner::{Storages, open};
use super::super::owner_tests::shape;
use super::super::replace::{Store, admitted_now, changed, observed_by, succeeded_by};
use super::super::replace_tests::act::{
    Medium, REACHES as DISKS, Reached, Served, handed_back, mapped, served, unopened_or,
};
use super::super::sim::Sim;
use crate::bind::authority_tests::Setup;
use crate::failover::records::Reach as Stored;
use crate::storage::test_platform::TestPlatform;

type Lock = crate::bind::OwnerLock;

const STORE: Store<'static, Lock> = Store {
    held: &super::super::binding::shard_held,
    superseded: &super::super::binding::superseded,
};

struct Changed {
    setup: Setup,
    base: Base,
    a: Served,
    b: Served,
    former: (u64, u32),
    earlier: Scratch,
    stepped: Scratch,
}

fn copied(from: &Path, to: &Path) {
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        std::fs::copy(entry.path(), to.join(entry.file_name())).unwrap();
    }
}

fn launched(base: &Base) -> Base {
    let held = std::fs::File::open(&base.state).unwrap();
    Base {
        launch: Some(super::super::commands::launch_of(&held).unwrap()),
        ..base.clone()
    }
}

fn changed_on(reached: &Reached) -> Changed {
    let mut setup = Setup::new();
    mapped(&mut setup, reached, reached.a);
    let a = served(&mut setup, reached.reach);
    let base = base(&setup.state);
    publish(&setup.state, IDENTITY, &identity(&base, reached.a.0, NODE));
    started(&setup.state, &launched(&base), 1, &a.open, Some(Ended::Clean));
    handed_back(&setup);
    let earlier = Scratch::new();
    copied(&setup.state.join(crate::soak::STORE_DIR), earlier.path());
    let (cut, successor) = (Cell::new(None), device(&base, reached.b.0));
    let given = (&base, Event::Replace);
    let named = |volume: &str| Some(volume.to_owned());
    let (former, ordinal) = match reached.reach {
        Stored::Instance => {
            let volumes = (named(reached.a.1), named(reached.b.1));
            let taken = succeeded_by(Ok(successor.clone()), given, volumes, &setup.lock, &cut, &STORE);
            assert_eq!((taken, cut.take()), (Ok(successor), None));
            let admitted = admitted_now().expect("the successor is admitted");
            mapped(&mut setup, reached, (reached.b.0, reached.a.1));
            let (blank, opened) = unopened_or(&mut setup, reached.reach, Medium::Blank);
            assert_eq!((opened, blank.reason_code.as_str()), (false, "BlankDevice"));
            started(&setup.state, &launched(&base), 2, &blank, Some(Ended::Failed));
            handed_back(&setup);
            let stepped = observed_by(&base, &setup.lock, &admitted, (BOOT, Some(9)), &STORE);
            assert_eq!(stepped, Ok(()));
            ((1, 2), 3)
        }
        _ => {
            let volumes = (named(reached.b.1), None);
            let taken = succeeded_by(Ok(successor.clone()), given, volumes, &setup.lock, &cut, &STORE);
            assert_eq!((taken, cut.take()), (Ok(successor), None));
            ((1, 1), 2)
        }
    };
    let change = changed(&setup.state, ordinal, &base).unwrap().expect("a generation record");
    assert_eq!((change.former.generation, change.former.attempts), former);
    let stepped = Scratch::new();
    copied(&setup.state.join(crate::soak::STORE_DIR), stepped.path());
    mapped(&mut setup, reached, reached.b);
    let b = served(&mut setup, reached.reach);
    started(&setup.state, &launched(&base), ordinal, &b.open, Some(Ended::Clean));
    handed_back(&setup);
    Changed { setup, base, a, b, former, earlier, stepped }
}

fn returning(base: &Base) -> Exercise {
    Exercise {
        base: launched(base),
        workload: "/etc/kestrike/workload.json".into(),
        seed: SEED,
        keys: KEYS,
        event: Event::Plain,
        arm: Arm::Event,
        peer: None,
        boundary: None,
    }
}

#[test]
fn the_returned_disk_takes_no_driver_and_no_write_and_its_refusal_reads_the_store_s_record() {
    let _gated = crate::storage::gated();
    for reached in &DISKS {
        let reach = reached.reach;
        let _assumed = crate::storage::device::assume_supplies(reached.kind);
        let Changed { mut setup, base, a, b, former, .. } = changed_on(reached);
        assert_eq!((b.open.open, b.open.session), (Opened::Cold, Some(session(2, 1))), "{reach:?}");
        let written = a.media.borrow().clone();

        mapped(&mut setup, reached, reached.a);
        let pair = crate::storage::gate_fixture::own();
        let drawn = crate::soak::draw(&mut setup.lock, pair).take(&setup.lock);
        let said = drawn.map(drop).expect_err("the store draws no session for the returned disk");
        let named = format!("soak store: shard 1 names {}, not {}; ", reached.b.1, reached.a.1);
        assert!(said.starts_with(&named), "{reach:?}: {said}");

        let scratch = Scratch::new();
        let arena = shape().arena(TestPlatform::heap(4096));
        let mut rig = Sim::new(&arena, shape().bytes);
        rig.media = Rc::clone(&a.media);
        let handed = Rc::new(Cell::new(0));
        let counted = Rc::clone(&handed);
        rig.watch = Some(Box::new(move |control| {
            counted.set(counted.get() + u32::from(control.is_some()));
        }));
        rig.drawn = Some(VecDeque::from([Err(super::super::device::untaken(&said))]));
        let storages = Storages::default();
        let (record, tenure) = open(&mut rig, scratch.path(), &shape(), &storages, &mut || Ok(()));
        assert!(tenure.is_none(), "{reach:?}: no tenure answers a key");
        assert_eq!((record.open, record.reason_code.as_str(), record.session), (Opened::Refused, "store", None));

        let held = || super::super::binding::shard_held(&setup.lock);
        let stated = || (reached.a.0, Some(reached.a.1.to_owned()));
        let unsaid = OpenRecord { reason: None, ..record.clone() };
        let kept = refused(&returning(&base), stated(), held, unsaid.clone());
        assert_eq!(kept, unsaid, "{reach:?}: a refusal with no text of the store keeps its code");
        let record = refused(&returning(&base), stated(), held, record);
        let read = (record.reason_code.as_str(), record.generation, record.session);
        let tenure = session(former.0, former.1);
        assert_eq!(read, ("store-superseded", Some(1), Some(tenure)), "{reach:?}");
        assert_eq!(handed.get(), 0, "{reach:?}: no driver is handed out over the returned disk");
        assert!(*a.media.borrow() == written, "{reach:?}: the returned disk keeps its bytes");
    }
}

#[test]
fn a_store_that_lost_its_records_or_was_set_back_gives_the_returned_disk_no_store_refusal() {
    let _gated = crate::storage::gated();
    let unasked = || -> Result<Held, String> { panic!("the store is read for `store` alone") };
    for reached in &DISKS {
        let reach = reached.reach;
        let _assumed = crate::storage::device::assume_supplies(reached.kind);
        let stated = || (reached.a.0, Some(reached.a.1.to_owned()));

        let Changed { mut setup, base, a, .. } = changed_on(reached);
        let written = a.media.borrow().clone();
        std::fs::remove_dir_all(setup.state.join(crate::soak::STORE_DIR)).unwrap();
        mapped(&mut setup, reached, reached.a);
        let returned = Medium::Of(Rc::clone(&a.media));
        let (record, opened) = unopened_or(&mut setup, reach, returned);
        let read = (opened, record.reason_code.as_str(), record.generation);
        assert_eq!(read, (false, "OtherDevice", Some(1)), "{reach:?}: a new store's label");
        assert!(*a.media.borrow() == written, "{reach:?}");
        assert_eq!(refused(&returning(&base), stated(), unasked, record.clone()), record);

        let Changed { mut setup, base, a, earlier, .. } = changed_on(reached);
        let written = a.media.borrow().clone();
        let store = setup.state.join(crate::soak::STORE_DIR);
        std::fs::remove_dir_all(&store).unwrap();
        std::os::unix::fs::DirBuilderExt::mode(&mut std::fs::DirBuilder::new(), 0o700)
            .create(&store)
            .unwrap();
        copied(earlier.path(), &store);
        mapped(&mut setup, reached, reached.a);
        let returned = Medium::Of(Rc::clone(&a.media));
        let (record, opened) = unopened_or(&mut setup, reach, returned);
        let read = (opened, record.open, record.generation);
        assert_eq!(read, (true, Opened::Cold, Some(1)), "{reach:?}: the earlier copy's tenure");
        assert!(*a.media.borrow() != written, "{reach:?}: that open writes the returned disk");
        assert_eq!(refused(&returning(&base), stated(), unasked, record.clone()), record);

        let Changed { mut setup, base, a, stepped, .. } = changed_on(reached);
        let store = setup.state.join(crate::soak::STORE_DIR);
        std::fs::remove_dir_all(&store).unwrap();
        std::os::unix::fs::DirBuilderExt::mode(&mut std::fs::DirBuilder::new(), 0o700)
            .create(&store)
            .unwrap();
        copied(stepped.path(), &store);
        mapped(&mut setup, reached, reached.a);
        let pair = crate::storage::gate_fixture::own();
        let drawn = crate::soak::draw(&mut setup.lock, pair).take(&setup.lock);
        let said = drawn.map(drop).expect_err("the store behind its step draws no session for the returned disk");
        let record = OpenRecord {
            reason: Some(said),
            ..refusal("store", None)
        };
        let held = || super::super::binding::shard_held(&setup.lock);
        let kept = refused(&returning(&base), stated(), held, record.clone());
        assert_eq!(kept, record, "{reach:?}: the store's session is not the successor's open's");
        drop(a);
    }
}
}
