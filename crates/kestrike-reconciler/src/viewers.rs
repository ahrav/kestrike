//! The read-only words `sealed` and `report`: each loads its configuration, prints its own lines and returns
//! its exit code, for the binary to end with.
//!
//! [`sealed`] prints the zone part of the sealed status in the state directory, or one member of that status,
//! its stamp's among them, authenticated under the
//! configuration's writer and status key, and [`report`] prints one host report file, authenticated under the
//! report key the directory file holds for the report's writer.
//!
//! VIEWER-WRITES-NOTHING: a word loads its configuration as `verdict` does (`config::load_unguarded`) and reads
//! through `file::read` alone. The loader builds the zone's listings to check the zone's name: it makes their
//! clients and drops them inside the process and sends nothing. A word takes no file lock and no lock of the
//! state directory, makes no entry and no directory and opens no store table, so it runs beside a running
//! service. Its one sink beside standard error is standard output. It prints no key: the status key and a
//! report key verify a tag and reach no format string.

use std::path::Path;

use kestrike::failover::report::{MAX_LEN, Reader};
use kestrike::failover::zone_loop::config::ZoneConfig;
use kestrike::failover::zone_loop::directory::{Directory, ReconcilerProjection};

use crate::config::{self, ConfigError, Service};
use crate::directory::{self, DirectoryError};
use crate::file::{self, Access};
use crate::part::{self, Field};
use crate::{cli, host_report, status};

/// The service of the configuration at `config`. A refused configuration is named on standard error by the line
/// `verdict` prints for it, and the word then ends [`cli::EXIT_CONFIG`].
fn loaded(config: &Path) -> Option<Service> {
    let refused = |error| cli::report(format_args!("{}: {error}", config.display()));
    config::load_unguarded(config).map_err(refused).ok()
}

/// Runs `sealed` over the configuration at `config`: reads `status.sealed` of its state directory without the
/// directory's lock and prints the part of the configuration's zone as the JSON of `part::view`, or with
/// `field` that one member's JSON on one line: a member of the part, or a member of the stamp of the status the
/// part stands in (`part::stamp`), both of the one status the one read accepted.
///
/// It ends [`cli::EXIT_OK`] for an accepted status it printed. It ends [`cli::EXIT_OPEN`] behind one line on
/// standard error where the file is absent, cannot be read or is refused (`status::Unstamped`'s words) and
/// where the accepted status holds no part of the zone, each with nothing written to standard output, and
/// where standard output refused the report, whose first bytes the stream can then hold. It ends
/// [`cli::EXIT_CONFIG`] for a refused configuration.
pub fn sealed(config: &Path, field: Option<&Field>) -> u8 {
    let Some(service) = loaded(config) else {
        return cli::EXIT_CONFIG;
    };
    let zone = service.bounds().config().zone;
    let read = status::zone_part(service.state(), service.writer, service.status_key, zone);
    let (stamp, part) = match read {
        Ok((stamp, Some(part))) => (stamp, part),
        Ok((_, None)) => {
            let (sealed, zone) = (status::SEALED, zone.0);
            cli::report(format_args!(
                "the state directory's {sealed} holds no part of zone {zone}"
            ));
            return cli::EXIT_OPEN;
        }
        Err(unstamped) => {
            cli::report(format_args!("{unstamped}"));
            return cli::EXIT_OPEN;
        }
    };
    let view = part::view(&part);
    let text = match field {
        Some(field) => format!("{}\n", field.of(&part::stamp(&stamp), &view)),
        None => format!("{view:#}\n"),
    };
    cli::reported(text.as_bytes(), cli::EXIT_OK, format_args!(""))
}

/// The directory in the file that `service`'s configuration names, read again for its report keys, which a
/// loaded configuration does not keep. The bytes of this read pass the loader's own check of a directory file
/// (`config::listed`), so a file that was replaced behind the load by a valid listing of another zone is
/// refused as the loader refuses it: no report verifies under a key of a listing that the loader would not
/// admit beside this configuration.
///
/// # Errors
///
/// [`ConfigError::Directory`] for a file that cannot be read as a directory file or fails one of its checks,
/// and [`ConfigError::DirectoryZone`] for a listing of another zone than the configuration's.
fn reread(service: &Service) -> Result<Directory<ReconcilerProjection>, ConfigError> {
    let ZoneConfig {
        zone, directory, ..
    } = service.bounds().config();
    let bytes = file::read(directory, directory::LIMIT, Access::Private)
        .map_err(|error| ConfigError::Directory(directory.clone(), DirectoryError::File(error)))?;
    config::listed(directory, &bytes, *zone).map(|(directory, _)| directory)
}

/// Runs `report` over the configuration at `config` and the host report file at `file`: reads the directory
/// file the configuration names once more ([`reread`]), then the report file, an input file of at most the
/// report's `MAX_LEN` bytes at an absolute path, and prints the report its bytes hold as the JSON of
/// `host_report::view`. The reader takes the key the directory holds for the host in the report's header.
///
/// It ends [`cli::EXIT_OK`] for an accepted report it printed. It ends [`cli::EXIT_OPEN`] behind one line on
/// standard error, `report file <path>: <cause>`, for a file that is absent, cannot be read or that the reader
/// refuses, with nothing written to standard output, and behind the stream's line where standard output
/// refused the report, whose first bytes the stream can then hold. It ends [`cli::EXIT_CONFIG`] for a refused
/// configuration and for a directory file that its second read refuses, on the loader's line for that
/// refusal.
pub fn report(config: &Path, file: &Path) -> u8 {
    let Some(service) = loaded(config) else {
        return cli::EXIT_CONFIG;
    };
    let directory = match reread(&service) {
        Ok(directory) => directory,
        Err(refused) => {
            cli::report(format_args!("{}: {refused}", config.display()));
            return cli::EXIT_CONFIG;
        }
    };
    let accepted = file::read(file, MAX_LEN as u64, Access::Readable)
        .map_err(|error| error.to_string())
        .and_then(|bytes| {
            let key = |host| directory.keys().report(host);
            Reader::default().accept(&bytes, key).map_err(|error| {
                format!("does not verify as a report of a host the directory lists ({error:?})")
            })
        });
    match accepted {
        Ok(report) => {
            let text = format!("{:#}\n", host_report::view(&report));
            cli::reported(text.as_bytes(), cli::EXIT_OK, format_args!(""))
        }
        Err(refused) => {
            cli::report(format_args!("report file {}: {refused}", file.display()));
            cli::EXIT_OPEN
        }
    }
}

#[cfg(test)]
#[path = "viewers_tests.rs"]
mod tests;
