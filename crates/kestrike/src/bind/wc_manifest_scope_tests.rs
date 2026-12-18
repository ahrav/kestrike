//! The write-combining checks require a manifest line for each loaded module of the three VFIO modules, hold
//! every listed module to its line, and return the same results when only `patch` changes.

use super::fixture::{Fixture, SRCVERSION};
use super::host::Host;
use super::wc::{WcError, WcManifest};

/// A VFIO backend module outside the three-module set.
const OTHER: &str = "vfio_iommu_type1";

fn load_other(fixture: &Fixture) {
    fixture.file(&format!("sys/module/{OTHER}/initstate"), "live\n");
    fixture.file(
        &format!("sys/module/{OTHER}/srcversion"),
        &format!("{SRCVERSION}\n"),
    );
}

fn answers(host: &Host, manifest: &WcManifest) -> [Result<(), WcError>; 3] {
    [
        host.check_wc(manifest),
        host.check_wc_loaded(manifest),
        host.check_wc_running(manifest),
    ]
}

/// The entry for [`OTHER`] reuses the first module's file so `check_wc` can validate the digest against an existing file.
fn listing_other(fixture: &Fixture, srcversion: &str, sha256: Option<&str>) -> WcManifest {
    let mut manifest = Fixture::manifest_of(&fixture.host);
    let mut module = manifest.modules[0].clone();
    module.name = OTHER.to_owned();
    module.srcversion = srcversion.to_owned();
    if let Some(sha256) = sha256 {
        module.sha256 = sha256.to_owned();
    }
    manifest.modules.push(module);
    manifest
}

#[test]
fn a_loaded_module_outside_the_three_needs_no_line() {
    let fixture = Fixture::new(512);
    load_other(&fixture);
    let manifest = Fixture::manifest_of(&fixture.host);
    assert!(
        manifest.modules.iter().all(|module| module.name != OTHER),
        "premise: the manifest holds no line for {OTHER}"
    );
    assert_eq!(answers(&fixture.host, &manifest), [Ok(()), Ok(()), Ok(())]);
}

#[test]
fn a_listed_module_outside_the_three_is_held_to_its_line() {
    let fixture = Fixture::new(512);
    load_other(&fixture);
    let loaded = || Err(WcError::Loaded(OTHER.to_owned()));
    let module = || Err(WcError::Module(OTHER.to_owned()));
    let matching = answers(&fixture.host, &listing_other(&fixture, SRCVERSION, None));
    let other_srcversion = answers(&fixture.host, &listing_other(&fixture, "0000", None));
    let other_digest = answers(
        &fixture.host,
        &listing_other(&fixture, SRCVERSION, Some(&"0".repeat(64))),
    );
    assert_eq!(
        [matching, other_srcversion, other_digest],
        [
            [Ok(()), Ok(()), Ok(())],
            [loaded(), loaded(), loaded()],
            [module(), Ok(()), Ok(())],
        ],
        "a line for {OTHER} at its srcversion, at another srcversion, and with another digest"
    );
}

#[test]
fn manifests_that_differ_in_patch_alone_get_one_answer() {
    let mut wrong = Vec::new();
    let mut approved_answers = Vec::new();
    for reported in [SRCVERSION, "0000"] {
        let fixture = Fixture::new(512);
        fixture.file("sys/module/vfio_pci/srcversion", &format!("{reported}\n"));
        let approved = Fixture::manifest_of(&fixture.host);
        let answer = answers(&fixture.host, &approved);
        for patch in ["wc-2", "another revision", "0"] {
            let manifest = WcManifest {
                patch: patch.to_owned(),
                ..approved.clone()
            };
            let other = answers(&fixture.host, &manifest);
            if other != answer {
                wrong.push(format!(
                    "vfio_pci at {reported}, patch {patch:?}: {other:?} against {answer:?}"
                ));
            }
        }
        approved_answers.push(answer);
    }
    let refused = || Err(WcError::Loaded("vfio_pci".to_owned()));
    assert_eq!(
        approved_answers,
        [[Ok(()), Ok(()), Ok(())], [refused(), refused(), refused()]],
        "premise: the approved manifest passes the approved host and is refused where vfio_pci reports another srcversion"
    );
    assert!(
        wrong.is_empty(),
        "a patch value changed an answer: {wrong:#?}"
    );
}
