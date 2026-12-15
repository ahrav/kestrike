//! Overriding a constant preserves its declaration position.

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Settings(Vec<(String, String)>);

impl Settings {
    /// `defaults` in their order, each value replaced at its place by the entry of `overrides`
    /// with its name; the entries of `overrides` that name no default follow in their own order.
    pub(super) fn overlaid(defaults: &[(&str, &str)], overrides: &Self) -> Self {
        let mut merged = Self::default();
        for &(name, value) in defaults {
            merged.insert(name.into(), value.into());
        }
        for (name, value) in overrides.entries() {
            merged.insert(name.clone(), value.clone());
        }
        merged
    }

    pub fn insert(&mut self, name: String, value: String) -> usize {
        if let Some(at) = self.0.iter().position(|(key, _)| *key == name) {
            self.0[at].1 = value;
            at
        } else {
            let at = self.0.len();
            self.0.push((name, value));
            at
        }
    }

    pub fn entries(&self) -> &[(String, String)] {
        &self.0
    }

    pub fn with_bound(mut self, bound: String) -> ProjectionSettings {
        let index = self.insert("BOUND".into(), bound);
        ProjectionSettings {
            settings: self,
            index,
        }
    }
}

/// The index identifies the BOUND entry even when other constants precede it.
#[derive(Clone, Debug)]
pub struct ProjectionSettings {
    settings: Settings,
    index: usize,
}

impl ProjectionSettings {
    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    pub fn bound(&self) -> &str {
        &self.settings.0[self.index].1
    }
}
