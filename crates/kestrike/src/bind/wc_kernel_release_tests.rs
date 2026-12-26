//! The kernel release clause of the write-combining check.
//!
//! `Host::check_wc_kernel` refuses `WcError::Kernel` when the release the running kernel prints
//! differs from the manifest's `kernel`. `Host::check_wc` (the bind's check) and
//! `Host::check_wc_running` (the release's check) both pass through it.
//!
//! The fixture host's procfs prints the release 6.1.0-wc under a mount table that covers
//! nothing, and its /boot holds that release's configuration file. Every refused manifest here
//! keeps a `config_sha256` equal to the digest of the running release's configuration file, so
//! the release comparison alone decides: the digest clause of the same error cannot refuse it.
//! The control passes the approved manifest through the same two checks.

use std::fs;

use super::fixture::{CONFIG, Fixture, RELEASE};
use super::host::Host;
use super::identity::PLANTED_KEPT;
use super::wc::{KernelFault, WcError, WcManifest, sha256};

/// The mount table the fixture writes: one line, the root file system, which
/// covers nothing under `proc`.
const MOUNTS: &str =
    "20 20 0:20 / / rw - xfs /dev/nvme0n1p1 rw\n21 21 0:21 / /sys rw - sysfs sysfs rw\n";

/// Releases that differ from [`RELEASE`]: another kernel, a prefix, an
/// extension, another case, and the release with the newline procfs prints
/// after it.
const OTHER_RELEASES: [&str; 6] = [
    "6.1.0-other",
    "6.1.0",
    "6.1.0-wc2",
    "6.1.0-WC",
    "6.1.0-wc\n",
    "5.10.0-wc",
];

/// Both checks the release comparison stands in, by name.
fn checks(host: &Host, manifest: &WcManifest) -> [(&'static str, Result<(), WcError>); 2] {
    [
        ("check_wc", host.check_wc(manifest)),
        ("check_wc_running", host.check_wc_running(manifest)),
    ]
}

/// The premises of every case: the host prints `release` under the fixture's
/// mount table, and `manifest` carries the digest of that release's
/// configuration file.
fn assert_premises(fixture: &Fixture, release: &str, manifest: &WcManifest) {
    assert_eq!(
        fs::read_to_string(fixture.root.join("proc/sys/kernel/osrelease")).unwrap(),
        format!("{release}\n"),
        "premise: the host prints the release {release}"
    );
    assert_eq!(
        fs::read_to_string(fixture.root.join("proc/thread-self/mountinfo")).unwrap(),
        MOUNTS,
        "premise: the mount table covers nothing"
    );
    let config = fs::read(fixture.root.join(format!("boot/config-{release}"))).unwrap();
    assert_eq!(
        manifest.config_sha256,
        sha256(&config),
        "premise: the manifest carries the digest of the running release's configuration file"
    );
}

/// The control: the approved manifest, whose `kernel` is the release the host
/// prints, passes the bind's check and the release's check.
#[test]
fn the_approved_manifest_passes_both_checks() {
    let fixture = Fixture::new(512);
    let manifest = Fixture::manifest_of(&fixture.host);
    assert_eq!(
        manifest.kernel, RELEASE,
        "premise: the approved manifest names the running release"
    );
    assert_premises(&fixture, RELEASE, &manifest);
    for (name, checked) in checks(&fixture.host, &manifest) {
        assert_eq!(checked, Ok(()), "{name} refused the approved manifest");
    }
}

/// A manifest that differs from the approved one only in `kernel` is refused
/// `Kernel` by both checks, though its `config_sha256` still equals the
/// digest of the running release's configuration file.
#[test]
fn a_manifest_that_differs_only_in_kernel_is_refused_kernel() {
    let fixture = Fixture::new(512);
    let approved = Fixture::manifest_of(&fixture.host);
    for (name, checked) in checks(&fixture.host, &approved) {
        assert_eq!(
            checked,
            Ok(()),
            "premise: {name} passes the approved manifest"
        );
    }
    for other in OTHER_RELEASES {
        assert_ne!(other, RELEASE, "premise: {other:?} is another release");
        let manifest = WcManifest {
            kernel: other.to_owned(),
            ..approved.clone()
        };
        assert_premises(&fixture, RELEASE, &manifest);
        for (name, checked) in checks(&fixture.host, &manifest) {
            assert_eq!(
                checked,
                Err(WcError::Kernel(KernelFault::Release {
                    running: RELEASE.into(),
                    approved: other.into(),
                })),
                "{name}: the host runs {RELEASE:?} and the manifest names {other:?}"
            );
        }
    }
    for (name, checked) in checks(&fixture.host, &approved) {
        assert_eq!(
            checked,
            Ok(()),
            "{name} refused the approved manifest after the refusals"
        );
    }
}

/// The manifest's release has its own configuration file in /boot, with the
/// approved bytes and so the approved digest. The host still runs the other
/// release, and both checks refuse `Kernel`.
#[test]
fn a_manifest_naming_an_installed_release_that_is_not_running_is_refused_kernel() {
    let fixture = Fixture::new(512);
    let approved = Fixture::manifest_of(&fixture.host);
    let installed = "6.1.0-other";
    fixture.file(&format!("boot/config-{installed}"), CONFIG);
    let manifest = WcManifest {
        kernel: installed.to_owned(),
        ..approved.clone()
    };
    assert_premises(&fixture, RELEASE, &manifest);
    assert_eq!(
        manifest.config_sha256,
        sha256(CONFIG.as_bytes()),
        "premise: the named release's configuration file has the manifest's digest"
    );
    for (name, checked) in checks(&fixture.host, &manifest) {
        assert_eq!(
            checked,
            Err(WcError::Kernel(KernelFault::Release {
                running: RELEASE.into(),
                approved: installed.into(),
            })),
            "{name}: the host runs {RELEASE:?} and the manifest names the installed {installed:?}"
        );
    }
    for (name, checked) in checks(&fixture.host, &approved) {
        assert_eq!(checked, Ok(()), "{name} refused the approved manifest");
    }
}

/// The other direction: the host boots another release whose configuration
/// file holds the approved bytes. The approved manifest, which names the
/// first release, is refused `Kernel`; the same host passes a manifest that
/// names the release it runs.
#[test]
fn a_host_that_runs_another_release_is_refused_kernel_for_the_approved_manifest() {
    let fixture = Fixture::new(512);
    let approved = Fixture::manifest_of(&fixture.host);
    let running = "6.1.0-other";
    fixture.file(&format!("boot/config-{running}"), CONFIG);
    fixture.file("proc/sys/kernel/osrelease", &format!("{running}\n"));
    assert_premises(&fixture, running, &approved);
    for (name, checked) in checks(&fixture.host, &approved) {
        assert_eq!(
            checked,
            Err(WcError::Kernel(KernelFault::Release {
                running: running.into(),
                approved: RELEASE.into(),
            })),
            "{name}: the host runs {running:?} and the manifest names {RELEASE:?}"
        );
    }
    let named = WcManifest {
        kernel: running.to_owned(),
        ..approved
    };
    for (name, checked) in checks(&fixture.host, &named) {
        assert_eq!(
            checked,
            Ok(()),
            "{name} refused the manifest that names the running release"
        );
    }
}

/// Beside the release comparison, the other release clauses of `Kernel`: the
/// release is unreadable, a mount the mount table lists covers it, the
/// mount table is unreadable, or the file the check kept for the release
/// stands on another mount than the one the cover rule accepted, here one a
/// fixture plants beside the release. Each host refuses the approved
/// manifest. A check that read the release by its name behind the verdict
/// would pass the last host.
#[test]
fn an_unreadable_or_covered_release_is_refused_kernel() {
    type Stage = fn(&Fixture);
    let staged: [(&str, Stage); 4] = [
        ("the release is unreadable", |fixture| {
            fs::remove_file(fixture.root.join("proc/sys/kernel/osrelease")).unwrap();
        }),
        ("a mount covers the release", |fixture| {
            fixture.mounts("/dev/nvme0n1p1 / xfs rw 0 0\nproc /proc proc rw 0 0\ntmpfs /proc/sys/kernel/osrelease tmpfs rw 0 0\n",
            );
        }),
        ("the mount table is unreadable", |fixture| {
            fs::remove_file(fixture.root.join("proc/thread-self/mountinfo")).unwrap();
        }),
        (
            "the kept release stands on a mount the table does not hold",
            |fixture| {
                let planted = format!("proc/sys/kernel/{PLANTED_KEPT}");
                fixture.file(&planted, "99\n");
            },
        ),
    ];
    for (case, stage) in staged {
        let fixture = Fixture::new(512);
        let manifest = Fixture::manifest_of(&fixture.host);
        for (name, checked) in checks(&fixture.host, &manifest) {
            assert_eq!(
                checked,
                Ok(()),
                "premise of {case}: {name} passes before the change"
            );
        }
        stage(&fixture);
        for (name, checked) in checks(&fixture.host, &manifest) {
            let unread = KernelFault::ReleaseUnread {
                approved: RELEASE.into(),
            };
            assert_eq!(checked, Err(WcError::Kernel(unread)), "{name}: {case}");
        }
    }
}
