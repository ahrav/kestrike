//! The carrying of a recording's functions to the builds that take the profile.
//!
//! The profile holds a recorded function under each name of a build that has its symbol with the
//! same shape hash ([`super::names`]), with the counts of the records that meet in one name added.
//! A recorded function that no build names so is left out and counted.

use std::collections::BTreeMap;

use kestrike_tools::json::Object;

use super::names::{Carry, Places};
use super::text::{Profile, Record};

/// One recorded program: the members the record keeps, the program's name and its profile.
pub struct Program {
    pub stated: Object,
    pub name: String,
    pub profile: Profile,
}

/// One build that takes the profile: the file names of its programs and its names.
pub struct Build {
    pub programs: Vec<String>,
    pub places: Places,
}

/// What one program's names gave one build: the count of functions with counts that the build
/// names, the count it leaves out, and each pair of instantiating crates a name went through.
pub struct Carried {
    pub program: String,
    pub from: String,
    pub functions: usize,
    pub left: usize,
    pub instances: Vec<(String, String)>,
}

/// `carried` returns the profile that holds each function with counts of `programs` under each name
/// of `builds` that has its symbol and hash, the counts added where records meet in one name, and
/// for each build what each program gave it. A name that several builds hold takes a program's
/// record once.
///
/// # Errors
///
/// The profiles' headers differ, a program or a build names no function of the kernel crate under
/// one hash, a program's hash of that crate differs in length from a build's, or two records of
/// one name and hash differ in shape.
pub fn carried(
    programs: &[Program],
    builds: &[Build],
) -> Result<(Profile, Vec<Vec<Carried>>), String> {
    let header = programs
        .first()
        .map(|program| program.profile.header.clone());
    if programs
        .iter()
        .any(|program| Some(&program.profile.header) != header.as_ref())
    {
        return Err("the programs' profiles differ in their header lines".to_owned());
    }
    let mut merged: BTreeMap<(String, u64), Record> = BTreeMap::new();
    let mut given: Vec<Vec<Carried>> = builds.iter().map(|_| Vec::new()).collect();
    for program in programs {
        let from = Places::new(&program.profile);
        let mut carries = Vec::new();
        for build in builds {
            let built = build.programs.join(" and ");
            carries.push((
                Carry::new(&from, &build.places, &program.name, &built)?,
                0,
                0,
            ));
        }
        for record in program
            .profile
            .records
            .iter()
            .filter(|record| record.count() > 0)
        {
            let mut named = BTreeMap::new();
            for (carry, functions, left) in &mut carries {
                let carried = carry.carried(record);
                *(if carried.is_empty() { left } else { functions }) += 1;
                named.extend(
                    carried
                        .into_iter()
                        .map(|record| (record.name.clone(), record)),
                );
            }
            for (name, record) in named {
                match merged.get_mut(&(name.clone(), record.hash)) {
                    Some(sum) => sum.add(&record)?,
                    None => drop(merged.insert((name, record.hash), record)),
                }
            }
        }
        for ((carry, functions, left), given) in carries.into_iter().zip(&mut given) {
            given.push(Carried {
                program: program.name.clone(),
                from: from.kernel(&program.name)?.to_owned(),
                functions,
                left,
                instances: carry.instances.into_iter().collect(),
            });
        }
    }
    let profile = Profile {
        header: header.unwrap_or_default(),
        records: merged.into_values().collect(),
    };
    Ok((profile, given))
}
