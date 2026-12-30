use super::authority_tests::{Placement, Setup, fresh_records};
use super::{Mappings, Marks, NvmeBinding, Unlent, mappings_tests};
use crate::failover::admission::AdmissionError;
use crate::failover::assignment_tests::record;
use crate::failover::fresh::LocalRecords;
use crate::failover::fresh::tests::holder;

fn interface_alone(setup: &Setup) -> NvmeBinding {
    let sample = mappings_tests::sample(None);
    let nvme = sample.nvme.clone().expect("the sample maps a volume");
    let alone = Mappings {
        nvme: None,
        eni: Some(mappings_tests::eni(0)),
        marks: Marks::default(),
        ..sample
    };
    alone.write(&setup.state.join("mappings")).unwrap();
    nvme
}

#[test]
fn an_owner_whose_record_names_an_interface_alone_is_admitted_over_the_entry_its_start_lends() {
    let setup = Setup::new();
    let entry = interface_alone(&setup);
    let (host, lock) = (setup.host(), &setup.lock);
    let key = record().pair().key;
    assert!(
        matches!(
            lock.admitted_binding(host, &Placement),
            Err(AdmissionError::Volume)
        ),
        "premise: the admission of a record with no volume ends `Volume`"
    );
    assert!(
        matches!(
            lock.restart_authority(host, record()),
            Ok(Err(AdmissionError::Binding))
        ),
        "premise: a restart over a record with no volume ends `Binding`"
    );
    let unwritten = fresh_records(&setup).persist(&holder(), 0, key);
    assert!(
        matches!(unwritten, Err(AdmissionError::Volume)),
        "premise: {unwritten:?}"
    );
    lock.lend_entry(entry.clone())
        .expect("the record names no volume");
    let admitted = lock.admitted_binding(host, &Placement);
    let (_, binding) = admitted.expect("the lent entry stands in the mapping's place");
    assert_eq!(binding.volume, entry.volume);
    assert!(matches!(lock.restart_authority(host, record()), Ok(Ok(_))));
    let written = fresh_records(&setup).persist(&holder(), 0, key);
    assert_eq!(
        written.map(|written| written.binding().clone()).ok(),
        Some(binding)
    );
    assert!(matches!(lock.lend_entry(entry), Err(Unlent::Twice)));
}

#[test]
fn a_lock_whose_record_names_a_volume_takes_no_lent_entry_and_is_admitted_as_before() {
    let setup = Setup::new();
    let other = NvmeBinding {
        volume: "vol-0fedcba9876543210".to_owned(),
        ..mappings_tests::sample(None).nvme.unwrap()
    };
    assert!(matches!(setup.lock.lend_entry(other), Err(Unlent::Mapped)));
    let admitted = setup.lock.admitted_binding(setup.host(), &Placement);
    let (_, binding) = admitted.expect("the record's own volume is admitted");
    assert_eq!(
        binding.volume,
        mappings_tests::sample(None).nvme.unwrap().volume
    );
}
