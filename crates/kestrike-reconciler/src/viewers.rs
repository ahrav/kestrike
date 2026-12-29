//! The read-only words `sealed` and `report`: each loads its configuration, prints its own lines and returns
//! its exit code, for the binary to end with.
//!
//! [`sealed`] prints the zone part of the sealed status in the state directory, authenticated under the
//! configuration's writer and status key, and [`report`] prints one host report file, authenticated under the
//! report key the directory file holds for the report's writer.
//!
//! VIEWER-WRITES-NOTHING: a word loads its configuration as `verdict` does (`config::load_unguarded`), which
//! builds the zone's listings to check the zone's name and sends no request, and reads through `file::read`
//! alone. It takes no lock, makes no entry and no directory and opens no store table, so it runs beside a
//! running service. Its one sink beside standard error is standard output. It prints no key: the status key
//! and a report key verify a tag and reach no format string.

use std::path::Path;

use kestrike::failover::report::{MAX_LEN, Reader};

use crate::config::{self, ConfigError, Service};
use crate::file::{self, Access};
use crate::part::{self, Field};
use crate::{cli, directory, host_report, status};

/// The service of the configuration at `config`. A refused configuration is named on standard error by the line
/// `verdict` prints for it, and the word then ends [`cli::EXIT_CONFIG`].
fn loaded(config: &Path) -> Option<Service> {
    let refused = |error| cli::report(format_args!("{}: {error}", config.display()));
    config::load_unguarded(config).map_err(refused).ok()
}

/// Runs `sealed` over the configuration at `config`: reads `status.sealed` of its state directory without the
/// directory's lock and prints the part of the configuration's zone as the JSON of `part::view`, or with
/// `field` that one member's JSON on one line.
///
/// It ends [`cli::EXIT_OK`] for an accepted status it printed. It ends [`cli::EXIT_OPEN`] behind one line on
/// standard error where the file is absent, cannot be read or is refused (`status::Unstamped`'s words), where
/// the accepted status holds no part of the zone, and where standard output refused the report. It ends
/// [`cli::EXIT_CONFIG`] for a refused configuration.
pub fn sealed(config: &Path, field: Option<&Field>) -> u8 {
    let Some(service) = loaded(config) else {
        return cli::EXIT_CONFIG;
    };
    let zone = service.bounds().config().zone;
    let read = status::zone_part(service.state(), service.writer, service.status_key, zone);
    let part = match read {
        Ok(Some(part)) => part,
        Ok(None) => {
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
        Some(field) => format!("{}\n", field.of(&view)),
        None => format!("{view:#}\n"),
    };
    cli::reported(text.as_bytes(), cli::EXIT_OK, format_args!(""))
}

/// Runs `report` over the configuration at `config` and the host report file at `file`: reads the directory
/// file the configuration names, then the report file, an input file of at most the report's `MAX_LEN` bytes
/// at an absolute path, and prints the report its bytes hold as the JSON of `host_report::view`. The reader
/// takes the key the directory holds for the host in the report's header.
///
/// It ends [`cli::EXIT_OK`] for an accepted report it printed. It ends [`cli::EXIT_OPEN`] behind one line on
/// standard error, `report file <path>: <cause>`, for a file that is absent, cannot be read or that the reader
/// refuses, and where standard output refused the report. It ends [`cli::EXIT_CONFIG`] for a refused
/// configuration and for a directory file that its second read refuses.
pub fn report(config: &Path, file: &Path) -> u8 {
    let Some(service) = loaded(config) else {
        return cli::EXIT_CONFIG;
    };
    let listed = &service.bounds().config().directory;
    let directory = match directory::read(listed) {
        Ok(directory) => directory,
        Err(error) => {
            let refused = ConfigError::Directory(listed.clone(), error);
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
