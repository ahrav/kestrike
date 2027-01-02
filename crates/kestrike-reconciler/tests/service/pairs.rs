//! The pair of an executable and a configuration file that a start of the service finds at each moment of the
//! blocks with which the reconciler guide makes a pair, moves the unit to it and starts it.
//!
//! ONE-PAIR: whatever moment a host stops at, its next boot starts an executable on a configuration file that
//! this executable loads, and so does a start by hand at that moment and a command of a person who names the
//! two files by the paths of the shipped unit file. Behind a block's last word each of the three gives the pair
//! that the block was given.
//!
//! RULED-OUT: a build that was ruled out goes back under a unit that is stopped and disabled. From the disable up
//! to the decision no boot and no block starts that build, whether an upgrade or a way back left it.
//!
//! The cases take the blocks from the guide and run them over a host of made files ([`host`]). The builds, the
//! service manager, `sudo` and the clock are stand-ins, and one case holds the words of the stand-in for this
//! build to the built program's. No case shows a start under a real manager.

#[path = "pairs/host.rs"]
mod host;

use host::{FORMER_REFUSES, Run, Site, Start, THIS_REFUSES};

use super::*;

/// The directory of the pairs, as the guide writes it.
const PAIRS: &str = "/usr/local/kestrike-reconciler/bin";

/// What the stand-ins print for the former pair and for the new one.
const FORMER: &str = "build 1 cap null";
const NEW: &str = "build 2 cap null";

/// Between two blocks that a person enters one behind the other: the second only behind the first one's word.
const ENTERED: &str = "[ $? -eq 0 ] || { ended; exit 1; }\n";

/// The guide's blocks, and its three lines for the file of a pair: of one format with the standing one, from
/// format 1 to format 2, and back.
struct Blocks {
    links: String,
    make: String,
    change: String,
    start: String,
    /// The line that names the fields in which a pair's file differs from the kept one.
    fields: String,
    forms: [String; 3],
    /// What step 11 of RB-activation enters ahead of a put-back of a build that was ruled out.
    rest: String,
}

/// The disable, its sync, the stop and the read behind them, in the order of that step.
const REST: &str = "systemctl disable kestrike-reconciler && sync -f /etc/systemd/system && \
                    systemctl stop kestrike-reconciler && \
                    [ \"$(systemctl is-enabled kestrike-reconciler)\" = disabled ]\n";

/// What that step enters once the pair that the escalation owner chose stands at the unit's path.
const RETURN: &str = "systemctl enable kestrike-reconciler && sync -f /etc/systemd/system && \
                      systemctl start kestrike-reconciler && echo started\n";

fn guide() -> String {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    fs::read_to_string(root.join("docs/agents/reconciler.md")).unwrap()
}

fn blocks() -> Blocks {
    let guide = guide();
    let blocks: Vec<&str> = guide
        .split("```sh\n")
        .skip(1)
        .map(|text| text.split("```").next().unwrap())
        .filter(|text| text.contains("\"$pairs"))
        .collect();
    let [links, make, change, start, fields] = blocks[..] else {
        panic!(
            "the guide holds {} blocks that name the pairs",
            blocks.len()
        );
    };
    let forms: Vec<&str> = guide
        .match_indices("form() {")
        .map(|(at, _)| &guide[at..at + guide[at..].find("; }").unwrap() + 3])
        .collect();
    let [same, up, back, shown] = forms[..] else {
        panic!("the guide holds {} lines of `form`", forms.len());
    };
    assert_eq!(shown, same);
    Blocks {
        links: links.to_owned(),
        make: make.to_owned(),
        change: change.to_owned(),
        start: start.to_owned(),
        fields: format!("pairs={PAIRS}\n{fields}"),
        forms: [same, up, back].map(str::to_owned),
        rest: REST.to_owned(),
    }
}

/// What a pair is made from: its executable, its unit file and the place of its `form` in [`Blocks::forms`].
#[derive(Clone, Copy)]
struct Source {
    executable: &'static str,
    unit: &'static str,
    form: usize,
}

/// The pair that stood at the paths of the shipped unit file.
const STOOD: Source = Source {
    executable: "@host/usr/local/bin/kestrike-reconciler",
    unit: "@host/etc/systemd/system/kestrike-reconciler.service",
    form: 0,
};

/// The new build, with its file turned to format 2.
const UP: Source = Source {
    executable: "@build-2",
    unit: "@unit",
    form: 1,
};

/// The executable and the unit file of the kept pair `one`, with the standing file turned back to format 1.
const BACK: Source = Source {
    executable: "@host/usr/local/kestrike-reconciler/bin/one/kestrike-reconciler",
    unit: "@host/usr/local/kestrike-reconciler/bin/one/kestrike-reconciler.service",
    form: 2,
};

impl Site {
    fn make(&mut self, blocks: &Blocks, pair: &str, source: Source, cut: Option<usize>) -> Run {
        let form = blocks.forms[source.form].replace("<the kept pair>", "one");
        let values = [
            ("<a name that no entry of that directory holds>", pair),
            ("<the new file>", source.executable),
            ("<the unit file>", source.unit),
        ];
        let make = blocks.make.replace(&blocks.forms[0], &form);
        self.run(&make, &values, cut)
    }

    /// Moves the unit to `pair`, one of the two that the pair `made` was made from and is, by the answer that lets
    /// no start follow.
    fn at_rest(&mut self, blocks: &Blocks, pair: &str, made: &str, cut: Option<usize>) -> Run {
        self.reply = "no-start";
        let run = self.entered(&blocks.change, pair, made, cut);
        self.reply = "yes";
        run
    }

    /// Moves the unit to `pair` and starts it.
    fn order(&mut self, blocks: &Blocks, pair: &str, made: &str, cut: Option<usize>) -> Run {
        let order = format!("{}{ENTERED}{}", blocks.change, blocks.start);
        self.entered(&order, pair, made, cut)
    }

    fn entered(&mut self, block: &str, pair: &str, made: &str, cut: Option<usize>) -> Run {
        let values = [
            ("<the pair to start>", pair),
            ("<the later made pair>", made),
            ("<the unit's hold file>", "@hold"),
        ];
        self.run(block, &values, cut)
    }

    /// Holds `run` to its end with `word`, each start at each moment of it to a pair of `allowed`, and each start
    /// behind it to `end`.
    fn held(&mut self, run: &Run, word: &str, allowed: &[&str], end: &str) -> Result<(), String> {
        if run.status != Some(0) || !run.printed.ends_with(&format!("{word}\n")) {
            return Err(format!("no `{word}`: {:?} {}", run.status, run.printed));
        }
        let moments = self.moments(run);
        let last = moments.len() - 1;
        for (at, (act, starts)) in moments.into_iter().enumerate() {
            let allowed = if at == last { &[end][..] } else { allowed };
            for (who, start) in starts {
                if !matches!(&start, Start::Runs(pair) if allowed.contains(&&**pair)) {
                    return Err(format!("ahead of `{act}` {who} gives {start:?}"));
                }
            }
        }
        Ok(())
    }
}

/// A host that has taken its first pair, `one`, with no stop and no start of its unit.
fn paired(label: &str, blocks: &Blocks) -> Result<Site, String> {
    let mut site = Site::new(label);
    let run = site.make(blocks, "one", STOOD, None);
    site.held(&run, "made", &[FORMER], FORMER)?;
    let run = site.at_rest(blocks, "one", "one", None);
    site.held(&run, "moved", &[FORMER], FORMER)?;
    let run = site.run(&blocks.links, &[], None);
    site.held(&run, "linked", &[FORMER], FORMER)?;
    site.settle(&run);
    assert_eq!(site.running(), "a run of the former pair");
    Ok(site)
}

/// A host behind an upgrade to the pair `two`, which was made from `one`.
fn upgraded(label: &str, blocks: &Blocks) -> Result<Site, String> {
    let mut site = paired(label, blocks)?;
    let run = site.make(blocks, "two", UP, None);
    site.held(&run, "made", &[FORMER], FORMER)?;
    let run = site.order(blocks, "two", "two", None);
    site.held(&run, "started", &[FORMER, NEW], NEW)?;
    runs(&site, NEW)?;
    Ok(site)
}

fn runs(site: &Site, pair: &str) -> Result<(), String> {
    let running = site.running();
    let same = (running == pair).then_some(());
    same.ok_or_else(|| format!("the unit runs {running}"))
}

/// The orders with no cut: the first pair, an upgrade, a way back to the kept pair, an upgrade again, and a way
/// back by a pair of its own.
fn whole(blocks: &Blocks) -> Result<(), String> {
    let mut site = upgraded("pairs-whole", blocks)?;
    for (pair, allowed) in [("one", [NEW, FORMER]), ("two", [FORMER, NEW])] {
        let run = site.order(blocks, pair, "two", None);
        site.held(&run, "started", &allowed, allowed[1])?;
        runs(&site, allowed[1])?;
    }
    let run = site.make(blocks, "three", BACK, None);
    site.held(&run, "made", &[NEW], NEW)?;
    let run = site.order(blocks, "three", "three", None);
    site.held(&run, "started", &[NEW, FORMER], FORMER)?;
    runs(&site, FORMER)
}

/// Holds `run` to an end ahead of any act on the unit or on a file.
fn refused(run: &Run) -> Result<(), String> {
    match run.acts.as_slice() {
        [ended] if ended == &["ended"] && run.status != Some(0) => Ok(()),
        acts => Err(format!("the block went on: {acts:?}")),
    }
}

/// An edit of the standing file, by a rename inside its pair, behind the making of the other pair: the move
/// refuses, toward either pair, and a pair made behind the edit carries it.
fn edited(blocks: &Blocks) -> Result<(), String> {
    let edit = |site: &mut Site, pair: &str| {
        let edit = format!(
            "cd {PAIRS}/{pair} && jq '.population_cap = 7' config.json > config.json.new && \
             mv -T -- config.json.new config.json"
        );
        assert_eq!(site.run(&edit, &[], None).status, Some(0));
    };
    let mut site = paired("pairs-edited", blocks)?;
    site.make(blocks, "two", UP, None);
    edit(&mut site, "one");
    refused(&site.order(blocks, "two", "two", None))?;
    let mut site = upgraded("pairs-edited-behind", blocks)?;
    edit(&mut site, "two");
    refused(&site.order(blocks, "one", "two", None))?;
    site.make(blocks, "three", BACK, None);
    let fields = format!("pair=three\n{}", blocks.fields);
    let named = site.run(&fields, &[("<the kept pair>", "one")], None);
    assert_eq!(named.printed, "[\"population_cap\"]\n");
    site.order(blocks, "three", "three", None);
    runs(&site, "build 1 cap 7")
}

/// A pair that another person made and moved to behind the making of this one: the move of this one refuses.
fn by_another(blocks: &Blocks) -> Result<(), String> {
    let mut site = paired("pairs-another", blocks)?;
    site.make(blocks, "two", UP, None);
    site.make(blocks, "other", UP, None);
    site.order(blocks, "other", "other", None);
    refused(&site.order(blocks, "two", "two", None))
}

/// The answers at the move's question: `no-start` moves the unit and lets no start follow in that shell, and
/// every answer but that one and `yes` changes nothing.
fn answered(blocks: &Blocks) -> Result<(), String> {
    let mut site = paired("pairs-answered", blocks)?;
    site.make(blocks, "two", UP, None);
    for reply in ["no", "", "a hold stands"] {
        site.reply = reply;
        refused(&site.order(blocks, "two", "two", None))?;
    }
    site.reply = "no-start";
    let run = site.order(blocks, "two", "two", None);
    assert!(run.printed.contains("\nmoved\n"), "{}", run.printed);
    let same = run.starts.is_empty().then_some(());
    same.ok_or_else(|| format!("a start of {}", run.starts))
}

/// A shell that released the lock behind its move holds the answer and not the lock, and the start refuses there.
fn released(blocks: &Blocks) -> Result<(), String> {
    let mut site = paired("pairs-released", blocks)?;
    site.make(blocks, "two", UP, None);
    let order = format!("{}{ENTERED}exec 8<&-\n{}", blocks.change, blocks.start);
    let run = site.entered(&order, "two", "two", None);
    assert!(run.printed.contains("\nmoved\n"), "{}", run.printed);
    let same = run.starts.is_empty().then_some(());
    same.ok_or_else(|| format!("a start of {}", run.starts))
}

/// The two former paths stay files on a host whose `current` names no pair.
fn unpaired(blocks: &Blocks) -> Result<(), String> {
    refused(&Site::new("pairs-unpaired").run(&blocks.links, &[], None))
}

/// A pair whose file is of the other build's format: its making ends at the build's refusal, with no list of
/// digests, so no move takes the pair.
fn unloaded(blocks: &Blocks) -> Result<(), String> {
    let mut site = paired("pairs-unloaded", blocks)?;
    let run = site.make(blocks, "two", Source { form: 0, ..UP }, None);
    assert!(run.printed.contains("verdict 2\n"), "{}", run.printed);
    if run.status == Some(0) {
        return Err(format!("made: {}", run.printed));
    }
    refused(&site.order(blocks, "two", "two", None))
}

/// The put-back of a build that was ruled out, behind an upgrade away from it and behind a way back from it. Up to
/// the decision each boot runs the other pair or finds the unit disabled, and the block that starts a pair
/// refuses. Behind the decision the unit is enabled and started on the pair that was chosen.
fn stopped(blocks: &Blocks) -> Result<(), String> {
    for (label, ruled_out, other, runs_other) in [
        ("pairs-stopped-upgrade", "one", "two", NEW),
        ("pairs-stopped-way-back", "two", "one", FORMER),
    ] {
        let mut site = upgraded(label, blocks)?;
        if other == "one" {
            let run = site.order(blocks, other, "two", None);
            site.held(&run, "started", &[NEW, FORMER], FORMER)?;
        }
        let boots = |site: &mut Site, run: &Run| {
            for (act, starts) in site.moments(run) {
                for (who, start) in starts.iter().filter(|(who, _)| *who == "a boot") {
                    let other = matches!(start, Start::Runs(pair) if pair == runs_other);
                    if !other && *start != Start::Rests {
                        return Err(format!("{label}: ahead of `{act}` {who} gives {start:?}"));
                    }
                }
            }
            Ok(())
        };
        site.reply = "no-start";
        let order = [
            &blocks.rest,
            ENTERED,
            &blocks.change,
            ENTERED,
            &blocks.start,
        ]
        .concat();
        let run = site.entered(&order, ruled_out, "two", None);
        assert!(run.printed.contains("\nmoved\n"), "{}", run.printed);
        boots(&mut site, &run)?;
        let [boot, _] = site.behind(&run);
        let running = site.running();
        if boot != Start::Rests || !run.starts.is_empty() || !running.is_empty() {
            let starts = run.starts;
            return Err(format!(
                "{label}: {boot:?}, a start of {starts:?}, the unit runs {running:?}"
            ));
        }
        let order = [&blocks.change, ENTERED, RETURN].concat();
        let run = site.entered(&order, other, "two", None);
        boots(&mut site, &run)?;
        assert!(run.printed.ends_with("started\n"), "{}", run.printed);
        assert_eq!(site.behind(&run)[0], Start::Runs(runs_other.to_owned()));
        runs(&site, runs_other)?;
    }
    Ok(())
}

/// A block under the name of its pair, cut ahead of the act that the number names.
type Step<'a> = &'a dyn Fn(&mut Site, &str, Option<usize>) -> Run;

/// Cuts `step` ahead of each of its acts on the host that `site` holds, and enters `again` behind each cut. It
/// ends whole, a boot and a command by hand then give `end`, and the manager made the start of `end` that
/// `starts` counts and no other.
fn cut_ahead_of_each(
    site: &mut Site,
    step: Step,
    again: Step,
    end: &str,
    starts: usize,
) -> Result<(), String> {
    let kept = format!("kept-{}", site.runs);
    site.copy(&kept, false);
    let acts = step(site, "cut", None).acts;
    for (at, act) in acts.iter().enumerate().take(acts.len() - 1) {
        site.copy(&kept, true);
        let ahead = act.join(" ").replace(&site.host(), "");
        let cut = step(site, "cut", Some(at));
        assert_ne!(cut.status, Some(0), "cut ahead of `{ahead}`");
        let run = again(site, "again", None);
        let behind = site.behind(&run);
        let whole = behind
            .iter()
            .all(|start| *start == Start::Runs(end.to_owned()));
        if run.status != Some(0) || !whole || run.starts != format!("{end}\n").repeat(starts) {
            let (printed, starts) = (run.printed, run.starts);
            return Err(format!(
                "cut ahead of `{ahead}`, then {behind:?}, {starts:?} behind {printed}"
            ));
        }
    }
    site.copy(&kept, true);
    Ok(())
}

/// Each block behind a cut ahead of each of its acts: the making of a pair again under another name, a move and
/// its start again toward their own pair, and an upgrade that is ended by the move back to the former pair.
fn cut(blocks: &Blocks) -> Result<(), String> {
    let first: Step = &|site, pair, cut| site.make(blocks, pair, STOOD, cut);
    let move_first: Step = &|site, _, cut| site.at_rest(blocks, "one", "one", cut);
    let links: Step = &|site, _, cut| site.run(&blocks.links, &[], cut);
    let make: Step = &|site, pair, cut| site.make(blocks, pair, UP, cut);
    let up: Step = &|site, _, cut| site.order(blocks, "two", "two", cut);
    let back: Step = &|site, _, cut| site.order(blocks, "one", "two", cut);
    let mut site = Site::new("pairs-cut");
    cut_ahead_of_each(&mut site, first, first, FORMER, 0)?;
    first(&mut site, "one", None);
    cut_ahead_of_each(&mut site, move_first, move_first, FORMER, 0)?;
    move_first(&mut site, "one", None);
    cut_ahead_of_each(&mut site, links, links, FORMER, 0)?;
    links(&mut site, "one", None);
    cut_ahead_of_each(&mut site, make, make, FORMER, 0)?;
    make(&mut site, "two", None);
    cut_ahead_of_each(&mut site, up, up, NEW, 1)?;
    cut_ahead_of_each(&mut site, up, back, FORMER, 1)?;
    up(&mut site, "two", None);
    cut_ahead_of_each(&mut site, back, back, FORMER, 1)
}

#[test]
fn each_start_at_each_moment_of_the_guide_s_blocks_runs_a_whole_pair() {
    assert_eq!(whole(&blocks()), Ok(()));
}

#[test]
fn a_block_that_was_cut_ahead_of_any_act_ends_whole_when_it_is_entered_again() {
    assert_eq!(cut(&blocks()), Ok(()));
}

#[test]
fn an_edit_behind_the_making_of_a_pair_refuses_its_move_and_goes_with_a_later_pair() {
    assert_eq!(edited(&blocks()), Ok(()));
}

#[test]
fn a_pair_that_another_person_moved_to_is_left_standing() {
    assert_eq!(by_another(&blocks()), Ok(()));
}

#[test]
fn an_answer_that_lets_no_start_follow_moves_the_unit_and_every_other_one_but_yes_changes_nothing()
{
    assert_eq!(answered(&blocks()), Ok(()));
}

#[test]
fn a_shell_that_released_the_lock_starts_nothing() {
    assert_eq!(released(&blocks()), Ok(()));
}

#[test]
fn the_former_paths_become_no_links_while_no_pair_stands() {
    assert_eq!(unpaired(&blocks()), Ok(()));
}

#[test]
fn a_pair_that_its_own_build_refuses_is_taken_by_no_move() {
    assert_eq!(unloaded(&blocks()), Ok(()));
}

#[test]
fn a_build_that_was_ruled_out_is_put_back_under_a_unit_that_no_boot_and_no_block_starts() {
    assert_eq!(stopped(&blocks()), Ok(()));
}

/// Each directory of the pairs and each executable is open to every user, a configuration file keeps the mode of
/// the file it was made from, and every other file is its owner's alone.
#[test]
fn a_pair_has_the_modes_of_the_files_it_was_made_from() {
    let site = upgraded("pairs-modes", &blocks()).unwrap();
    let top = PathBuf::from(format!("{}{PAIRS}", site.host()));
    let mode = |path: &Path| fs::metadata(path).unwrap().mode() & 0o7777;
    assert_eq!(mode(top.parent().unwrap()), 0o755);
    for (name, expected) in [
        (".", 0o755),
        ("two", 0o755),
        ("two/kestrike-reconciler", 0o755),
        ("two/config.json", 0o644),
        ("two/kestrike-reconciler.service", 0o600),
        ("two.sums", 0o600),
        ("two.verdict", 0o600),
    ] {
        assert_eq!(mode(&top.join(name)), expected, "{name}");
    }
    let unit = format!(
        "{}/etc/systemd/system/kestrike-reconciler.service",
        site.host()
    );
    assert_eq!(mode(Path::new(&unit)), 0o644);
}

#[test]
fn two_renames_one_behind_the_other_meet_a_boot_that_refuses_the_pair() {
    let mut site = Site::new("pairs-two-renames");
    let order = "config=/etc/kestrike-reconciler/config.json\n\
                 jq 'del(.replacement) | .format = 2' -- \"$config\" > \"$config.new\" && sync -- \"$config.new\" &&\n\
                 mv -T -- \"$config.new\" \"$config\" &&\n\
                 install -m 0755 -- <the new file> /usr/local/bin/kestrike-reconciler && echo installed\n";
    let run = site.run(order, &[("<the new file>", "@build-2")], None);
    let found = site
        .held(&run, "installed", &[FORMER, NEW], NEW)
        .unwrap_err();
    assert!(
        found.contains(&format!("a boot gives Refuses({FORMER_REFUSES:?})")),
        "{found}"
    );
}

/// The stand-ins refuse in the words of the builds: this build's line over a file of format 1 is the built
/// program's own, and the former build's is the one that the guide quotes.
#[test]
fn the_stand_ins_refuse_the_other_format_in_the_words_of_the_builds() {
    let scratch = Scratch::new("pairs-words");
    let config = scratch.config(|config| config["format"] = json!(1));
    let output = command("run", &config);
    let line = format!(
        "kestrike-reconciler: {}: {THIS_REFUSES}\n",
        config.display()
    );
    assert_eq!((output.status.code(), stderr(&output)), (Some(2), line));
    assert!(guide().contains(&format!("`{FORMER_REFUSES}`")));
}

/// A wrong form of a block: what it is, the block, the words that it loses, the words in their place, the check
/// that refuses it and what that check finds.
type Wrong = (
    &'static str,
    fn(&mut Blocks) -> &mut String,
    &'static str,
    &'static str,
    fn(&Blocks) -> Result<(), String>,
    &'static str,
);

#[test]
fn each_wrong_form_of_a_block_is_refused_by_the_moment_that_it_breaks() {
    let wrong: [Wrong; 19] = [
        (
            "a pair with no sync of its files",
            |blocks| &mut blocks.make,
            "sync -- \"$pairs/$pair\"/* \"$pairs/$pair\" ",
            "sync -- \"$pairs/$pair\" ",
            whole,
            "a boot gives Refuses(\"configuration file: unread\")",
        ),
        (
            "the directory of the pairs with no sync of its own name",
            |blocks| &mut blocks.make,
            " \"${pairs%/*}\" \"${pairs%/*/*}\" &&",
            " &&",
            whole,
            "a boot gives Lacks(\"no whole executable\")",
        ),
        (
            "a unit file that is not turned to its pair",
            |blocks| &mut blocks.make,
            "sed \"s|^ExecStart=.*|",
            "sed \"s|^ExecStart=none|",
            whole,
            "no `started`",
        ),
        (
            "a pair that its build refused",
            |blocks| &mut blocks.make,
            "[ \"$x\" -eq 0 ] || [ \"$x\" -eq 5 ]",
            "true",
            unloaded,
            "made",
        ),
        (
            "the unit file written over its own name",
            |blocks| &mut blocks.change,
            "\"$unit.next\" && sync -- \"$unit.next\" &&\n  mv -T -- \"$unit.next\" \"$unit\" &&",
            "\"$unit\" &&",
            whole,
            "ahead of `install removed` a boot gives Lacks(\"no unit file\")",
        ),
        (
            "the unit file renamed ahead of its sync",
            |blocks| &mut blocks.change,
            " && sync -- \"$unit.next\" &&",
            " &&",
            whole,
            "a boot gives Lacks(\"a unit file with no command\")",
        ),
        (
            "the unit file's rename with no sync behind it",
            |blocks| &mut blocks.change,
            " && sync -- \"${unit%/*}\" &&",
            " &&",
            whole,
            "ahead of `ended` a boot gives Runs(\"build 1 cap null\")",
        ),
        (
            "a service manager that read no new unit file",
            |blocks| &mut blocks.change,
            " && systemctl daemon-reload &&",
            " &&",
            whole,
            "no `started`",
        ),
        (
            "`current` moved into the directory that it names",
            |blocks| &mut blocks.change,
            "mv -T -- \"$pairs/current.next\"",
            "mv -- \"$pairs/current.next\"",
            whole,
            "ahead of `ended` a command by hand gives Runs(\"build 1 cap null\")",
        ),
        (
            "a link made inside the pair that a cut move left named",
            |blocks| &mut blocks.change,
            "ln -sfT -- \"$pair\"",
            "ln -sf -- \"$pair\"",
            cut,
            "Runs(\"build 2 cap null\")]",
        ),
        (
            "a move with no read of the files",
            |blocks| &mut blocks.change,
            "  sha256sum --check --quiet -- \"$pairs/$made.sums\" &&\n",
            "",
            edited,
            "the block went on",
        ),
        (
            "a move with no read of the pair that the unit file names",
            |blocks| &mut blocks.change,
            " && grep -q -- \"  $config\\$\" \"$pairs/$made.sums\"",
            "",
            by_another,
            "the block went on",
        ),
        (
            "a start that no read of the holds stands behind",
            |blocks| &mut blocks.start,
            "[ \"$reply\" = yes ] && ",
            "",
            answered,
            "a start of build 2",
        ),
        (
            "a start with no read of the lock",
            |blocks| &mut blocks.start,
            " && [ /dev/fd/8 -ef \"$hold\" ] &&",
            " &&",
            released,
            "a start of build 2",
        ),
        (
            "links that no pair stands behind",
            |blocks| &mut blocks.links,
            "[ -f \"$pairs/current/kestrike-reconciler\" ] && [ -f \"$pairs/current/config.json\" ] &&\n",
            "",
            unpaired,
            "the block went on",
        ),
        (
            "a start in the place of the restart",
            |blocks| &mut blocks.start,
            "systemctl restart",
            "systemctl start",
            whole,
            "the unit runs a run of the former pair",
        ),
        (
            "a ruled-out build put back under an enabled unit",
            |blocks| &mut blocks.rest,
            "systemctl disable kestrike-reconciler && sync -f /etc/systemd/system && \
             systemctl stop kestrike-reconciler && \
             [ \"$(systemctl is-enabled kestrike-reconciler)\" = disabled ]",
            "systemctl stop kestrike-reconciler",
            stopped,
            "a boot gives Runs(\"build 1 cap null\")",
        ),
        (
            "a disable that no sync wrote out",
            |blocks| &mut blocks.rest,
            " && sync -f /etc/systemd/system &&",
            " &&",
            stopped,
            "a boot gives Runs(\"build 1 cap null\")",
        ),
        (
            "a ruled-out build put back under a unit that runs",
            |blocks| &mut blocks.rest,
            " && systemctl stop kestrike-reconciler &&",
            " &&",
            stopped,
            "the unit runs \"build 2 cap null\"",
        ),
    ];
    for (form, block, from, to, check, finding) in wrong {
        let mut blocks = blocks();
        let text = block(&mut blocks);
        assert_eq!(text.matches(from).count(), 1, "{form}");
        *text = text.replace(from, to);
        match check(&blocks) {
            Err(found) => assert!(found.contains(finding), "{form}: {found}"),
            Ok(()) => panic!("{form}: no moment breaks"),
        }
    }
}
