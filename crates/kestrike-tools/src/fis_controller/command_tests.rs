use super::{HELP_ROW, SHARED_OPTIONS, WORDS};
use crate::args::Kind;

#[test]
fn each_word_s_help_names_the_options_its_table_takes() {
    for (word, _, table, usage, options) in WORDS {
        let help = format!("{SHARED_OPTIONS}{options}");
        let rows: Vec<&str> = help
            .lines()
            .filter(|line| line.starts_with("  -"))
            .map(|line| {
                let name = line.trim_start().split(' ').next();
                name.expect("a row names an option").trim_end_matches(',')
            })
            .collect();
        let first: Vec<&str> = table.iter().map(|row| row.names[0]).collect();
        assert_eq!(rows, first, "{word}: the help's rows in the table's order");
        for row in table {
            let shown = match row.kind {
                Kind::Help => {
                    assert_eq!(row.names, HELP_ROW.names);
                    assert!(help.contains("  -h, --help  "), "{word}");
                    "[-h]".to_owned()
                }
                Kind::Value { required, .. } => {
                    let [name] = row.names else {
                        panic!("{word}: a value option has one name: {:?}", row.names);
                    };
                    let label = name
                        .trim_start_matches('-')
                        .replace('-', "_")
                        .to_uppercase();
                    assert!(
                        help.contains(&format!("  {name} {label}\n")),
                        "{word}: {name}"
                    );
                    if required {
                        format!(" {name} {label}")
                    } else {
                        format!(" [{name} {label}]")
                    }
                }
                other => panic!("{word}: an option of another kind: {other:?}"),
            };
            assert!(usage.contains(&shown), "{word}: the usage holds {shown}");
        }
    }
}
