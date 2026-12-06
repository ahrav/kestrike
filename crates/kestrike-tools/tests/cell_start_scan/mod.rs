//! The scan checks process starts in Rust sources under the cache crate's `cell/` directory. The
//! directory test passes when each recognized start follows a spawn guard binding in its own body
//! and the credited starts equal `CREDITED`. Credit reads the source's syntax alone.

mod planted;
mod rows;
mod scan;

use std::ffi::{CString, OsStr};
use std::fs::{self, DirBuilder};
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt, symlink};
use std::path::Path;

use scan::Start;

const LIMIT: usize = 4 << 20;

fn sources(directory: &Path, top: &Path, found: &mut Vec<(String, Start)>) -> Result<(), String> {
    let failed = |path: &Path, error: std::io::Error| format!("{}: {error}", path.display());
    let refused = |path: &Path, why: &str| format!("{}: {why}", path.display());
    let listed = std::fs::read_dir(directory).map_err(|error| failed(directory, error))?;
    let mut entries = Vec::new();
    for entry in listed {
        let entry = entry.map_err(|error| failed(directory, error))?;
        let kind = entry
            .file_type()
            .map_err(|error| failed(&entry.path(), error))?;
        entries.push((entry.path(), kind));
    }
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    for (path, kind) in entries {
        if kind.is_dir() {
            sources(&path, top, found)?;
        } else if !kind.is_file() {
            return Err(refused(&path, "the entry is no regular file"));
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            let Some(named) = path.strip_prefix(top).unwrap_or(&path).to_str() else {
                return Err(refused(&path, "the name is not UTF-8"));
            };
            let file = fs::File::open(&path).map_err(|error| failed(&path, error))?;
            let mut bytes = Vec::new();
            let read = file.take(LIMIT as u64 + 1).read_to_end(&mut bytes);
            read.map_err(|error| failed(&path, error))?;
            if bytes.len() > LIMIT {
                return Err(format!(
                    "{}: the file is longer than {LIMIT} bytes",
                    path.display()
                ));
            }
            let text = String::from_utf8(bytes);
            let text = text.map_err(|_| refused(&path, "stream did not contain valid UTF-8"))?;
            let read = scan::starts(&text).map_err(|error| format!("{named}:{error}"))?;
            found.extend(read.into_iter().map(|start| (named.to_owned(), start)));
        }
    }
    Ok(())
}

fn scanned(directory: &Path) -> Result<Vec<(String, Start)>, String> {
    let mut found = Vec::new();
    sources(directory, directory, &mut found)?;
    Ok(found)
}

fn verdict(found: &[(String, Start)]) -> (Vec<String>, Vec<String>) {
    let (credited, reported): (Vec<_>, Vec<_>) =
        found.iter().partition(|(_, start)| start.guard.is_some());
    let reported = reported
        .iter()
        .map(|(path, start)| format!("{path}:{}: {}", start.line, start.token));
    let credited = credited.iter().map(|(path, start)| {
        let guard = start.guard.as_deref().unwrap_or_default();
        format!("{path} {} {} {guard}", start.function, start.token)
    });
    (reported.collect(), credited.collect())
}

const CREDITED: [&str; 13] = [
    "binding/kinds_tests.rs an_exit_2_of_each_entry_ends_with_its_own_case_path_and_its_two_variables .output() _quiet",
    "binding/kinds_tests.rs an_exit_2_of_each_entry_ends_with_its_own_case_path_and_its_two_variables .status() _quiet",
    "binding_tests.rs a_link_or_a_fifo_at_the_mappings_name_is_refused_with_nothing_released .output() _quiet",
    "commands_tests.rs each_command_forwards_the_process_s_own_identity_to_its_guard .output() _quiet",
    "commands_tests.rs an_owner_whose_error_stream_is_a_full_device_reaches_its_hold_behind_an_unproven_stop .status() _quiet",
    "measure_steps_tests.rs a_reuse_is_refused_beside_a_live_node_of_its_name_or_an_unproven_stop_of_this_boot .output() _quiet",
    "owner_tests.rs a_store_cleanup_on_a_thread_with_a_descriptor_table_of_its_own_removes_the_store unshare _quiet",
    "tools.rs captured .spawn() quiet",
    "tools_tests.rs a_case_that_runs_a_child_passes_under_a_launcher_s_own_signal_state .spawn() quiet",
    "tools_tests.rs a_child_keeps_its_number_until_the_wait_behind_the_default_disposition .spawn() quiet",
    "tools_tests.rs the_wait_for_a_result_and_a_child_s_pause_each_last_their_bound .spawn() quiet",
    "tools_tests.rs a_tool_s_output_is_staged_while_the_command_s_thread_reads_its_clock .spawn() quiet",
    "units.rs ran .spawn() quiet",
];

#[test]
fn every_process_start_in_the_cell_s_sources_has_the_spawn_guard_ahead_of_it_in_its_function() {
    let cell = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../kestrike/src/storage/device/spdk/hardware_tests/cell");
    let found = scanned(&cell).unwrap_or_else(|error| panic!("{error}"));
    let (reported, credited) = verdict(&found);
    let unguarded = "each start needs a spawn guard bound ahead of it in its own body";
    assert_eq!(reported, Vec::<String>::new(), "{unguarded}");
    let changed = "the credited starts differ from CREDITED";
    assert_eq!(credited, CREDITED, "{changed}");
}

type Plant = fn(&Path) -> std::io::Result<String>;

fn bytes(case: &Path) -> std::io::Result<String> {
    fs::write(case.join("bytes.rs"), b"fn a() {}\xff\n")?;
    let path = case.join("bytes.rs").display().to_string();
    Ok(format!("{path}: stream did not contain valid UTF-8"))
}

fn link(case: &Path) -> std::io::Result<String> {
    symlink("a.rs", case.join("link.rs"))?;
    let path = case.join("link.rs").display().to_string();
    Ok(format!("{path}: the entry is no regular file"))
}

fn pipe(case: &Path) -> std::io::Result<String> {
    let path = case.join("pipe");
    let named = CString::new(path.as_os_str().as_bytes()).map_err(std::io::Error::other)?;
    // SAFETY: `named` is a NUL-terminated path that outlives the call.
    if unsafe { libc::mkfifo(named.as_ptr(), 0o600) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(format!("{}: the entry is no regular file", path.display()))
}

fn deep(case: &Path) -> std::io::Result<String> {
    DirBuilder::new().mode(0o700).create(case.join("empty"))?;
    DirBuilder::new().mode(0o700).create(case.join("inner"))?;
    symlink("../empty", case.join("inner/link"))?;
    let path = case.join("inner/link").display().to_string();
    Ok(format!("{path}: the entry is no regular file"))
}

fn unnamed(case: &Path) -> std::io::Result<String> {
    let path = case.join(OsStr::from_bytes(b"\xff.rs"));
    fs::write(&path, "fn a() {}\n")?;
    Ok(format!("{}: the name is not UTF-8", path.display()))
}

fn long(case: &Path) -> std::io::Result<String> {
    fs::write(case.join("at.rs"), " ".repeat(LIMIT))?;
    fs::write(case.join("over.rs"), " ".repeat(LIMIT) + "é")?;
    let path = case.join("over.rs").display().to_string();
    Ok(format!("{path}: the file is longer than {LIMIT} bytes"))
}

fn shut(case: &Path) -> std::io::Result<String> {
    DirBuilder::new().mode(0o300).create(case.join("shut"))?;
    let path = case.join("shut").display().to_string();
    Ok(format!("{path}: Permission denied"))
}

fn nested(case: &Path) -> std::io::Result<String> {
    DirBuilder::new().mode(0o700).create(case.join("inner"))?;
    fs::write(case.join("inner/broken.rs"), "fn a() {\n    let = 1;\n}\n")?;
    Ok("inner/broken.rs:2:9: expected one of: identifier, `::`".to_owned())
}

pub fn refused_entries() -> Vec<String> {
    let root = crate::scratch_support::scratch_root();
    let top = crate::pre_push_checks::push::fresh(root, "cell-start-scan-");
    let plants: [(&str, Plant); 8] = [
        ("bytes", bytes),
        ("link", link),
        ("pipe", pipe),
        ("nested", nested),
        ("deep", deep),
        ("shut", shut),
        ("unnamed", unnamed),
        ("long", long),
    ];
    let mut failed = Vec::new();
    // SAFETY: `geteuid` takes no argument and always succeeds.
    // `shut` runs only for nonzero effective UIDs because UID 0 can bypass directory read permissions.
    let listed_anyway = unsafe { libc::geteuid() } == 0;
    for (named, plant) in plants
        .into_iter()
        .filter(|(named, _)| *named != "shut" || !listed_anyway)
    {
        let case = top.join(named);
        let made = DirBuilder::new().mode(0o700).create(&case);
        let written = made.and_then(|()| fs::write(case.join("a.rs"), "fn a() {}\n"));
        let expected = written.and_then(|()| plant(&case));
        let read = scanned(&case).err();
        fs::set_permissions(case.join("shut"), fs::Permissions::from_mode(0o700)).ok();
        let refused = |error: &String| {
            expected
                .as_ref()
                .is_ok_and(|start| error.starts_with(start))
        };
        if !read.as_ref().is_some_and(refused) {
            failed.push(format!(
                "refused entry {named}: read {read:?}, expected {expected:?}"
            ));
        }
    }
    failed.extend(verdicts(&top.join("verdict")));
    if let Err(error) = fs::remove_dir_all(&top) {
        failed.push(format!("{}: {error}", top.display()));
    }
    failed
}

fn verdicts(case: &Path) -> Vec<String> {
    let guarded = "fn f() {\n    let g = spawn_quiet();\n    c.status();\n}\n";
    let made = DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(case.join("inner"));
    let written = made.and_then(|()| fs::write(case.join("inner/a.rs"), guarded));
    let read = |case: &Path| scanned(case).map(|found| verdict(&found));
    let before = written
        .map_err(|error| error.to_string())
        .and_then(|()| read(case));
    let added = fs::write(case.join("inner/b.rs"), "fn h() {\n    c.output();\n}\n");
    let after = added
        .map_err(|error| error.to_string())
        .and_then(|()| read(case));
    let credited = vec!["inner/a.rs f .status() g".to_owned()];
    let mut failed = Vec::new();
    if before != Ok((Vec::new(), credited.clone())) {
        failed.push(format!("verdict of a guarded tree: {before:?}"));
    }
    if after != Ok((vec!["inner/b.rs:2: .output()".to_owned()], credited)) {
        failed.push(format!(
            "verdict of a tree with an unguarded start: {after:?}"
        ));
    }
    failed
}
