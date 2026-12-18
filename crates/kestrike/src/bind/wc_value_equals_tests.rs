//! A manifest value that contains `=` is refused.
//!
//! Each case is a manifest whose only defect is one `=` inside one value. `WcManifest::parse` must refuse it
//! with `WcError::Manifest` naming the field for the three single-value fields `kernel`, `config_sha256` and
//! `patch`, and with `WcError::ManifestModule(ModuleLine::Equals)` for a module line whose file, digest or
//! srcversion contains `=`.

use std::path::PathBuf;

use super::wc::{ModuleLine, WcError, WcManifest, WcModule};

const KERNEL: &str = "6.8.0-1021-aws";
const CONFIG: &str = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";
const PATCH: &str = "wc-vfio-1";
const FILE: &str = "/lib/modules/6.8.0-1021-aws/kernel/drivers/vfio/pci/vfio-pci.ko";
const DIGEST: &str = "2c26b46b68ffc68ff99b453c1d30413413422d706483bfa0f98a5e886266e7ae";
const SRCVERSION: &str = "5B8F3A1C9D2E4F6A7B8C9D0";

/// The six values of the manifest, in the order kernel, config_sha256, patch, then the module's file, digest
/// and srcversion.
const VALUES: [&str; 6] = [KERNEL, CONFIG, PATCH, FILE, DIGEST, SRCVERSION];
/// The field `WcManifest::parse` names when the value at the same index of `VALUES` is refused, for the
/// three single-value fields.
const FIELDS: [&str; 3] = ["kernel", "config_sha256", "patch"];

/// A manifest of the four lines, well formed when every value is.
fn manifest(values: [&str; 6]) -> String {
    let [kernel, config, patch, file, digest, srcversion] = values;
    format!(
        "kernel={kernel}\nconfig_sha256={config}\npatch={patch}\nmodule=vfio_pci:{file}:{digest}:{srcversion}\n"
    )
}

/// What `manifest(values)` parses to when every value is well formed.
fn parsed(values: [&str; 6]) -> WcManifest {
    let [kernel, config, patch, file, digest, srcversion] = values;
    WcManifest {
        kernel: kernel.to_owned(),
        config_sha256: config.to_owned(),
        patch: patch.to_owned(),
        modules: vec![WcModule {
            name: "vfio_pci".to_owned(),
            file: PathBuf::from(file),
            sha256: digest.to_owned(),
            srcversion: srcversion.to_owned(),
        }],
    }
}

/// `VALUES` with an `=` put into value `field`: in its middle, at its end, or doubled in its middle. The
/// value keeps its first byte, so a module's file stays absolute and no value is empty before the `=`.
fn with_equals(field: usize, placement: usize) -> [String; 6] {
    let mut values = VALUES.map(str::to_owned);
    let value = VALUES[field];
    let (head, tail) = value.split_at(value.len() / 2);
    values[field] = match placement {
        0 => format!("{head}={tail}"),
        1 => format!("{value}="),
        _ => format!("{head}=={tail}"),
    };
    values
}

/// Parses the manifest that holds an `=` in value `field` at each placement.
fn refusals(field: usize) -> Vec<Result<WcManifest, WcError>> {
    (0..3)
        .map(|placement| {
            let values = with_equals(field, placement);
            let text = manifest(std::array::from_fn(|i| values[i].as_str()));
            WcManifest::parse(&text)
        })
        .collect()
}

/// The three single-value fields: `kernel`, `config_sha256` and `patch` are each refused by name
/// when their value holds an `=`, for example the line `patch=wc-v=fio-1`.
#[test]
fn an_equals_sign_in_kernel_config_sha256_or_patch_is_refused_naming_the_field() {
    let seen: Vec<_> = (0..3)
        .map(|field| (FIELDS[field], refusals(field)))
        .collect();
    let want: Vec<_> = (0..3)
        .map(|field| {
            (
                FIELDS[field],
                vec![Err(WcError::Manifest(FIELDS[field])); 3],
            )
        })
        .collect();
    assert_eq!(seen, want, "a value containing `=` is refused");
}

/// `WcManifest::parse` returns `WcError::ManifestModule(ModuleLine::Equals)` when a module's file, digest or
/// srcversion contains `=`.
#[test]
fn an_equals_sign_in_a_module_line_is_refused_as_module() {
    let seen: Vec<_> = (3..6).map(refusals).collect();
    let want = vec![vec![Err(WcError::ManifestModule(ModuleLine::Equals)); 3]; 3];
    assert_eq!(seen, want, "a module value containing `=` is refused");
}

/// The sibling: the same manifest with no `=` in any value parses to its four fields, so each refusal above
/// is for the `=` alone.
#[test]
fn the_same_manifest_without_the_equals_sign_parses() {
    assert_eq!(WcManifest::parse(&manifest(VALUES)), Ok(parsed(VALUES)));
}
