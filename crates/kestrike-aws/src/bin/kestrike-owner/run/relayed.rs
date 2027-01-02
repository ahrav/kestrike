use std::sync::mpsc;

use kestrike::bind::supervise::frames::{Ends, Relayed, finish_each, relay_each};
use kestrike::native::Handoff;

use super::lines::said;

pub(crate) fn relayed<T>(
    owners: &[Relayed<'_>],
    status: Option<&Ends>,
    err: &Handoff,
    run: impl FnOnce() -> T,
) -> T {
    let Some(ends) = status else {
        return run();
    };
    let ran = std::thread::scope(|scope| {
        let (publishing, published) = mpsc::channel();
        let relay = std::thread::Builder::new().name("owner-statuses".to_owned());
        let started = relay.spawn_scoped(scope, move || {
            relay_each(owners, ends, published, &mut |refused| said(err, refused));
        });
        if let Err(error) = started {
            said(
                err,
                format_args!("the status relay did not start and relays nothing: {error}"),
            );
        }
        let ran = run();
        drop(publishing);
        ran
    });
    for (owner, error) in finish_each(owners, ends) {
        let range = owners[owner].named.volume;
        said(
            err,
            format_args!(
                "owner {owner}: the status pipe did not take the last status of range {}: {error}",
                range.as_str()
            ),
        );
    }
    ran
}
