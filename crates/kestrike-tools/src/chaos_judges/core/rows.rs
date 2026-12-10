//! A scenario row selects the profiles to sweep and the counts each profile receives.

pub const COUNT_PREFIX: &str = "count_";
/// `LOAD_KEYS` lists the scenario's timing, scaling, profile-selection and worker parameters in code
/// point order.
pub const LOAD_KEYS: [&str; 5] = ["batch_s", "for_s", "multiple", "reference", "workers"];

pub fn is_name(text: &str) -> bool {
    let plain = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit();
    text.split('-')
        .all(|group| !group.is_empty() && group.bytes().all(plain))
}

pub fn is_count_key(text: &str) -> bool {
    let plain = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_';
    !text.is_empty() && text.bytes().all(plain)
}

pub fn distinct(profiles: &[String]) -> Vec<String> {
    let mut kept: Vec<String> = Vec::new();
    for profile in profiles {
        if !kept.contains(profile) {
            kept.push(profile.clone());
        }
    }
    kept
}
