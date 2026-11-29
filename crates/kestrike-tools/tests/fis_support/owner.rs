//! The one-owner check over a launch log's lines, each a lane profile, a slash and a role.

/// Whether the episode launched exactly one case, under `lane_profile` in the role `owner`.
pub(crate) fn one_owner_case<'l>(
    launches: impl IntoIterator<Item = &'l str>,
    lane_profile: &str,
) -> bool {
    let launches: Vec<&str> = launches.into_iter().collect();
    launches == [format!("{lane_profile}/owner")]
}
