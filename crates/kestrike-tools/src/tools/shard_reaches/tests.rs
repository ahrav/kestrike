//! A source check holds the reach projection apart from the store codec and the first reader's executable.

use std::{fs, path::Path};

use crate::rust_tokens::{self, Kind};

#[test]
fn the_reader_has_no_store_crate_or_external_decoder() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tools/shard_reaches");
    let mut dirs = vec![root.clone()];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                dirs.push(path);
            } else if path.extension().is_some_and(|ext| ext == "rs")
                && path != root.join("tests.rs")
            {
                let source = fs::read_to_string(&path).unwrap();
                let tokens = rust_tokens::read(&source).unwrap();
                for token in tokens.entries() {
                    let word = &source[token.range()];
                    match token.kind() {
                        Kind::Ident { .. } => assert!(
                            !matches!(
                                word.trim_start_matches("r#"),
                                "kestrike" | "include" | "Command"
                            ),
                            "{path:?}: {word} can import or run another reader"
                        ),
                        Kind::Literal { .. } => assert!(
                            !word.contains("kestrike-record") && !word.contains("/kestrike/"),
                            "{path:?}: {word}"
                        ),
                        _ => (),
                    }
                }
            }
        }
    }
}
