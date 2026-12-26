use super::*;
use crate::bind::authority_tests::{Placement, owner_setup};
use crate::failover::records::Reach;
use crate::failover::single_reach::tests::{Locals, fresh_for};
use crate::native::{Environment, registration_tests};
use crate::storage::device::connect::{ConnectError, admit_fresh};
use crate::storage::device::{Scripted, SpdkDisk, calls};
use crate::storage::{ReservationLimits, SpdkAttachError};

type Defect = (&'static str, fn(&mut crate::bind::NvmeBinding));

const DEFECTS: [Defect; 11] = [
    ("none", |_| {}),
    ("another pair shown", |_| {}),
    ("nsid 0", |nvme| nvme.nsid = 0),
    ("nsid 0xffffffff", |nvme| nvme.nsid = u32::MAX),
    ("sector 0", |nvme| nvme.sector_size = 0),
    ("sector 256", |nvme| nvme.sector_size = 256),
    ("sector 520", |nvme| nvme.sector_size = 520),
    ("sector 8192", |nvme| nvme.sector_size = 8192),
    ("capacity 0", |nvme| nvme.capacity = 0),
    ("capacity of one sector", |nvme| {
        nvme.capacity = u64::from(nvme.sector_size);
    }),
    ("capacity no multiple", |nvme| nvme.capacity += 1),
];

fn strict() -> bool {
    std::env::var_os("OAR11_STRICT").is_some()
}

#[test]
fn a_fresh_sequence_over_each_record_the_attach_refuses_ahead_of_its_connect() {
    let own = fresh_tests::own();
    let device = media(MEDIA);
    let arena = arena_with(16, 9);
    let gate = HostGate::qualified();
    let mut bumped = Vec::new();
    let rows = [Reach::Attached, Reach::Instance]
        .into_iter()
        .flat_map(|reach| DEFECTS.map(|defect| (reach, defect)))
        .flat_map(|row| [(false, row), (true, row)]);
    for (writer, (reach, (name, defect))) in rows {
        let store = fresh_store(single(fresh_tests::shard_record(0), reach));
        let setup = owner_setup();
        let mut entry = mapped_at(reach);
        defect(&mut entry);
        let bdf = entry.bdf.clone();
        let mut written = crate::bind::mappings_tests::sample(None);
        written.nvme = Some(entry.clone());
        written.write(&setup.state.join("mappings")).unwrap();
        std::fs::remove_file(setup.host().pci(&bdf).join("driver")).unwrap();
        crate::storage::device::bind_driver(setup.host(), &bdf, crate::bind::VFIO);
        let shown = setup.host().pci(&bdf);
        let host_shows = name == "another pair shown";
        let pair = if host_shows {
            (0x1d0f, 0xcd00)
        } else {
            entry.pci
        };
        std::fs::write(shown.join("vendor"), format!("{:#06x}\n", pair.0)).unwrap();
        std::fs::write(shown.join("device"), format!("{:#06x}\n", pair.1)).unwrap();
        let (disk, control) = disk_over(&device, Some(reach), own);
        let attach = Rc::new(std::cell::RefCell::new(None));
        let told = Rc::clone(&attach);
        let (host, lock) = (setup.host(), &setup.lock);
        let connector = super::super::fencer::Admitted(move |_| {
            let (env, dma) = (Environment::detached(), registration_tests::new_arena());
            let mut registration = registration_tests::ready(&env, &dma);
            let before = calls().len();
            let shares = ReservationLimits::new(2, 2, 10, 10).unwrap();
            let refused = lock
                .prepare_authority(host, &Placement)
                .map_err(SpdkAttachError::Authority)
                .and_then(|authority| {
                    let admitted = (authority, reach);
                    let config = spdk_config();
                    SpdkDisk::<Scripted>::attach_single_fresh(
                        host,
                        lock,
                        &Placement,
                        &mut registration,
                        config,
                        admitted,
                        shares,
                    )
                    .map(drop)
                });
            let native = calls().len() - before;
            *told.borrow_mut() = Some((refused.clone().err(), native));
            match refused {
                Err(error) if native == 0 => Err(ConnectError::Attach(error)),
                _ => Ok((disk, own, compared())),
            }
        });
        let admission: super::super::fencer::Admit<'_> = Box::new(|reach| {
            admit_fresh(setup.host(), &setup.lock, &Placement, spdk_config(), reach)
        });
        let mut fencer = match single_fencer(&gate, &entry, (connector, admission), &arena) {
            Ok(fencer) => fencer,
            Err(check) => {
                println!(
                    "OAR11 F reach={reach:?} defect={name:?} the fencer refuses the built entry: {check:?}"
                );
                continue;
            }
        };
        let _assumed = crate::storage::device::assume_supplies(entry.kind);
        let ran = if writer {
            let mut local = crate::bind::authority_tests::owner_records(&setup);
            fresh_for(reach).run(&mut client(&store), &mut local, &mut fencer)
        } else {
            fresh_for(reach).run(&mut client(&store), &mut Locals::default(), &mut fencer)
        };
        let refused = ran.map(drop).err();
        let sequence = refused.as_ref().map(|refused| refused.check.clone());
        let next = refused
            .as_ref()
            .map(|refused| super::super::recover::single_exit(refused, Role::Fresh));
        let attempts = shard_now(&store).attempts;
        let attach = attach.borrow().clone();
        println!(
            "OAR11 F writer={writer} reach={reach:?} defect={name:?} sequence={sequence:?} attempts={attempts} attach={attach:?} medium={} exit={next:?}",
            medium(&control)
        );
        if matches!(attach, Some((Some(_), 0))) && attempts > 0 && !host_shows {
            bumped.push((writer, reach, name));
        }
    }
    let over = |writer| bumped.iter().filter(|row| row.0 == writer).count();
    println!(
        "OAR11 F bumped over the double={} over the record writer={}: {bumped:?}",
        over(false),
        over(true)
    );
    assert!(
        over(true) == 0 && (!strict() || bumped.is_empty()),
        "a bump stands behind an attach that refuses its record ahead of the connect: {bumped:?}"
    );
}
