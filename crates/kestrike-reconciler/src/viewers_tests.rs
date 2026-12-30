use serde_json::json;

use super::reread;
use crate::config::load_unguarded;
use crate::directory;
use crate::fixture::Scratch;

/// The second read of the directory file holds it to the configuration's zone, as the loader's read does. The
/// service is loaded over the fixture's files, zone 1 in both; behind the load the directory file is replaced
/// by the fixture's own listing under zone 2, which is a valid directory file in itself. The second read
/// refuses it with the loader's line for a directory of another zone. A second read that took any valid
/// listing would give this one's keys.
#[test]
fn the_second_read_refuses_a_valid_directory_of_another_zone_put_there_behind_the_load() {
    let scratch = Scratch::new("viewers-rezoned");
    let config = scratch.config(|_| {});
    let service = load_unguarded(&config).unwrap_or_else(|error| panic!("{error}"));
    assert!(reread(&service).is_ok(), "the file the loader read");
    let path = scratch.directory(|directory| directory["zone"] = json!(2));
    let rezoned = directory::read(&path).unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(rezoned.zone().0, 2, "a valid listing of zone 2");
    let Err(refused) = reread(&service) else {
        panic!("the second read took a listing of another zone");
    };
    assert_eq!(
        refused.to_string(),
        format!(
            "directory file: {}: zone 2, the configuration's zone is 1",
            path.display()
        )
    );
}
