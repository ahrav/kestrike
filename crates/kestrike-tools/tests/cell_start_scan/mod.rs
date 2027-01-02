//! The scan checks process starts in Rust sources under the cache crate's `cell/` directory. The
//! directory test passes when each recognized start has its credit, from a live spawn guard in the
//! same body or from the cache crate's spawner, and the credited starts equal `CREDITED`. The scan
//! assigns credit from syntax alone. The spawner takes the spawn guard in its own body, so the scan
//! reports a call of the spawner under a live guard of its caller. If a source's sole item is a
//! macro call with zero outer attributes and a path ending in `head_form`, the scan reads the
//! call's tokens as items. The two definition cases check by syntax alone that the head form's `head_form!` in `binding.rs`
//! expands to its call's tokens and that the start form's in `binding_start.rs` expands to nothing.

mod library;
mod planted;
mod rows;
mod scan;

use std::ffi::{CString, OsStr};
use std::fs::{self, DirBuilder};
use std::io::{ErrorKind, Read};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use proc_macro2::{Delimiter, Ident, LineColumn, TokenStream, TokenTree};
use scan::Start;
use syn::ext::IdentExt;
use syn::visit::{self, Visit};

const LIMIT: usize = 4 << 20;
const FORMS: [&str; 2] = ["binding.rs", "binding_start.rs"];

fn library() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../kestrike/src")
}

/// The cell's directory, relative to the library's sources.
const CELL: &str = "storage/device/spdk/hardware_tests/cell/";

fn cell() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../kestrike/src/storage/device/spdk/hardware_tests/cell")
}

fn source(path: &Path) -> Result<String, String> {
    let failed = |error: std::io::Error| format!("{}: {error}", path.display());
    let refused = |why: &str| format!("{}: {why}", path.display());
    if !fs::symlink_metadata(path).map_err(failed)?.is_file() {
        return Err(refused("the entry is no regular file"));
    }
    let Some(bytes) = capped(opened(path)?).map_err(failed)? else {
        return Err(refused("the file is longer than 4 MiB"));
    };
    String::from_utf8(bytes).map_err(|_| refused("stream did not contain valid UTF-8"))
}

/// If a symlink or FIFO replaces the checked entry before `open`, `O_NOFOLLOW` rejects the symlink
/// and `O_NONBLOCK` prevents a wait for a FIFO writer. `O_NOCTTY` preserves the process's
/// controlling-terminal state when a terminal replaces the entry.
fn opened(path: &Path) -> Result<fs::File, String> {
    let failed = |error: std::io::Error| format!("{}: {error}", path.display());
    let refused = || format!("{}: the entry is no regular file", path.display());
    let mut options = fs::OpenOptions::new();
    options
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY);
    let file = match options.open(path) {
        Err(error) if error.raw_os_error() == Some(libc::ELOOP) => return Err(refused()),
        opened => opened.map_err(failed)?,
    };
    if !file.metadata().map_err(failed)?.is_file() {
        return Err(refused());
    }
    Ok(file)
}

/// `capped` reads one extra byte to distinguish EOF at [`LIMIT`] from oversized input.
fn capped(input: impl Read) -> std::io::Result<Option<Vec<u8>>> {
    let mut bytes = Vec::new();
    input.take(LIMIT as u64 + 1).read_to_end(&mut bytes)?;
    Ok((bytes.len() <= LIMIT).then_some(bytes))
}

type Each<'a> = dyn FnMut(&str, &str) -> Result<(), String> + 'a;

fn walk(directory: &Path, top: &Path, each: &mut Each<'_>) -> Result<(), String> {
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
        let Some(named) = path.strip_prefix(top).unwrap_or(&path).to_str() else {
            return Err(refused(&path, "the name is not UTF-8"));
        };
        if kind.is_dir() {
            walk(&path, top, each)?;
        } else if !kind.is_file() {
            return Err(refused(&path, "the entry is no regular file"));
        } else if path.as_os_str().as_bytes().ends_with(b".rs") {
            each(named, &source(&path)?)?;
        }
    }
    Ok(())
}

fn scanned(directory: &Path) -> Result<Vec<(String, Start)>, String> {
    let mut found = Vec::new();
    walk(directory, directory, &mut |named, text| {
        let read = match FORMS.contains(&named) {
            true => scan::form_starts(text),
            false => scan::starts(text),
        };
        let read = read.map_err(|error| format!("{named}:{error}"))?;
        found.extend(read.into_iter().map(|start| (named.to_owned(), start)));
        Ok(())
    })?;
    Ok(found)
}

fn verdict(found: &[(String, Start)], expected: &[&str]) -> Result<(), String> {
    let (mut reported, mut credited) = (Vec::new(), Vec::new());
    for (path, start) in found {
        let (function, token) = (&start.function, &start.token);
        match &start.credit {
            Some(credit) => credited.push(format!("{path} {function} {token} {credit}")),
            None => reported.push(format!("{path}:{}: {token}", start.line)),
        }
    }
    if !reported.is_empty() {
        return Err(format!("starts no guard credits: {reported:?}"));
    }
    if credited != expected {
        return Err(format!(
            "credited starts differ from CREDITED: {credited:?}"
        ));
    }
    Ok(())
}

const CREDITED: &[&str] = &[
    "arrival_tests.rs a_phase_s_end_joins_the_checker_ahead_of_the_return_of_its_buffers run crate::exact_child",
    "binding/held_log_tests.rs a_latch_set_between_a_hold_s_read_and_its_install_gives_no_hold run crate::exact_child",
    "binding/held_log_tests.rs a_hold_begins_under_the_set_latch_once_a_hold_has_installed_the_callback run crate::exact_child",
    "binding/held_log_tests.rs the_drain_ends_an_unterminated_last_line_ahead_of_its_count_and_empties_the_buffer_on_a_refused_write run crate::exact_child",
    "binding/held_log_tests.rs the_stop_mark_s_hold_writes_the_held_lines_aside_while_it_writes_the_mark_again run crate::exact_child",
    "binding/held_log_tests.rs a_second_thread_s_hold_is_refused_under_a_live_hold_that_keeps_the_lines_of_both_threads run crate::exact_child",
    "binding/kinds_tests.rs a_start_that_holds_no_record_of_its_bind_releases_nothing_and_leaves_a_replacement_standing spawn crate::exact_child",
    "binding.rs spawned .spawn() _quiet",
    "binding.rs unshared unshare _quiet",
    "binding_start.rs spawned .spawn() _quiet",
    "binding_start.rs unshared unshare _quiet",
    "binding_tests.rs in_namespaces spawn_under crate::exact_child",
    "device_tests.rs a_build_scratch_walk_holds_one_descriptor_a_level_of_its_tree run crate::exact_child",
    "device_tests.rs a_writer_through_with_state_whose_root_number_names_another_directory_writes_nothing run crate::exact_child",
    "device_tests.rs a_statx_answer_that_writes_no_record_reads_invalid_data_through_the_real_reader run crate::exact_child",
    "device_tests.rs a_start_with_no_iommu_waits_on_no_fifo_at_a_file_of_its_roads run crate::exact_child",
    "device_tests.rs a_bind_step_that_refuses_parks_the_start_only_where_it_kept_its_controller run crate::exact_child",
    "device_tests.rs the_owner_s_stop_under_a_retained_registration_error_s_latch_keeps_the_environment_the_arena_and_the_lock run crate::exact_child",
    "gate_tests.rs is_child run crate::exact_child",
    "gate_tests.rs supervised spawn crate::exact_child",
    "measure_steps_tests.rs a_sysfs_read_holds_its_root_open_across_the_comparison_of_the_mounts run crate::exact_child",
    "measure_steps_tests.rs a_sysfs_read_opens_no_fifo_at_the_attribute_s_path_and_releases_no_writer_that_waits_on_it run crate::exact_child",
    "measure_steps_tests.rs a_sysfs_read_opens_no_fifo_at_its_root_s_path_and_waits_in_no_open_for_a_writer run crate::exact_child",
    "owner_tests.rs clean_stops_of_two_processes_draw_nonces_that_differ_and_are_not_zero spawn crate::exact_child",
    "phases_tests.rs a_gate_whose_first_thread_fails_to_start_returns_while_a_peer_holds_go_and_leaves_go_open run crate::exact_child",
    "phases_tests.rs a_later_read_of_go_takes_the_first_read_s_buffer_and_a_refused_buffer_takes_no_byte run crate::exact_child",
    "tools_tests.rs in_a_child_this_process_reaps run crate::exact_child",
    "tools_tests.rs told_by_a_child_this_process_reaps spawn crate::exact_child",
    "tools_tests.rs the_case_launcher_scrubs_an_inherited_case_marker spawn crate::exact_child",
    "tools_tests.rs each_child_executes_beside_threads_of_atomic_operations run crate::exact_child",
    "tools_tests.rs each_child_executes_beside_threads_of_atomic_operations spawn_under crate::exact_child",
    "tools_tests.rs ended_by spawn crate::exact_child",
];

#[test]
fn every_process_start_in_the_cell_s_sources_has_the_spawn_guard_ahead_of_it_in_its_function() {
    let found = scanned(&cell()).unwrap_or_else(|error| panic!("{error}"));
    verdict(&found, CREDITED).unwrap_or_else(|error| panic!("{error}"));
}

fn definition(text: &str) -> Result<String, String> {
    let (tokens, file) = scan::parsed(text).map_err(|error| error.to_string())?;
    let all = defines(tokens);
    let defined = file.items.iter().filter_map(|item| match item {
        syn::Item::Macro(item)
            if item.mac.path.is_ident("macro_rules")
                && item
                    .ident
                    .as_ref()
                    .is_some_and(|ident| ident.unraw() == "head_form") =>
        {
            Some(item)
        }
        _ => None,
    });
    let defined: Vec<&syn::ItemMacro> = defined.collect();
    let [item] = defined.as_slice() else {
        return Err(format!("{} definitions of head_form", defined.len()));
    };
    if all != 1 {
        return Err(format!("{all} token sequences {SEQUENCES} at any depth"));
    }
    let held = |attr: &syn::Attribute| {
        attr.path().is_ident("doc")
            || (attr.path().is_ident("cfg")
                && attr
                    .meta
                    .require_list()
                    .is_ok_and(|list| list.tokens.to_string() == "test"))
    };
    if !item.attrs.iter().all(held) {
        return Err(
            "head_form is defined under an attribute other than a doc comment or cfg(test)"
                .to_owned(),
        );
    }
    Ok(item.mac.tokens.to_string())
}

const SEQUENCES: &str = "`macro_rules ! head_form` or `as head_form`";

/// `defines` counts [`SEQUENCES`] at any depth, so a cast `value as head_form` counts as a match.
fn defines(tokens: TokenStream) -> usize {
    let trees: Vec<TokenTree> = tokens.into_iter().collect();
    let named = |tree: &TokenTree, word: &str| match tree {
        TokenTree::Ident(ident) => ident.unraw() == word,
        _ => false,
    };
    let bang = |tree: &TokenTree| matches!(tree, TokenTree::Punct(sign) if sign.as_char() == '!');
    let defined = trees.windows(3).filter(|three| {
        named(&three[0], "macro_rules") && bang(&three[1]) && named(&three[2], "head_form")
    });
    let renamed = trees
        .windows(2)
        .filter(|two| named(&two[0], "as") && named(&two[1], "head_form"));
    let inner = trees.iter().map(|tree| match tree {
        TokenTree::Group(group) => defines(group.stream()),
        _ => 0,
    });
    defined.count() + renamed.count() + inner.sum::<usize>()
}

/// `defining` returns the names of sources under `directory` whose tokens contain a definition or
/// rename of `head_form`.
fn defining(directory: &Path) -> Result<Vec<String>, String> {
    let mut found = Vec::new();
    walk(directory, directory, &mut |named, text| {
        let (tokens, _) = scan::parsed(text).map_err(|error| format!("{named}: {error}"))?;
        if defines(tokens) > 0 {
            found.push(named.to_owned());
        }
        Ok(())
    })?;
    Ok(found)
}

#[test]
fn the_head_form_s_macro_expands_to_its_call_s_tokens_and_the_start_form_s_to_none() {
    let read = |name: &str| source(&cell().join(name)).unwrap_or_else(|error| panic!("{error}"));
    let tokens = |text: &str| {
        let tokens = text.parse::<TokenStream>();
        tokens.unwrap_or_else(|error| panic!("{error}")).to_string()
    };
    let arm = tokens("($($tokens:tt)*) => { $($tokens)* };");
    assert_eq!(definition(&read("binding.rs")), Ok(arm.clone()));
    assert_eq!(definition(rows::HEAD_FORM), Ok(arm));
    let start = tokens("($($tokens:tt)*) => {};");
    assert_eq!(definition(&read("binding_start.rs")), Ok(start));
    let mut failed = Vec::new();
    for (row, (held, planted, expected)) in rows::HEAD_FORM_PLANTS.into_iter().enumerate() {
        let planted = rows::HEAD_FORM.replacen(held, planted, 1);
        let expected = expected.map(tokens).map_err(str::to_owned);
        let read = definition(&planted);
        if planted == rows::HEAD_FORM || read != expected {
            let row = row + 1;
            failed.push(format!("plant {row}: read {read:?}, expected {expected:?}"));
        }
    }
    assert_eq!(failed, Vec::<String>::new());
}

#[test]
fn the_cell_defines_a_head_form_macro_in_its_two_binding_files_alone_at_any_depth() {
    let defined = defining(&cell()).unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(defined, FORMS);
    let top =
        crate::pre_push_checks::push::fresh(crate::scratch_support::scratch_root(), "head-form-");
    let failed =
        |name: &str, error: std::io::Error| format!("{}: {error}", top.join(name).display());
    let write = |name: &str, text: &str| {
        fs::write(top.join(name), text).map_err(|error| failed(name, error))
    };
    let made = DirBuilder::new().mode(0o700).create(top.join("inner"));
    let made = made.map_err(|error| failed("inner", error));
    let mut plants = rows::DEFINING.iter();
    let written = made.and_then(|()| plants.try_for_each(|(name, text, _)| write(name, text)));
    let planted = written.clone().and_then(|()| defining(&top));
    let unread = rows::UNREAD.map(|(name, text, refusal)| {
        let read = written.clone().and_then(|()| write(name, text));
        let read = read.and_then(|()| defining(&top));
        let removed = fs::remove_file(top.join(name)).map_err(|error| failed(name, error));
        (name, refusal, removed.and(read))
    });
    let link = top.join("inner/link.rs");
    let linked = written.and_then(|()| {
        symlink("nested.rs", &link).map_err(|error| failed("inner/link.rs", error))?;
        defining(&top)
    });
    let absent = defining(&top.join("absent"));
    fs::remove_dir_all(&top).unwrap_or_else(|error| panic!("{}: {error}", top.display()));
    let listed = rows::DEFINING.iter().filter(|row| row.2);
    let listed: Vec<String> = listed.map(|row| row.0.to_owned()).collect();
    assert_eq!(planted, Ok(listed));
    for (name, refusal, read) in unread {
        assert_eq!(read, Err(format!("{name}: {refusal}")));
    }
    let refused = format!("{}: the entry is no regular file", link.display());
    assert_eq!(linked, Err(refused));
    let missing = format!("{}: ", top.join("absent").display());
    let named = |error: &String| error.starts_with(&missing);
    assert!(absent.as_ref().is_err_and(named), "{absent:?}");
}

#[derive(Default)]
struct Through {
    function: String,
    quiet: bool,
    blocks: usize,
    module: bool,
    rebound: bool,
    paths: Vec<String>,
}

#[derive(Default)]
struct Rebound {
    named: Vec<LineColumn>,
    forwarded: Vec<LineColumn>,
    globbed: bool,
}

/// `forwarded` returns `None` for a first argument spelled `r#quiet` because it compares path
/// segments by raw spelling.
fn forwarded(call: &syn::ExprCall) -> Option<&Ident> {
    let syn::Expr::Path(first) = call.args.first()? else {
        return None;
    };
    let steps = first
        .path
        .segments
        .iter()
        .map(|step| step.ident.to_string());
    let steps: Vec<String> = steps.collect();
    let plain = first.qself.is_none() && first.path.leading_colon.is_none();
    let named = matches!(steps.join("::").as_str(), "quiet" | "self::quiet");
    let last = first.path.segments.last().map(|step| &step.ident);
    last.filter(|_| plain && named)
}

impl<'ast> Visit<'ast> for Rebound {
    fn visit_ident(&mut self, ident: &'ast Ident) {
        if ident.unraw() == "quiet" {
            self.named.push(ident.span().start());
        }
    }

    fn visit_token_stream(&mut self, tokens: &'ast TokenStream) {
        let mut found = Vec::new();
        scan::idents(tokens.clone(), &mut found);
        found.iter().for_each(|ident| self.visit_ident(ident));
    }

    fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
        self.forwarded
            .extend(forwarded(call).map(|first| first.span().start()));
        visit::visit_expr_call(self, call);
    }

    fn visit_use_glob(&mut self, _: &'ast syn::UseGlob) {
        self.globbed = true;
    }
}

fn tree(used: &syn::UseTree) -> String {
    match used {
        syn::UseTree::Path(path) => format!("{}::{}", path.ident, tree(&path.tree)),
        syn::UseTree::Name(leaf) => leaf.ident.to_string(),
        syn::UseTree::Rename(leaf) => format!("{} as {}", leaf.ident, leaf.rename),
        syn::UseTree::Glob(_) => "*".to_owned(),
        syn::UseTree::Group(group) => {
            let items: Vec<String> = group.items.iter().map(tree).collect();
            format!("{{{}}}", items.join(", "))
        }
    }
}

fn through(word: &str) -> bool {
    matches!(word, "child" | "kept_threads" | "spawn_quiet")
}

fn unrawed(path: &syn::Path) -> Vec<String> {
    let steps = path.segments.iter();
    steps.map(|step| step.ident.unraw().to_string()).collect()
}

impl Through {
    fn within(&mut self, sig: &syn::Signature, block: &syn::Block, visit: impl FnOnce(&mut Self)) {
        let mut rebound = Rebound::default();
        rebound.visit_signature(sig);
        rebound.visit_block(block);
        rebound.named.sort();
        rebound.forwarded.sort();
        let function = std::mem::replace(&mut self.function, sig.ident.to_string());
        let outer = self.rebound;
        self.rebound |= rebound.globbed || rebound.named != rebound.forwarded;
        visit(self);
        (self.function, self.rebound) = (function, outer);
    }

    fn place(&self) -> String {
        if self.blocks > 0 {
            format!("{} ", self.function)
        } else {
            String::new()
        }
    }
}

impl<'ast> Visit<'ast> for Through {
    fn visit_item_fn(&mut self, item: &'ast syn::ItemFn) {
        self.within(&item.sig, &item.block, |it| visit::visit_item_fn(it, item));
    }

    fn visit_impl_item_fn(&mut self, item: &'ast syn::ImplItemFn) {
        self.within(&item.sig, &item.block, |it| {
            visit::visit_impl_item_fn(it, item)
        });
    }

    fn visit_block(&mut self, block: &'ast syn::Block) {
        self.blocks += 1;
        visit::visit_block(self, block);
        self.blocks -= 1;
    }

    fn visit_item(&mut self, item: &'ast syn::Item) {
        let used = |tree: TokenTree| matches!(tree, TokenTree::Ident(word) if word == "use");
        if let syn::Item::Verbatim(tokens) = item
            && tokens.clone().into_iter().any(used)
        {
            let item: String = tokens.to_string().split_whitespace().collect();
            self.paths.push(format!("{}unparsed {item}", self.place()));
        }
        visit::visit_item(self, item);
    }

    fn visit_item_use(&mut self, item: &'ast syn::ItemUse) {
        let used = tree(&item.tree);
        let word = |sign: char| !(sign.is_alphanumeric() || sign == '_');
        if used.split(word).any(through) {
            let place = self.place();
            let public = matches!(item.vis, syn::Visibility::Inherited);
            let public = if public { "" } else { "pub " };
            let rooted = item.leading_colon.as_ref().map_or("", |_| "::");
            let used = format!("{place}{public}use {rooted}{used}");
            self.paths.push(used);
        }
    }

    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        let mut found = Vec::new();
        scan::idents(mac.tokens.clone(), &mut found);
        let named = found.iter().map(|ident| ident.unraw().to_string());
        let named = named.filter(|named| through(named));
        let function = &self.function;
        self.paths
            .extend(named.map(|named| format!("{function} macro {named}")));
        visit::visit_macro(self, mac);
    }

    fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
        let own = self.module && !self.rebound;
        let called = matches!(&*call.func, syn::Expr::Path(_));
        self.quiet = called && own && forwarded(call).is_some();
        visit::visit_expr_call(self, call);
    }

    fn visit_type_path(&mut self, path: &'ast syn::TypePath) {
        let steps = unrawed(&path.path);
        if steps.iter().any(|step| step == "child") {
            let path = format!("{} type {}", self.function, steps.join("::"));
            self.paths.push(path);
        }
        visit::visit_type_path(self, path);
    }

    fn visit_expr_path(&mut self, path: &'ast syn::ExprPath) {
        let quiet = std::mem::take(&mut self.quiet);
        let steps = unrawed(&path.path);
        if steps.split_last().is_some_and(|(last, module)| {
            last == "spawn_quiet" || module.iter().any(|step| step == "child")
        }) {
            let quiet = if quiet { " quiet" } else { "" };
            let path = format!("{} {}{quiet}", self.function, steps.join("::"));
            self.paths.push(path);
        }
        visit::visit_expr_path(self, path);
    }
}

fn read(text: &str) -> Vec<String> {
    let starts = scan::starts(text).unwrap_or_else(|error| panic!("{error}"));
    let starts = starts
        .iter()
        .map(|start| format!("{} {} {:?}", start.function, start.token, start.credit));
    let file = syn::parse_file(text).unwrap_or_else(|error| panic!("{error}"));
    // Only a top-level function spelled `quiet` sets `Through::module` to `true`; `fn r#quiet` has
    // a distinct spelling.
    let quiet = |item: &syn::Item| matches!(item, syn::Item::Fn(item) if item.sig.ident == "quiet");
    let mut through = Through {
        module: file.items.iter().any(quiet),
        ..Through::default()
    };
    through.visit_file(&file);
    let tokens: proc_macro2::TokenStream = text.parse().unwrap_or_else(|error| panic!("{error}"));
    let mut trees = tokens
        .into_iter()
        .skip_while(|tree| tree.to_string() != "quiet");
    let body = trees.find_map(|tree| match tree {
        proc_macro2::TokenTree::Group(body) if body.delimiter() == Delimiter::Brace => {
            let body: String = body.stream().to_string().split_whitespace().collect();
            Some(format!("quiet {{{body}}}"))
        }
        _ => None,
    });
    starts.chain(body).chain(through.paths).collect()
}

/// The directory scan credits the spawner by path, so this test checks `exact_child.rs` directly.
#[test]
fn the_spawner_the_scan_credits_by_its_path_makes_its_one_start_under_its_own_guard() {
    let spawner = Path::new(env!("CARGO_MANIFEST_DIR")).join("../kestrike/src/exact_child.rs");
    let text = fs::read_to_string(&spawner).unwrap_or_else(|error| panic!("{error}"));
    let expected = [
        " kept_threads None",
        " kept_threads None",
        " kept_threads None",
        "quiet .spawn() Some(Guard(\"quiet\"))",
        "quiet {letquiet=spawn_quiet();letchild=launch.spawn();drop(quiet);child}",
        "use kept_threads::child",
        "pub use kept_threads::child::{DRAINS, Outcome, credited, entered, is_child, report, signals_sent}",
        "use kept_threads::child::{Launch, Launched}",
        "use crate::bind::fixture::spawn_quiet",
        "quiet spawn_quiet",
        "run child::run_through quiet",
        "child_only child::marked",
        " type child::ExactChild",
        "spawn child::ExactChild::spawn_through quiet",
        "spawn_under child::ExactChild::spawn_under_through quiet",
    ];
    assert_eq!(read(&text), expected);
    assert_eq!(read(rows::SPAWNER), expected);
    let mut failed = Vec::new();
    for (row, (held, planted, gained, dropped)) in rows::SPAWNER_PLANTS.into_iter().enumerate() {
        let planted = rows::SPAWNER.replacen(held, planted, 1);
        let mut added = read(&planted);
        let mut lost = Vec::new();
        for line in expected {
            match added.iter().position(|read| read == line) {
                Some(at) => drop(added.remove(at)),
                None => lost.push(line),
            }
        }
        if planted == rows::SPAWNER || added != [gained] || lost != dropped {
            failed.push(format!(
                "plant {}, the plant of {gained}: gained {added:?}, lost {lost:?}",
                row + 1
            ));
        }
    }
    assert_eq!(failed, Vec::<String>::new());
}

type Plant = fn(&Path) -> std::io::Result<String>;
type Probe = fn(&Path) -> std::io::Result<()>;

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

fn unnamed_directory(case: &Path) -> std::io::Result<String> {
    let path = case.join(OsStr::from_bytes(b"b\xff"));
    DirBuilder::new().mode(0o700).create(&path)?;
    fs::write(case.join("c.rs"), "fn c() {}\n")?;
    Ok(format!("{}: the name is not UTF-8", path.display()))
}

fn long(case: &Path, split: usize) -> std::io::Result<String> {
    fs::write(case.join("at.rs"), " ".repeat(4 << 20))?;
    let over = " ".repeat((4 << 20) - 1 + split) + "é";
    fs::write(case.join("over.rs"), over)?;
    let path = case.join("over.rs").display().to_string();
    Ok(format!("{path}: the file is longer than 4 MiB"))
}

fn shut(case: &Path) -> std::io::Result<String> {
    DirBuilder::new().mode(0o300).create(case.join("shut"))?;
    let path = case.join("shut").display().to_string();
    Ok(format!("{path}: Permission denied"))
}

fn sealed(case: &Path) -> std::io::Result<String> {
    let path = case.join("sealed.rs");
    fs::write(&path, "fn b() {}\n")?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o000))?;
    Ok(format!("{}: Permission denied", path.display()))
}

fn nested(case: &Path) -> std::io::Result<String> {
    DirBuilder::new().mode(0o700).create(case.join("inner"))?;
    fs::write(case.join("inner/broken.rs"), "fn a() {\n    let = 1;\n}\n")?;
    Ok("inner/broken.rs:2:9: expected one of: identifier, `::`".to_owned())
}

pub fn planted_trees() -> Vec<String> {
    let root = crate::scratch_support::scratch_root();
    let top = crate::pre_push_checks::push::fresh(root, "cell-start-scan-");
    let plants: [(&str, Plant, Option<Probe>); 11] = [
        ("bytes", bytes, None),
        ("link", link, None),
        ("pipe", pipe, None),
        ("nested", nested, None),
        ("deep", deep, None),
        (
            "shut",
            shut,
            Some(|case| fs::read_dir(case.join("shut")).map(drop)),
        ),
        (
            "sealed",
            sealed,
            Some(|case| fs::File::open(case.join("sealed.rs")).map(drop)),
        ),
        ("unnamed", unnamed, None),
        ("unnamed_directory", unnamed_directory, None),
        ("long", |case| long(case, 0), None),
        ("split", |case| long(case, 1), None),
    ];
    let mut failed = Vec::new();
    for (named, plant, probe) in plants {
        let case = top.join(named);
        let made = DirBuilder::new().mode(0o700).create(&case);
        let written = made.and_then(|()| fs::write(case.join("a.rs"), "fn a() {}\n"));
        let expected = written.and_then(|()| plant(&case));
        // Each permission row runs where this process's own read of its fixture is denied.
        let probe = probe.map(|probe| probe(&case));
        let read = scanned(&case).err();
        fs::set_permissions(case.join("shut"), fs::Permissions::from_mode(0o700)).ok();
        failed.extend(judged(named, &expected, probe, read.as_ref()));
    }
    let unmade = Err(std::io::Error::other("planted"));
    if judged("sealed", &unmade, Some(Ok(())), None).is_none() {
        failed.push("a row whose plant failed has no failure".to_owned());
    }
    failed.extend(verdict_tree(&top.join("verdict")));
    failed.extend(limit_tree(&top.join("limit")));
    failed.extend(reader_tree(&top.join("reader")));
    failed.extend(form_tree(&top.join("form")));
    if let Err(error) = fs::remove_dir_all(&top) {
        failed.push(format!("{}: {error}", top.display()));
    }
    failed
}

fn judged(
    named: &str,
    expected: &std::io::Result<String>,
    probe: Option<std::io::Result<()>>,
    read: Option<&String>,
) -> Option<String> {
    let expected = match expected {
        Ok(expected) => expected,
        Err(error) => return Some(format!("refused entry {named}: the plant failed: {error}")),
    };
    match probe {
        Some(Ok(())) => {
            eprintln!("the {named} row did not run: this process reads its fixture");
            return None;
        }
        Some(Err(error)) if error.kind() != ErrorKind::PermissionDenied => {
            return Some(format!("refused entry {named}: the probe read {error}"));
        }
        _ => {}
    }
    let refused = read.is_some_and(|error| error.starts_with(expected));
    (!refused).then(|| format!("refused entry {named}: read {read:?}, expected {expected:?}"))
}

/// The scan's size limit is inclusive: a source of exactly [`LIMIT`] bytes yields its guarded start.
fn limit_tree(case: &Path) -> Vec<String> {
    let guarded = "fn f() {\n    let g = spawn_quiet();\n    c.status();\n}\n";
    let text = format!("{}{guarded}", " ".repeat(LIMIT - guarded.len()));
    let made = DirBuilder::new().mode(0o700).create(case);
    let written = made.and_then(|()| fs::write(case.join("at.rs"), text));
    let read = written
        .map_err(|error| error.to_string())
        .and_then(|()| verdict(&scanned(case)?, &["at.rs f .status() g"]));
    let failed = read.err();
    let failed = failed.map(|error| format!("a source of exactly the limit: {error}"));
    failed.into_iter().collect()
}

/// Both ends of the FIFO stay open across the rows, so an open of it returns with or without
/// `O_NONBLOCK`.
fn reader_tree(case: &Path) -> Vec<String> {
    let made = DirBuilder::new().mode(0o700).create(case);
    let written = made.and_then(|()| fs::write(case.join("a.rs"), "fn a() {}\n"));
    let planted = written.and_then(|()| Ok([("link.rs", link(case)?), ("pipe", pipe(case)?)]));
    let held = planted.and_then(|planted| {
        let mut reader = fs::OpenOptions::new();
        reader.read(true).custom_flags(libc::O_NONBLOCK);
        let reader = reader.open(case.join("pipe"))?;
        let writer = fs::OpenOptions::new().write(true).open(case.join("pipe"))?;
        Ok((planted, reader, writer))
    });
    let (planted, _reader, _writer) = match held {
        Ok(held) => held,
        Err(error) => return vec![format!("the reader's plants: {error}")],
    };
    let mut failed = Vec::new();
    let read = source(&case.join("a.rs"));
    if read.as_deref() != Ok("fn a() {}\n") {
        failed.push(format!("the reader of a regular file: {read:?}"));
    }
    let flags = opened(&case.join("a.rs")).map(|file| rustix::fs::fcntl_getfl(&file));
    let quick = |flags: rustix::fs::OFlags| flags.contains(rustix::fs::OFlags::NONBLOCK);
    if !matches!(flags, Ok(Ok(flags)) if quick(flags)) {
        failed.push(format!("the open of a regular file: flags {flags:?}"));
    }
    for (named, expected) in planted {
        let path = case.join(named);
        let reads = [
            ("reader", source(&path)),
            ("open", opened(&path).map(|_| String::new())),
        ];
        for (reader, read) in reads {
            if read.as_ref() != Err(&expected) {
                failed.push(format!(
                    "the {reader} of {named}: read {read:?}, expected {expected:?}"
                ));
            }
        }
    }
    let mut long = std::io::Cursor::new(vec![b' '; LIMIT + 2]);
    let read = capped(&mut long).map(|read| read.is_some());
    if !matches!(read, Ok(false)) || long.position() != LIMIT as u64 + 1 {
        let at = long.position();
        failed.push(format!(
            "the capped read of a stream of the limit and two bytes: {read:?} at byte {at}"
        ));
    }
    #[cfg(target_os = "linux")]
    failed.extend(socket_row(case).err());
    failed
}

#[cfg(target_os = "linux")]
fn socket_row(case: &Path) -> Result<(), String> {
    let directory = fs::File::open(case).map_err(|error| format!("the reader's tree: {error}"))?;
    let short = format!(
        "/proc/self/fd/{}/socket.rs",
        std::os::fd::AsRawFd::as_raw_fd(&directory)
    );
    let bound = std::os::unix::net::UnixListener::bind(short);
    let _socket = bound.map_err(|error| format!("the reader's socket: {error}"))?;
    let socket = case.join("socket.rs");
    let expected = format!("{}: the entry is no regular file", socket.display());
    let read = source(&socket);
    match read.as_ref() == Err(&expected) {
        true => Ok(()),
        false => Err(format!("the reader of a socket: read {read:?}")),
    }
}

fn form_tree(case: &Path) -> Vec<String> {
    let made = ["inner", "binding"].into_iter().try_for_each(|name| {
        let mut builder = DirBuilder::new();
        builder.mode(0o700).recursive(true).create(case.join(name))
    });
    let write = |name: &str| fs::write(case.join(name), rows::START_FORM);
    let written = made.and_then(|()| FORMS.into_iter().try_for_each(write));
    let credited: Vec<String> = FORMS
        .iter()
        .flat_map(|form| {
            [
                format!("{form} spawned .spawn() quiet"),
                format!("{form} unshared unshare quiet"),
            ]
        })
        .collect();
    let credited: Vec<&str> = credited.iter().map(String::as_str).collect();
    let check = |written: std::io::Result<()>| -> Result<(), String> {
        written.map_err(|error| error.to_string())?;
        verdict(&scanned(case)?, &credited)
    };
    let forms = check(written);
    let forged = "fn forged() -> super::Quiet {\n    super::Quiet {\n        _spawn_guard: OTHER.lock().unwrap(),\n    }\n}\n";
    let nested = check(fs::write(case.join("binding/forged.rs"), forged));
    let mut reported = vec!["binding/forged.rs:3: _spawn_guard".to_owned()];
    let built = format!("starts no guard credits: {reported:?}");
    let others = ["inner/binding.rs", "other.rs"];
    let beside = check(others.into_iter().try_for_each(write));
    let lines = [
        "2: _spawn_guard",
        "4: spawn_quiet",
        "6: _spawn_guard",
        "10: .spawn()",
        "14: unshare",
    ];
    for other in others {
        reported.extend(lines.map(|line| format!("{other}:{line}")));
    }
    let reported = format!("starts no guard credits: {reported:?}");
    let mut failed = Vec::new();
    if forms.is_err() {
        failed.push(format!("verdict of the two binding forms: {forms:?}"));
    }
    if nested.as_ref() != Err(&built) {
        failed.push(format!(
            "verdict of a guard type built in a source under binding/: {nested:?}"
        ));
    }
    if beside.as_ref() != Err(&reported) {
        failed.push(format!(
            "verdict of the forms' text under two other names: {beside:?}"
        ));
    }
    failed
}

fn verdict_tree(case: &Path) -> Vec<String> {
    let write = |name: &str, text: &str| fs::write(case.join(name), text);
    let credited = ["inner/a\u{FFFD}.rs f .status() g"];
    let check = |written: std::io::Result<()>| -> Result<(), String> {
        written.map_err(|error| error.to_string())?;
        verdict(&scanned(case)?, &credited)
    };
    let made = DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(case.join("inner"));
    let guarded = "fn f() {\n    let g = spawn_quiet();\n    c.status();\n}\n";
    let before = check(made.and_then(|()| write("inner/a\u{FFFD}.rs", guarded)));
    let mut failed = Vec::new();
    let other: [&[&str]; 7] = [
        &[],
        &[credited[0], credited[0]],
        &[credited[0], "inner/b.rs f .status() g"],
        &["inner/a\u{FFFD}.rs f .status() h"],
        &["inner/b\u{FFFD}.rs f .status() g"],
        &["inner/a\u{FFFD}.rs h .status() g"],
        &["inner/a\u{FFFD}.rs f .output() g"],
    ];
    for list in other {
        let read = scanned(case).and_then(|found| verdict(&found, list));
        let differs = |error: &String| error.starts_with("credited starts differ");
        if !read.as_ref().is_err_and(differs) {
            failed.push(format!(
                "verdict of a guarded tree against {list:?}: {read:?}"
            ));
        }
    }
    let wrapped = check(write(
        "inner/a\u{FFFD}.rs",
        &format!("head_form![\n{guarded}];\n"),
    ));
    let after = check(write("inner/.rs", "fn h() {\n    c.output();\n}\n"));
    let unguarded = |error: &String| error.contains("[\"inner/.rs:2: .output()\"]");
    if before.is_err() {
        failed.push(format!("verdict of a guarded tree: {before:?}"));
    }
    if wrapped.is_err() {
        failed.push(format!("verdict of a guarded wrapped tree: {wrapped:?}"));
    }
    if !after.as_ref().is_err_and(unguarded) {
        failed.push(format!(
            "verdict of a tree with an unguarded start: {after:?}"
        ));
    }
    failed
}
