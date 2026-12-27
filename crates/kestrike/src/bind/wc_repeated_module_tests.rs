//! `WcManifest::parse` returns `Err(WcError::ManifestModule(ModuleLine::Repeated(name)))` when two
//! `module=` lines specify the same `name`.
//!
//! Every manifest here starts from one well-formed text of the three kernel fields and one module line. The
//! refused manifests add a second line for the module name the text already holds; the sibling manifests add a
//! line for another name, or none, and parse to exactly the modules their lines name, in line order.

use std::path::PathBuf;

use super::wc::{ModuleLine, WcError, WcManifest, WcModule};

/// The three kernel fields and one approved module, `vfio_pci`.
const GOOD: &str = "kernel=6.8.0-wc\nconfig_sha256=c0ffee\npatch=wc-1\nmodule=vfio_pci:/lib/modules/vfio-pci.ko:aa11:S1\n";

fn module(name: &str, file: &str, sha256: &str, srcversion: &str) -> WcModule {
    WcModule {
        name: name.to_owned(),
        file: PathBuf::from(file),
        sha256: sha256.to_owned(),
        srcversion: srcversion.to_owned(),
    }
}

/// The module `GOOD`'s one module line names.
fn first() -> WcModule {
    module("vfio_pci", "/lib/modules/vfio-pci.ko", "aa11", "S1")
}

/// The manifest `GOOD`'s kernel fields and `modules` make.
fn manifest(modules: Vec<WcModule>) -> WcManifest {
    WcManifest {
        kernel: "6.8.0-wc".to_owned(),
        config_sha256: "c0ffee".to_owned(),
        patch: "wc-1".to_owned(),
        modules,
    }
}

/// The sibling of every refusal below: the text the refused manifests extend parses to its one module.
#[test]
fn the_manifest_of_one_module_line_parses_to_that_module() {
    assert_eq!(WcManifest::parse(GOOD), Ok(manifest(vec![first()])));
}

/// A second line equal to the first is refused.
#[test]
fn a_second_line_that_repeats_the_first_is_refused_as_module() {
    let text = format!("{GOOD}module=vfio_pci:/lib/modules/vfio-pci.ko:aa11:S1\n");
    assert_eq!(
        WcManifest::parse(&text),
        Err(WcError::ManifestModule(ModuleLine::Repeated(
            "vfio_pci".into()
        )))
    );
}

/// A second line for the same name is refused whatever file, digest and srcversion it gives.
#[test]
fn a_second_line_for_the_same_name_with_other_fields_is_refused_as_module() {
    let verdicts: Vec<(&str, Result<WcManifest, WcError>)> = [
        "module=vfio_pci:/opt/other/vfio-pci.ko:bb22:S2\n",
        "module=vfio_pci:/opt/other/vfio-pci.ko:aa11:S1\n",
        "module=vfio_pci:/lib/modules/vfio-pci.ko:bb22:S1\n",
        "module=vfio_pci:/lib/modules/vfio-pci.ko:aa11:S2\n",
    ]
    .into_iter()
    .map(|line| (line, WcManifest::parse(&format!("{GOOD}{line}"))))
    .collect();
    let wrong: Vec<_> = verdicts
        .iter()
        .filter(|(_, verdict)| {
            *verdict
                != Err(WcError::ManifestModule(ModuleLine::Repeated(
                    "vfio_pci".into(),
                )))
        })
        .collect();
    assert!(
        wrong.is_empty(),
        "accepted or refused under another name: {wrong:?}"
    );
}

/// The repeat is refused wherever its line stands: after another module's line, and ahead of the kernel fields.
#[test]
fn a_repeat_is_refused_wherever_its_line_stands() {
    let apart = format!(
        "{GOOD}module=vfio:/lib/modules/vfio.ko:cc33:S3\nmodule=vfio_pci:/opt/other/vfio-pci.ko:bb22:S2\n"
    );
    assert_eq!(
        WcManifest::parse(&apart),
        Err(WcError::ManifestModule(ModuleLine::Repeated(
            "vfio_pci".into()
        )))
    );

    let ahead = "module=vfio_pci:/lib/modules/vfio-pci.ko:aa11:S1\nmodule=vfio_pci:/opt/other/vfio-pci.ko:bb22:S2\n\
                 kernel=6.8.0-wc\nconfig_sha256=c0ffee\npatch=wc-1\n";
    assert_eq!(
        WcManifest::parse(ahead),
        Err(WcError::ManifestModule(ModuleLine::Repeated(
            "vfio_pci".into()
        )))
    );

    // The same lines with the second module under its own name parse.
    let named = ahead.replacen("module=vfio_pci:/opt", "module=vfio:/opt", 1);
    assert_eq!(
        WcManifest::parse(&named),
        Ok(manifest(vec![
            first(),
            module("vfio", "/opt/other/vfio-pci.ko", "bb22", "S2")
        ]))
    );
}

#[test]
fn a_repeat_names_the_repeated_module_and_yields_to_the_form_and_the_equals_sign() {
    let vfio = "module=vfio:/lib/modules/vfio.ko:cc33:S3\n";
    let later = format!("{GOOD}{vfio}{vfio}");
    assert_eq!(
        WcManifest::parse(&later),
        Err(WcError::ManifestModule(ModuleLine::Repeated("vfio".into())))
    );
    let relative = format!("{GOOD}{vfio}module=vfio:lib/vfio.ko:cc33:S3\n");
    assert_eq!(
        WcManifest::parse(&relative),
        Err(WcError::ManifestModule(ModuleLine::Form))
    );
    let equals = format!("{GOOD}{vfio}module=vfio:/lib/modules/vfio.ko:cc=33:S3\n");
    assert_eq!(
        WcManifest::parse(&equals),
        Err(WcError::ManifestModule(ModuleLine::Equals))
    );
}

/// The sibling: a second module line with another name parses to a manifest of two modules in line order, also
/// when the two lines share their file, digest and srcversion.
#[test]
fn a_second_line_with_another_name_parses_to_two_modules() {
    let other = format!("{GOOD}module=vfio:/lib/modules/vfio.ko:cc33:S3\n");
    assert_eq!(
        WcManifest::parse(&other),
        Ok(manifest(vec![
            first(),
            module("vfio", "/lib/modules/vfio.ko", "cc33", "S3")
        ]))
    );

    let shared = format!("{GOOD}module=vfio_pci2:/lib/modules/vfio-pci.ko:aa11:S1\n");
    assert_eq!(
        WcManifest::parse(&shared),
        Ok(manifest(vec![
            first(),
            module("vfio_pci2", "/lib/modules/vfio-pci.ko", "aa11", "S1")
        ]))
    );
}
