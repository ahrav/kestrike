//! The takeover check over a call log's lines, each a service, a space and a verb.

/// Whether every call outside `fis` is `ec2 describe-volumes` or `ec2 describe-volume-status`.
pub(crate) fn takeover_free<'c>(calls: impl IntoIterator<Item = &'c str>) -> bool {
    calls
        .into_iter()
        .filter(|call| !call.starts_with("fis "))
        .all(|call| call == "ec2 describe-volumes" || call == "ec2 describe-volume-status")
}
