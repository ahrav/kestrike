//! Commands prepared by `git::command` or `git::git_command` pass through `git::ready` before they
//! start.
//!
//! The test checks the source forms of the Rust files Git tracks under `src/` whose names end
//! neither in `_tests.rs` nor in `/tests.rs`; it follows no data flow and reads no `cfg`. A function that calls a maker must call `git::ready`, or a function in [`READIES`],
//! after each maker call and before the next, or around it, unless [`MAKERS`] lists
//! the function. Between a maker call and its `ready`, and inside the arguments of a `ready` that
//! encloses the maker call, the test rejects each call of a `spawn`, `output` or
//! `status` method, and after the last `ready` it rejects each call of a method that changes a
//! command's program image. The test recognizes a method call with or without explicit type
//! arguments, as in `arg::<&str>(`, and through a path that ends in a capitalized name, as in
//! `Command::output(`; a call through such a path counts as a method alone, even where its name
//! is that of a function in [`MAKERS`] or [`READIES`]. The test recognizes bare calls to either Git
//! constructor in `src/git.rs` and
//! calls prefixed with `git::`, or with a name a `use` item gives that module, in every checked
//! file. It rejects a `use` item that takes a constructor from `git` and a constructor named
//! with its module and without a call. The receiver of a method is not read: a start or a change
//! of another command in the same place is refused too, and [`OTHERS`] lists the one function
//! that holds such a change. The module is built on Linux, as its tokenizer is.

#![cfg(target_os = "linux")]

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use crate::host_stop_controller::script::{Token, tokens};

/// A function by its file and its name, and the directory or file whose calls of that name reach it.
type Row = (&'static str, &'static str, &'static str);

/// These functions return a maker's command and delegate the `ready` call to their callers. The
/// test treats calls to these functions as maker calls.
const MAKERS: [Row; 5] = [
    // `started` prepares `git -C <root>` for the tests' support, whose `ran` calls `ready`.
    (
        "src/measurement_frame/tracked_tree.rs",
        "started",
        "src/measurement_frame/tracked_tree.rs",
    ),
    // The campaign fixture's commit adds its arguments to the command of `started`.
    (
        "src/measurement_frame/tracked_tree.rs",
        "started",
        "src/measurement_frame/report_support.rs",
    ),
    // `program_in` returns the command for the caller's arguments, which `ready` must follow.
    (
        "src/tools/mutants_diff/process.rs",
        "program_in",
        "src/tools/mutants_diff/",
    ),
    // `text_command` adds the arguments of a text call; `tool_version` and `host_machine` start it.
    (
        "src/tools/mutants_diff/preflight.rs",
        "text_command",
        "src/tools/mutants_diff/",
    ),
    // `git_command` adds one variable to the process environment that `command` prepares for Git.
    ("src/git.rs", "git_command", "src/git.rs"),
];

/// These functions call `ready` on a command they receive. The test treats a call to one of them
/// as a `ready` call.
const READIES: [Row; 3] = [
    // `captured` runs a prepared Git command for `git` and `git_text`.
    ("src/git.rs", "captured", "src/git.rs"),
    // `capture_ready` captures a command from `program_in` under the tool's interrupt record.
    (
        "src/tools/mutants_diff/process.rs",
        "capture_ready",
        "src/tools/mutants_diff/",
    ),
    // `output` runs the Git worktree removal command with the caller's standard input.
    (
        "src/tools/mutants_diff/runner.rs",
        "output",
        "src/tools/mutants_diff/runner.rs",
    ),
];

/// These functions change, behind their `ready` call, a command that no maker prepared.
const OTHERS: [(&str, &str); 1] = [
    // `checks_in` sets the build directories on the locked check's command, which `Held::spawn` starts.
    ("src/tools/pre_push_checks/worktree.rs", "checks_in"),
];

fn ident(token: Option<&Token>, name: &str) -> bool {
    matches!(token, Some(Token::Ident(found)) if found == name)
}

fn punct(token: Option<&Token>, c: char) -> bool {
    token == Some(&Token::Punct(c))
}

/// `typed` reads the identifier and `::` directly ahead of the name at `at` as a type's path where
/// the identifier opens with an uppercase letter, as `Command` does in `Command::output`.
fn typed(t: &[Token], at: usize) -> bool {
    at >= 3
        && punct(t.get(at - 1), ':')
        && punct(t.get(at - 2), ':')
        && matches!(t.get(at - 3), Some(Token::Ident(name)) if name.starts_with(char::is_uppercase))
}

fn called(t: &[Token], at: usize, name: &str) -> bool {
    ident(t.get(at), name)
        && punct(t.get(at + 1), '(')
        && !(at > 0 && (punct(t.get(at - 1), '.') || ident(t.get(at - 1), "fn")))
        && !typed(t, at)
}

fn pathed(t: &[Token], at: usize) -> bool {
    at >= 3
        && modules(t).iter().any(|module| ident(t.get(at - 3), module))
        && punct(t.get(at - 2), ':')
        && punct(t.get(at - 1), ':')
}

/// `uses` gives the token range of each `use` item of `t`, up to its `;`.
fn uses(t: &[Token]) -> Vec<std::ops::Range<usize>> {
    (0..t.len())
        .filter(|&at| ident(t.get(at), "use"))
        .map(|at| {
            let end = (at..t.len())
                .find(|&end| punct(t.get(end), ';'))
                .unwrap_or(t.len());
            at..end
        })
        .collect()
}

/// `modules` gives `git` and each name that a `use` item naming `git` binds with `as`.
fn modules(t: &[Token]) -> Vec<&str> {
    let mut found = vec!["git"];
    for item in uses(t) {
        if !item.clone().any(|at| ident(t.get(at), "git")) {
            continue;
        }
        for at in item {
            if let (true, Some(Token::Ident(name))) = (ident(t.get(at), "as"), t.get(at + 1)) {
                found.push(name);
            }
        }
    }
    found
}

/// `close` gives the index of the `)` that closes the `(` at `open`, or the end of `t`.
fn close(t: &[Token], open: usize) -> usize {
    let mut depth = 0_usize;
    for at in open..t.len() {
        if punct(t.get(at), '(') {
            depth += 1;
        } else if punct(t.get(at), ')') {
            depth -= 1;
            if depth == 0 {
                return at;
            }
        }
    }
    t.len()
}

fn in_scope(path: &str, scope: &str) -> bool {
    if scope.ends_with('/') {
        path.starts_with(scope)
    } else {
        path == scope
    }
}

/// `makes` recognizes a maker call at `at` of the file `path`: `git::command(` or
/// `git::git_command(` in every file, either name as a bare call in `src/git.rs`, or a call
/// matching a [`MAKERS`] entry within its scope when the tokens immediately before the name
/// differ from `git::`.
fn makes(path: &str, t: &[Token], at: usize) -> bool {
    let own = ["command", "git_command"].iter().any(|name| {
        called(t, at, name)
            && (pathed(t, at) || path == "src/git.rs" && !punct(t.get(at.wrapping_sub(1)), ':'))
    });
    own || MAKERS
        .iter()
        .any(|(_, name, scope)| in_scope(path, scope) && called(t, at, name) && !pathed(t, at))
}

/// The methods that change the program, the arguments, the environment or the hooks of a command.
const IMAGE: [&str; 8] = [
    "arg",
    "args",
    "arg0",
    "env",
    "envs",
    "env_remove",
    "env_clear",
    "pre_exec",
];

/// `argued` holds where an argument list follows the name at `at`, directly or behind explicit
/// type arguments, as in `arg::<&str>(`.
fn argued(t: &[Token], at: usize) -> bool {
    let mut next = at + 1;
    if punct(t.get(next), ':') && punct(t.get(next + 1), ':') && punct(t.get(next + 2), '<') {
        let mut depth = 0_usize;
        next += 2;
        while next < t.len() {
            if punct(t.get(next), '<') {
                depth += 1;
            } else if punct(t.get(next), '>') && !punct(t.get(next - 1), '-') {
                depth -= 1;
            }
            next += 1;
            if depth == 0 {
                break;
            }
        }
    }
    punct(t.get(next), '(')
}

fn method(t: &[Token], at: usize, names: &[&str]) -> bool {
    at > 0
        && (punct(t.get(at - 1), '.') || typed(t, at))
        && argued(t, at)
        && names.iter().any(|name| ident(t.get(at), name))
}

fn readies(path: &str, t: &[Token], at: usize) -> bool {
    called(t, at, "ready") && (pathed(t, at) || path == "src/git.rs")
        || READIES
            .iter()
            .any(|(_, name, scope)| in_scope(path, scope) && called(t, at, name) && !pathed(t, at))
}

/// `functions` gives each function of `t` as its name and the range of its tokens, from its `fn`
/// to the next function's.
fn functions(t: &[Token]) -> Vec<(&str, std::ops::Range<usize>)> {
    let starts: Vec<(usize, &str)> = (0..t.len())
        .filter(|&at| ident(t.get(at), "fn"))
        .filter_map(|at| match t.get(at + 1) {
            Some(Token::Ident(name)) => Some((at, name.as_str())),
            _ => None,
        })
        .collect();
    let ends = starts.iter().skip(1).map(|(at, _)| *at).chain([t.len()]);
    starts
        .iter()
        .zip(ends)
        .map(|((at, name), end)| (*name, *at..end))
        .collect()
}

fn listed(rows: &[(&str, &str)], path: &str, name: &str) -> bool {
    rows.contains(&(path, name))
}

/// `refusals` names each function of `sources` that calls a maker and calls neither `ready` nor a
/// function of [`READIES`] after its last maker call or around it, and each `use` item that takes
/// a maker from `git`.
fn refusals(sources: &[(String, String)]) -> Vec<String> {
    let makers: Vec<(&str, &str)> = MAKERS
        .iter()
        .map(|(file, name, _)| (*file, *name))
        .collect();
    let mut found = Vec::new();
    for (path, text) in sources {
        let t = tokens(text);
        for (name, range) in functions(&t) {
            let made: Vec<usize> = range.clone().filter(|&at| makes(path, &t, at)).collect();
            if made.is_empty() || listed(&makers, path, name) {
                continue;
            }
            let readied: Vec<usize> = range.clone().filter(|&at| readies(path, &t, at)).collect();
            let nexts = made.iter().skip(1).copied().chain([range.end]);
            for (&maker, next) in made.iter().zip(nexts) {
                let around = readied
                    .iter()
                    .copied()
                    .find(|&at| at < maker && close(&t, at + 1) > maker);
                let behind = readied.iter().copied().find(|&at| at > maker && at < next);
                if around.is_none() && behind.is_none() {
                    found.push(format!("{path}: {name} calls no ready behind its maker"));
                }
                let until = around.map_or(behind.unwrap_or(maker), |at| close(&t, at + 1));
                let early = (maker..until).any(|at| method(&t, at, &["spawn", "output", "status"]));
                if early {
                    found.push(format!("{path}: {name} starts its command ahead of ready"));
                }
            }
            let end = readied.last().map_or(range.end, |&at| close(&t, at + 1));
            let changed = (end..range.end).any(|at| method(&t, at, &IMAGE));
            if changed && !listed(&OTHERS, path, name) {
                found.push(format!("{path}: {name} changes a command behind ready"));
            }
        }
        let used: Vec<usize> = uses(&t).into_iter().flatten().collect();
        for at in 0..t.len() {
            let named = ident(t.get(at), "command") || ident(t.get(at), "git_command");
            if named && pathed(&t, at) && !punct(t.get(at + 1), '(') && !used.contains(&at) {
                found.push(format!("{path}: a maker is named without a call"));
            }
        }
        for item in uses(&t) {
            let has = |word: &str| item.clone().any(|at| ident(t.get(at), word));
            let all = item.clone().any(|at| punct(t.get(at), '*'));
            if has("git") && (has("command") || has("git_command") || all) {
                found.push(format!("{path}: a use item takes a maker from git"));
            }
        }
    }
    found.sort();
    found
}

/// `stale` names each row of [`MAKERS`] whose function calls no maker in `sources` and each row
/// of [`READIES`] whose function calls no `ready` there.
fn stale(sources: &[(String, String)]) -> Vec<String> {
    let makers = MAKERS.iter().map(|(file, name, _)| (*file, *name, true));
    let readies = READIES.iter().map(|(file, name, _)| (*file, *name, false));
    let mut found = Vec::new();
    for (file, name, maker) in makers.chain(readies) {
        let held = sources.iter().any(|(path, text)| {
            if path != file {
                return false;
            }
            let t = tokens(text);
            functions(&t).into_iter().any(|(function, mut range)| {
                function == name
                    && range.any(|at| {
                        if maker {
                            makes(path, &t, at)
                        } else {
                            called(&t, at, "ready")
                        }
                    })
            })
        });
        if !held {
            found.push(format!(
                "{file}: {name} is listed and does not hold its row"
            ));
        }
    }
    found
}

/// `tracked` reads each Rust file Git tracks under `src/` of the package whose name ends neither in
/// `_tests.rs` nor in `/tests.rs`, as its path below the package and its text. The listing's Git
/// runs under `crate::restart::bounded` with a limit of two minutes, which that function compares
/// with the clock once `spawn` has returned.
fn tracked() -> Vec<(String, String)> {
    let package = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut git = Command::new("git");
    git.args(["ls-files", "-z", "--", "src"])
        .current_dir(package);
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("GIT_") {
            git.env_remove(name);
        }
    }
    let listed = crate::restart::bounded(git, Duration::from_secs(120));
    assert!(
        listed.status.success(),
        "{}",
        String::from_utf8_lossy(&listed.stderr)
    );
    String::from_utf8(listed.stdout)
        .expect("the tracked paths are UTF-8")
        .split('\0')
        .filter(|path| path.ends_with(".rs"))
        .filter(|path| !path.ends_with("_tests.rs") && !path.ends_with("/tests.rs"))
        .map(|path| {
            let text = std::fs::read_to_string(package.join(path)).expect("the source reads");
            (path.to_owned(), text)
        })
        .collect()
}

#[test]
fn each_command_of_a_maker_passes_through_ready_before_its_start() {
    let sources = tracked();
    assert!(
        sources.iter().any(|(path, _)| path == "src/git.rs"),
        "the listing holds the module of the makers"
    );
    assert_eq!(refusals(&sources), Vec::<String>::new());
    assert_eq!(stale(&sources), Vec::<String>::new());
    let planted = |path: &str, text: &str| refusals(&[(path.to_owned(), text.to_owned())]);
    let unready = ["src/planted.rs: started calls no ready behind its maker"];
    for text in [
        "fn started() { let mut git = crate::git::command(&e, \"git\"); git.spawn(); }",
        "fn started() { git::ready(&mut o); let mut git = git::git_command(&e); git.spawn(); }",
        "fn started() -> Command { git::command(&e, \"git\") }",
    ] {
        assert_eq!(planted("src/planted.rs", text), unready, "{text}");
    }
    let readied = "fn started() { let mut git = git::command(&e, \"git\"); \
                   git::ready(&mut git).and_then(|git| git.spawn()); }";
    assert_eq!(planted("src/planted.rs", readied), Vec::<String>::new());
    let scoped = "fn started() { let mut git = program_in(name, env); git.spawn(); }";
    assert_eq!(
        planted("src/tools/mutants_diff/planted.rs", scoped),
        ["src/tools/mutants_diff/planted.rs: started calls no ready behind its maker"]
    );
    assert_eq!(planted("src/planted.rs", scoped), Vec::<String>::new());
    for text in [
        "use crate::git::command;",
        "use crate::git::{Environ, git_command};",
        "use crate::git::*;",
    ] {
        assert_eq!(
            planted("src/planted.rs", text),
            ["src/planted.rs: a use item takes a maker from git"],
            "{text}"
        );
    }
    let named = "use crate::git::{self, GitError};";
    assert_eq!(planted("src/planted.rs", named), Vec::<String>::new());
    let renamed = "use crate::git::{self as library, GitError}; \
                   fn started() { let mut git = library::command(&e, \"git\"); git.spawn(); }";
    assert_eq!(planted("src/planted.rs", renamed), unready);
    let around =
        "fn started() { git::ready(git::git_command(&e).arg(a)).and_then(|git| git.spawn()); }";
    assert_eq!(planted("src/planted.rs", around), Vec::<String>::new());
    let early = "fn started() { let mut git = git::command(&e, \"git\"); git.spawn(); \
                 git::ready(&mut git); }";
    assert_eq!(
        planted("src/planted.rs", early),
        ["src/planted.rs: started starts its command ahead of ready"]
    );
    for text in [
        "fn started() { let mut a = git::command(&e, \"a\"); let mut b = git::command(&e, \"b\"); \
         git::ready(&mut b).and_then(|b| b.spawn()); }",
        "fn started() { let mut git = git::command(&e, \"git\"); ready(&mut git); }",
    ] {
        assert_eq!(planted("src/planted.rs", text), unready, "{text}");
    }
    let changed = "fn started() { let mut git = git::command(&e, \"git\"); git::ready(&mut git); \
                   git.arg(a).spawn(); }";
    assert_eq!(
        planted("src/planted.rs", changed),
        ["src/planted.rs: started changes a command behind ready"]
    );
    let streams = "fn started() { let mut git = git::command(&e, \"git\"); git::ready(&mut git); \
                   git.stdin(i).current_dir(d).process_group(0).spawn(); }";
    assert_eq!(planted("src/planted.rs", streams), Vec::<String>::new());
    for text in [
        "fn started() { let mut git = git::command(&e, \"git\"); git::ready(&mut git); \
         git.arg::<&str>(a).spawn(); }",
        "fn started() { let mut git = git::command(&e, \"git\"); git::ready(&mut git); \
         git.args::<Vec<&str>, &str>(a).spawn(); }",
        "fn started() { let mut git = git::command(&e, \"git\"); git::ready(&mut git); \
         Command::arg(&mut git, a).spawn(); }",
    ] {
        assert_eq!(
            planted("src/planted.rs", text),
            ["src/planted.rs: started changes a command behind ready"],
            "{text}"
        );
    }
    for text in [
        "fn started() { git::ready(&mut { let mut git = git::command(&e, \"git\"); git.spawn(); \
         git }); }",
        "fn started() { let mut git = git::command(&e, \"git\"); Command::spawn(&mut git); \
         git::ready(&mut git); }",
    ] {
        assert_eq!(
            planted("src/planted.rs", text),
            ["src/planted.rs: started starts its command ahead of ready"],
            "{text}"
        );
    }
    let runner = "src/tools/mutants_diff/runner.rs";
    let wrapped = "fn removed() { let mut git = program_in(name, env); output(&mut git); }";
    assert_eq!(planted(runner, wrapped), Vec::<String>::new());
    let typed = "fn removed() { let mut git = program_in(name, env); Command::output(&mut git); }";
    assert_eq!(
        planted(runner, typed),
        [format!("{runner}: removed calls no ready behind its maker")]
    );
    for text in [
        "fn started() { let make = git::command; make(&e, \"git\").spawn(); }",
        "fn started() { (git::git_command)(&e).spawn(); }",
    ] {
        assert_eq!(
            planted("src/planted.rs", text),
            ["src/planted.rs: a maker is named without a call"],
            "{text}"
        );
    }
    let rows = MAKERS.len() + READIES.len();
    assert_eq!(stale(&[]).len(), rows);
}
