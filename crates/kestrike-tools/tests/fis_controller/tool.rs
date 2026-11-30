use std::ffi::OsString;

use kestrike_tools::tools::fis_controller::run;

use crate::fis_support::entered::{enter, table_args};
use crate::fis_support::process::Fixture;
use crate::fis_support::window::{ignores, passed, role, window};
use crate::fis_support::{Change, Input, Inputs, listing, tree};
use crate::host_stop_controller::script::Token;

const UNDECLARED: Change = (Input::Names, &[], Some(r#"["undeclared"]"#));

const REFUSAL: &str =
    "is not an episode name of letters, digits, '.', '_' and '-' starting with a letter or digit";

/// The valid episode `e1` is the control arm for the undeclared profile all three runs share.
#[test]
fn an_episode_with_a_separator_or_a_parent_component_ends_at_the_reader_and_writes_nothing() {
    for (spelled, episode) in [
        (r#""../x""#, "../x"),
        (r#""a/b""#, "a/b"),
        (r#""e1""#, "e1"),
    ] {
        let fixture = Fixture::new("tool-episode");
        let inputs = Inputs::changed(&[(Input::Episode, &[], Some(spelled)), UNDECLARED]);
        let args = table_args(&fixture, &inputs);
        let before = listing(fixture.scratch.path());
        let entered = enter(&args, &fixture.environ(&[]));
        assert_eq!(entered.code, Some(2), "{episode}: {entered:?}");
        if episode == "e1" {
            assert!(
                entered.out.starts_with("rejected input: Rejected: "),
                "{entered:?}"
            );
            assert_ne!(
                listing(fixture.scratch.path()),
                before,
                "the run past the reader writes the custody directory"
            );
            continue;
        }
        assert_eq!(entered.out, "", "{episode}");
        let line = format!("argument --episode: '{episode}' {REFUSAL}");
        assert_eq!(entered.error_line(), Some(line.as_str()), "{episode}");
        assert_eq!(listing(fixture.scratch.path()), before, "{episode}");
    }
}

fn caught(signal: i32) -> bool {
    let status = std::fs::read_to_string("/proc/self/status").expect("the status reads");
    let mask = status
        .lines()
        .find_map(|line| line.strip_prefix("SigCgt:"))
        .expect("the status names the caught signals");
    let mask = u64::from_str_radix(mask.trim(), 16).expect("the mask is hexadecimal");
    mask & (1 << (signal - 1)) != 0
}

#[test]
fn the_tool_s_root_leaves_sigterm_and_sigint_caught_and_sigxfsz_ignored() {
    let name = "fis_controller::tool::the_tool_s_root_leaves_sigterm_and_sigint_caught_and_sigxfsz_ignored";
    let Some(role) = role() else {
        for (role, option) in [
            ("default", "--default-signal=TERM,INT,XFSZ"),
            ("ignored", "--ignore-signal=TERM,INT,XFSZ"),
        ] {
            passed(role, &window(name, role, &[option], &[]));
        }
        return;
    };
    let ignored = role == "ignored";
    for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGXFSZ] {
        assert_eq!(ignores(signal), ignored, "{role}: {signal}");
        assert!(!caught(signal), "{role}: {signal}");
    }
    let code = run(&tree(), &[OsString::from("--help")]);
    drop(std::panic::take_hook());
    assert_eq!(code, 0, "{role}");
    for signal in [libc::SIGTERM, libc::SIGINT] {
        assert!(caught(signal), "{role}: {signal}");
        assert!(!ignores(signal), "{role}: {signal}");
    }
    assert!(ignores(libc::SIGXFSZ), "{role}");
}

fn ordered(source: &str) -> Result<(), String> {
    let tokens = crate::host_stop_controller::script::tokens(source);
    let ident = |token: &Token, name: &str| matches!(token, Token::Ident(found) if found == name);
    let body = tokens
        .windows(2)
        .position(|pair| ident(&pair[0], "fn") && ident(&pair[1], "run"))
        .ok_or("the root defines no run")?;
    let call = |name: &str| {
        tokens[body..]
            .windows(2)
            .position(|pair| ident(&pair[0], name) && pair[1] == Token::Punct('('))
            .map(|offset| body + offset)
            .ok_or_else(|| format!("run calls no {name}"))
    };
    let (install, ignore, entry) = (
        call("install_each")?,
        call("ignore_file_size_signal")?,
        call("entry")?,
    );
    if entry < install || entry < ignore {
        return Err("run calls entry ahead of the handlers or SIGXFSZ".to_owned());
    }
    if tokens[body..install]
        .iter()
        .any(|token| ident(token, "thread") || ident(token, "spawn"))
    {
        return Err("run starts a thread ahead of the handlers".to_owned());
    }
    Ok(())
}

#[test]
fn the_tool_s_root_installs_the_handlers_and_ignores_sigxfsz_ahead_of_any_thread_and_the_entry() {
    let path = tree().join("crates/kestrike-tools/src/tools/fis_controller.rs");
    let source = std::fs::read_to_string(&path).expect("the root reads");
    assert_eq!(ordered(&source), Ok(()));
    let first = "    use crate::process::ignore_file_size_signal;\n";
    let entry = "    entry(top, args, &environ, &mut out, &mut err, &DELIVERED)\n";
    for anchor in [first, entry] {
        assert_eq!(source.matches(anchor).count(), 1, "{anchor}");
    }
    let early = source
        .replacen(entry, "", 1)
        .replacen(first, &format!("{first}{entry}"), 1);
    assert_eq!(
        ordered(&early),
        Err("run calls entry ahead of the handlers or SIGXFSZ".to_owned())
    );
    let threaded = source.replacen(
        first,
        &format!("{first}    std::thread::spawn(|| {{}});\n"),
        1,
    );
    assert_eq!(
        ordered(&threaded),
        Err("run starts a thread ahead of the handlers".to_owned())
    );
}
