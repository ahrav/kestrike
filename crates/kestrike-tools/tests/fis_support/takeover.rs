pub(crate) fn takeover_free<'c>(calls: impl IntoIterator<Item = &'c str>) -> bool {
    calls
        .into_iter()
        .filter(|call| !call.starts_with("fis "))
        .all(|call| call == "ec2 describe-volumes" || call == "ec2 describe-volume-status")
}
