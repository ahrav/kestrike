//! The write-combining checks require a manifest line for each loaded module of the three VFIO modules, hold
//! every listed module to its line, and return the same results when only `patch` changes.

use super::fixture::{Fixture, SRCVERSION};
use super::host::Host;
use super::wc::{WcError, WcManifest, WcModule, sha256};

/// A VFIO backend module outside the three-module set.
const OTHER: &str = "vfio_iommu_type1";
/// The `srcversion` that [`OTHER`]'s file declares and its sysfs entry reports, distinct from `vfio_pci`'s.
const OTHER_SRCVERSION: &str = "9A8B7C6D5E4F3A2B1C0D9E8";
const OTHER_FILE: &str = "/lib/modules/6.1.0-wc/kernel/drivers/vfio/vfio_iommu_type1.ko";

fn other_bytes(srcversion: &str) -> String {
    format!("\x7fELF vfio iommu type1\0srcversion={srcversion}\0depends=vfio\0")
}

fn load_other(fixture: &Fixture) {
    fixture.file(&format!("sys/module/{OTHER}/initstate"), "live\n");
    fixture.file(
        &format!("sys/module/{OTHER}/srcversion"),
        &format!("{OTHER_SRCVERSION}\n"),
    );
}

fn answers(host: &Host, manifest: &WcManifest) -> [Result<(), WcError>; 3] {
    [
        host.check_wc(manifest),
        host.check_wc_loaded(manifest),
        host.check_wc_running(manifest),
    ]
}

fn listing_other(fixture: &Fixture, srcversion: &str, sha256: &str) -> WcManifest {
    let mut manifest = Fixture::manifest_of(&fixture.host);
    manifest.modules.push(WcModule {
        name: OTHER.to_owned(),
        file: OTHER_FILE.into(),
        sha256: sha256.to_owned(),
        srcversion: srcversion.to_owned(),
    });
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
    let approved = other_bytes(OTHER_SRCVERSION);
    fixture.file(&OTHER_FILE[1..], &approved);
    let digest = sha256(approved.as_bytes());
    let listed = |srcversion: &str, sha256: &str| {
        answers(&fixture.host, &listing_other(&fixture, srcversion, sha256))
    };
    let unloaded = listed(OTHER_SRCVERSION, &digest);
    load_other(&fixture);
    let matching = listed(OTHER_SRCVERSION, &digest);
    let vfio_pci_srcversion = listed(SRCVERSION, &digest);
    let other_digest = listed(OTHER_SRCVERSION, &"0".repeat(64));
    let redeclared = other_bytes(SRCVERSION);
    fixture.file(&OTHER_FILE[1..], &redeclared);
    let other_declaration = listed(OTHER_SRCVERSION, &sha256(redeclared.as_bytes()));
    let loaded = || Err(WcError::Loaded(OTHER.to_owned()));
    let module = || Err(WcError::Module(OTHER.to_owned()));
    assert_eq!(
        [
            unloaded,
            matching,
            vfio_pci_srcversion,
            other_digest,
            other_declaration
        ],
        [
            [loaded(), loaded(), loaded()],
            [Ok(()), Ok(()), Ok(())],
            [loaded(), loaded(), loaded()],
            [module(), Ok(()), Ok(())],
            [module(), Ok(()), Ok(())],
        ],
        "a line for {OTHER} with the module not loaded, at its own values, at vfio_pci's srcversion, with another \
         digest, and over a file that declares another srcversion"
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

#[test]
fn the_parser_takes_a_patch_of_any_text_that_is_not_empty_and_holds_no_equals_sign() {
    for label in ["wc-1", "0", "x", "no patch revision", "ядро 6.1"] {
        let text = format!("kernel=k\nconfig_sha256=c\npatch={label}\nmodule=vfio_pci:/m.ko:h:s\n");
        assert_eq!(
            WcManifest::parse(&text).map(|manifest| manifest.patch),
            Ok(label.to_owned()),
            "{label:?}"
        );
    }
}
