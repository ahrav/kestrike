use std::fs;

use super::{
    EARLIER, Held, RUN, both, conclude, ended, lines, names, opened, partial, passed, put, remove,
    state,
};

#[test]
fn another_entry_at_the_partial_s_name_at_the_concluded_line_is_left_there_and_the_receipt_keeps_its_bytes()
 {
    const OTHER: &str = "a file another writer put at the partial receipt's name\n";
    let state = state("partial-name-replaced");
    let path = state.join("receipt");
    let other = state.join("other");
    let lock = Held::acquire(&state).unwrap();
    fs::write(&path, EARLIER).unwrap();
    fs::write(&other, OTHER).unwrap();
    let mut receipt = opened(&path, &lock);
    put(&mut receipt, RUN).unwrap();
    fs::rename(&other, partial(&path)).unwrap();
    let concluded = conclude(&mut receipt).map_err(|error| error.raw_os_error());
    ended(receipt);
    let left = both(&path);
    drop(lock);
    remove(&state);
    assert_eq!(concluded, Err(Some(libc::ESTALE)), "the concluded line");
    assert_eq!(
        left,
        (Some(EARLIER.to_owned()), Some(OTHER.to_owned())),
        "(the receipt, the entry at the partial receipt's name)"
    );
}

#[test]
fn a_receipt_directory_that_another_replaces_behind_the_first_line_fails_the_concluded_line_and_renames_nothing()
 {
    let state = state("partial-directory-moved-late");
    let (held, aside) = (state.join("receipts"), state.join("receipts-aside"));
    fs::create_dir(&held).unwrap();
    let path = held.join("receipt");
    fs::write(&path, EARLIER).unwrap();
    let lock = Held::acquire(&state).unwrap();
    let mut receipt = opened(&path, &lock);
    put(&mut receipt, RUN).unwrap();
    fs::rename(&held, &aside).unwrap();
    fs::create_dir(&held).unwrap();
    let concluded = conclude(&mut receipt).map_err(|error| error.raw_os_error());
    ended(receipt);
    let moved = aside.join("receipt");
    let left = (names(&aside), names(&held), both(&moved));
    drop(lock);
    fs::remove_dir_all(&aside).unwrap();
    fs::remove_dir(&held).unwrap();
    remove(&state);
    assert_eq!(concluded, Err(Some(libc::ESTALE)), "the concluded line");
    assert_eq!(
        left,
        (
            vec!["receipt".into(), "receipt.partial".into()],
            Vec::new(),
            (Some(EARLIER.to_owned()), Some(lines(&[RUN, &passed()])))
        ),
        "(the entries of the directory the run opened, the entries of the one at its path, the receipt and \
         the partial receipt of the directory the run opened)"
    );
}
