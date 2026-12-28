//! The three places of a profile's function name that hold the build it was recorded on, and the
//! carrying of a recorded name to another build.
//!
//! A name is a symbol of the compiler's v0 scheme, with the codegen unit ahead of it for a function
//! of local linkage: `kestrike.b43a560e8d493739-cgu.0;_RNv...`. A crate stands in a symbol as its
//! path, `Cs<hash>_<length><name>`, where the hash is base 62 digits. The places are the path of each
//! crate inside the symbol, the unit ahead of the symbol, and the path of the instantiating crate at
//! the end of a generic function's symbol. Later parts of a symbol point back at earlier ones by
//! byte position, so a crate's path is replaced only by one of the same length.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use super::text::{CALL_TARGETS, Profile, Record};

/// The crate whose functions the profile is recorded for.
pub const KERNEL: &str = "kestrike";

/// `crate_path` reads a crate's path at the start of `text` and returns its length and the crate's
/// name: `Cs`, base 62 digits, `_`, the name's length in decimal digits and the name.
fn crate_path(text: &str) -> Option<(usize, &str)> {
    let digits = text.strip_prefix("Cs")?;
    let hash = digits.find(|byte: char| !byte.is_ascii_alphanumeric())?;
    let counted = digits[hash..].strip_prefix('_')?;
    let width = counted.find(|byte: char| !byte.is_ascii_digit())?;
    let length: usize = counted[..width].parse().ok()?;
    let name = counted[width..].get(..length)?;
    (hash > 0).then_some((2 + hash + 1 + width + length, name))
}

/// `symbol` returns the symbol of `name`, behind the unit and its `;` where the name holds one.
pub fn symbol(name: &str) -> &str {
    name.split_once(';').map_or(name, |(_, symbol)| symbol)
}

/// `defining` returns the path and the name of the crate that the first path of `symbol` opens
/// with: the crate path behind `_R` and a run of the tags that open a path, which are `N` with its
/// namespace letter, `I`, and `M` or `X` with a disambiguator `s<digits>_` or none.
fn defining(symbol: &str) -> Option<(&str, &str)> {
    let mut path = symbol.strip_prefix("_R")?;
    loop {
        path = match path.as_bytes().first()? {
            b'N' => path.get(2..)?,
            b'I' => &path[1..],
            b'M' | b'X' => match path[1..].strip_prefix('s') {
                Some(digits) => digits.split_once('_')?.1,
                None => &path[1..],
            },
            _ => break,
        };
    }
    let (length, name) = crate_path(path)?;
    Some((&path[..length], name))
}

/// `ends` returns each byte position of `symbol` from which a crate's path runs to its end.
fn ends(symbol: &str) -> Vec<usize> {
    symbol
        .match_indices("Cs")
        .map(|(at, _)| at)
        .filter(|at| {
            crate_path(&symbol[*at..]).is_some_and(|(length, _)| at + length == symbol.len())
        })
        .collect()
}

/// What one build's names give of the three places.
pub struct Places {
    /// The path of each crate that defines a function under one path alone, by the crate's name.
    pub crates: BTreeMap<String, String>,
    /// Each crate path that ends a symbol.
    pub ends: BTreeSet<String>,
    /// Each name and hash of the build, by the name's symbol.
    pub held: HashMap<String, Vec<(String, u64)>>,
}

impl Places {
    pub fn new(profile: &Profile) -> Self {
        let mut paths: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        let mut places = Self {
            crates: BTreeMap::new(),
            ends: BTreeSet::new(),
            held: HashMap::new(),
        };
        for record in &profile.records {
            let symbol = symbol(&record.name);
            if let Some((path, name)) = defining(symbol) {
                paths.entry(name).or_default().insert(path);
            }
            for at in ends(symbol) {
                places.ends.insert(symbol[at..].to_owned());
            }
            let held = places.held.entry(symbol.to_owned()).or_default();
            held.push((record.name.clone(), record.hash));
        }
        for (name, paths) in paths {
            if let (Some(path), 1) = (paths.first(), paths.len()) {
                places.crates.insert(name.to_owned(), (*path).to_owned());
            }
        }
        places
    }

    /// `kernel` returns the path of [`KERNEL`], or the sentence for a build that defines no function
    /// of it or defines them under several paths; `of` names the build.
    pub fn kernel(&self, of: &str) -> Result<&str, String> {
        self.crates
            .get(KERNEL)
            .map(String::as_str)
            .ok_or_else(|| format!("{of} names no function of {KERNEL} under one crate hash"))
    }
}

/// The carrying of one recorded program's names to one build.
pub struct Carry<'a> {
    /// Each crate path of the program with the build's path of the same crate and length.
    crates: Vec<(&'a str, &'a str)>,
    to: &'a Places,
    /// Each pair of instantiating crates a carried name went through.
    pub instances: BTreeSet<(String, String)>,
}

impl<'a> Carry<'a> {
    /// `new` pairs the crate paths of `from` and `to` that differ.
    ///
    /// # Errors
    ///
    /// The two paths of [`KERNEL`] differ in length, or one side has none; `program` and `build`
    /// name the sides.
    pub fn new(
        from: &'a Places,
        to: &'a Places,
        program: &str,
        build: &str,
    ) -> Result<Self, String> {
        let (recorded, built) = (from.kernel(program)?, to.kernel(build)?);
        if recorded.len() != built.len() {
            return Err(format!(
                "the crate hash {recorded} of {program} and the crate hash {built} of {build} \
                 differ in length, and a name's later parts point back by position"
            ));
        }
        let crates = from.crates.iter().filter_map(|(name, path)| {
            let other = to.crates.get(name)?;
            (path != other && path.len() == other.len()).then_some((path.as_str(), other.as_str()))
        });
        Ok(Self {
            crates: crates.collect(),
            to,
            instances: BTreeSet::new(),
        })
    }

    /// `candidates` returns `symbol` with each paired crate path replaced, where the build holds
    /// that symbol. Where it holds none and a crate path ends the symbol, the function was
    /// instantiated in a crate that instantiates no such function in the build, and `candidates`
    /// returns the symbol with each crate path that ends a symbol of the build in that place, each
    /// with the pair of ending paths it stands for.
    fn candidates(&self, symbol: &str) -> Vec<(String, Option<(String, String)>)> {
        let mut replaced = symbol.to_owned();
        for (from, to) in &self.crates {
            replaced = replaced.replace(from, to);
        }
        if self.to.held.contains_key(&replaced) {
            return vec![(replaced, None)];
        }
        let mut found = Vec::new();
        for at in ends(&replaced) {
            for end in &self.to.ends {
                let pair = (replaced[at..].to_owned(), end.clone());
                found.push((format!("{}{end}", &replaced[..at]), Some(pair)));
            }
        }
        found
    }

    /// `carried` returns `record` under each name of the build whose symbol is a candidate of the
    /// record's and whose hash is the record's, with each call target that the build holds under
    /// its name there.
    pub fn carried(&mut self, record: &Record) -> Vec<Record> {
        let held = &self.to.held;
        let mut targets = record.kinds.clone();
        for (_, sites) in targets.iter_mut().filter(|(id, _)| *id == CALL_TARGETS) {
            for (target, _) in sites.iter_mut().flatten() {
                let mut candidates = self.candidates(symbol(target)).into_iter();
                let named = |(candidate, _)| Some(held.get(&candidate)?.first()?.0.clone());
                if let Some(name) = candidates.find_map(named) {
                    *target = name;
                }
            }
        }
        let mut carried = Vec::new();
        for (candidate, pair) in self.candidates(symbol(&record.name)) {
            for (name, hash) in held.get(&candidate).into_iter().flatten() {
                if *hash == record.hash {
                    self.instances.extend(pair.clone());
                    carried.push(Record {
                        name: name.clone(),
                        kinds: targets.clone(),
                        ..record.clone()
                    });
                }
            }
        }
        carried
    }
}
