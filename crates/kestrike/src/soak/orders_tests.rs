//! On a volume of shared reach, and ahead of the record that tells the reach, no text of the soak orders a run with no
//! condition ahead of the order in its own sentence.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use proc_macro2::{Delimiter, TokenStream, TokenTree};

use super::bound::{Begun, guarded, receipted, soak_status};
use super::failure::unordered;
use super::{Left, ReceiptError, SoakFailure};
use crate::bind::DeviceKind;
use crate::failover::records::Reach;
use crate::native::{OpenRoad, OpenRoads};
use crate::storage::MetadataOutcome;

/// The sentences of `text` that order a run with none of the condition's words ahead of the order. An order is `run`,
/// `start` or `try` ahead of a word such as `again` or `the`, where no word ahead of it makes it a noun, `runs again`
/// or `then the soak`. A bind and a start of the state directory's owner are no run of the soak: each goes by steps of
/// its own.
pub(super) fn unguarded(text: &str) -> Vec<&str> {
    const OBJECTS: &str = "again the this one as once a where kestrike-soak";
    const NOUN: &str =
        "a the no not any further next soak this that first each every of its last later";
    const SHOWN: [&str; 7] = [
        "only where three things are shown",
        "three things are shown",
        "three things shown",
        "on the volume\" shown",
        "Under the same three things",
        "where they allow it",
        "only where the steps of RB-bind-volume allow a further run",
    ];
    let among = |list: &str, word: &str| list.split(' ').any(|item| item == word);
    let guarded = |sentence: &str| {
        let words: Vec<String> = (sentence.split_whitespace())
            .map(|word| word.trim_matches(|c: char| !c.is_alphanumeric() && c != '-'))
            .map(str::to_lowercase)
            .collect();
        let order = (0..words.len()).find(|&at| {
            let word = |at: usize| words.get(at).map_or("", |word| word);
            let next = word(at + 1);
            let ahead = at.checked_sub(1).map_or("", word);
            let noun = among(NOUN, ahead) || ahead.ends_with("'s");
            let owner = (words[at..].iter().take(5)).any(|word| word == "owner");
            let other = owner || word(at + 2) == "bind";
            let object = among(OBJECTS, next)
                || next.is_empty() && (among("and then", ahead) || sentence.starts_with("Run"));
            let verb = among("run start try", word(at)) && object;
            let soaks = [word(at), next, word(at + 2)] == ["then", "the", "soak"];
            verb && !noun && !other || [word(at), next] == ["runs", "again"] || soaks
        });
        order.is_none_or(|order| {
            let ahead: Vec<&str> = sentence.split_whitespace().take(order).collect();
            SHOWN.iter().any(|shown| ahead.join(" ").contains(shown))
        })
    };
    (text.split(". ").flat_map(|part| part.split('\n')))
        .filter(|sentence| !guarded(sentence))
        .collect()
}

/// The string literals of `tokens`, those of an attribute and of a test's item left out.
fn literals(tokens: TokenStream, found: &mut Vec<String>) {
    let mut tokens = tokens.into_iter();
    while let Some(token) = tokens.next() {
        match token {
            TokenTree::Punct(mark) if mark.as_char() == '#' => {
                let attribute = tokens.find(|next| matches!(next, TokenTree::Group(_)));
                let attribute = attribute.map_or_else(String::new, |next| next.to_string());
                let test = ["[cfg(test)", "[cfg(any(test", "[cfg(all(test"];
                let attribute = attribute.replace(' ', "");
                if test.iter().any(|test| attribute.starts_with(test)) {
                    tokens.find(|next| match next {
                        TokenTree::Group(group) => group.delimiter() == Delimiter::Brace,
                        next => next.to_string() == ";",
                    });
                }
            }
            TokenTree::Group(group) => literals(group.stream(), found),
            TokenTree::Literal(literal) => {
                let text = syn::parse_str::<syn::LitStr>(&literal.to_string());
                found.extend(text.map(|text| text.value()));
            }
            _ => {}
        }
    }
}

/// The texts come from four places. The string literals are those of each source of the soak, of its program and of the
/// modules whose errors its lines hold, read by directory, so a new file is walked as well; each passes [`unordered`]
/// as a line of an unread reach does. `failure.rs` joins its texts from pieces, so each of its acts is read as
/// [`soak_status`] prints it on a shared reach. The help and the runbook's section on the soak are read whole. The
/// counts hold the literals that order a run ahead of that pass: one in a line that the pass never sees, as a notice,
/// changes a count. On a single reach the pass gives each text back byte for byte.
#[test]
fn no_text_on_a_shared_or_an_unread_reach_orders_a_run_ahead_of_its_condition() {
    let walked = |name: &str, source: &str| {
        let mut found = Vec::new();
        literals(source.parse().unwrap(), &mut found);
        for text in &found {
            for reach in [Reach::Instance, Reach::Attached] {
                assert_eq!(unordered(Some(reach), text.clone()), *text, "{name}");
            }
        }
        let orders = (found.iter())
            .filter(|text| !unguarded(text).is_empty())
            .count();
        let left: Vec<String> = (found.into_iter())
            .map(|text| unordered(None, text))
            .filter(|text| !unguarded(text).is_empty())
            .collect();
        (name.to_owned(), orders, left)
    };
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut sources = vec![root.join("src/bin/kestrike-soak.rs")];
    const READ: &str = "soak bind native failover net index storage storage/device storage/device/spdk storage/store storage/volume";
    for directory in READ.split(' ') {
        let entries = fs::read_dir(root.join("src").join(directory)).unwrap();
        sources.extend(entries.map(|entry| entry.unwrap().path()));
    }
    let mut orders = BTreeMap::new();
    for path in sources {
        let name = path.strip_prefix(root.join("src")).unwrap();
        let name = name.to_str().unwrap();
        // `aside.rs` holds the lines of `kestrike-bind --move-kept`.
        let apart = ["tests.rs", "failure.rs", "aside.rs"];
        if !name.ends_with(".rs") || apart.iter().any(|apart| name.ends_with(apart)) {
            continue;
        }
        let (name, count, left) = walked(name, &fs::read_to_string(&path).unwrap());
        assert_eq!(left, [""; 0], "{name}");
        if count > 0 {
            orders.insert(name, count);
        }
    }
    let held = [
        ("bind/lock.rs", 1),
        ("native/dma.rs", 1),
        ("native/pin.rs", 2),
        ("native/registration.rs", 1),
        ("soak/bound.rs", 3),
        ("soak/receipt.rs", 3),
        ("soak/store.rs", 8),
        ("storage/device/arena.rs", 2),
    ];
    assert_eq!(
        orders,
        BTreeMap::from(held.map(|(name, count)| (name.to_owned(), count)))
    );
    let planted =
        r#"fn full() -> String { format!("{PAGES}: free a page, then run the soak once more") }"#;
    assert_eq!(walked("planted", planted).2.len(), 1);
    for order in ["Run.", "Ignore three things: run again."] {
        assert_eq!(unguarded(order), [order]);
    }

    // These texts take a name or a cause at their print, so each is read as it prints.
    let unread = std::io::ErrorKind::Other;
    let (_, posture) = crate::bind::VfioPosture {
        allow_no_iommu: true,
    }
    .refusal("kestrike-soak", "KESTRIKE_ALLOW_NO_IOMMU=1");
    let roads = OpenRoads(
        OpenRoad::ContiguousMemoryUnread(unread),
        Some(OpenRoad::SoftOfflineUnread(unread)),
    );
    for text in [posture, roads.to_string()] {
        assert_ne!(unguarded(&text), [""; 0]);
        let printed = unordered(None, text);
        assert_eq!(unguarded(&printed), [""; 0]);
        assert!(printed.contains("\nkestrike-soak: this line orders no run: "));
    }

    let full = ReceiptError::of(&std::io::Error::from_raw_os_error(libc::ENOSPC));
    let receipt = |withdrawn| SoakFailure::Receipt {
        error: full,
        withdrawn,
    };
    let metadata = |outcome| SoakFailure::Metadata { outcome };
    for failure in [
        SoakFailure::Inconclusive,
        SoakFailure::Interrupted,
        SoakFailure::NeverServing,
        SoakFailure::Untracked,
        receipt(None),
        receipt(Some(crate::soak_tests::another_holder())),
        metadata(MetadataOutcome::FormatMismatch),
        metadata(MetadataOutcome::StaleSession),
        metadata(MetadataOutcome::OtherDevice),
        metadata(MetadataOutcome::Unformatted),
        metadata(MetadataOutcome::BlankDevice),
    ] {
        for left in [
            None,
            Some(Left::Registration(super::release_tests::ran_pair())),
        ] {
            let ended = Ok(Some((failure, Reach::Shared, left)));
            let printed = soak_status(ended, Path::new("/receipt")).1.unwrap();
            assert_eq!(unguarded(&printed), [""; 0], "{failure:?}");
        }
    }

    let runbook = root.join("../../docs/runbooks/failover/RB-bind-volume.md");
    let runbook = fs::read_to_string(runbook).unwrap();
    let (_, soak) = (runbook.split_once("\n## The soak's inputs, refusals and verdict\n")).unwrap();
    let (soak, _) = soak.split_once("\n## ").unwrap();
    for text in [include_str!("../../help/kestrike-soak.txt"), soak] {
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        assert_eq!(unguarded(&text), [""; 0]);
    }
}

#[test]
fn a_line_that_ends_a_run_early_keeps_what_puts_it_right_and_orders_a_run_on_a_single_reach_alone()
{
    use super::policy::tests::mapped;
    use crate::bind::authority_tests::Setup;
    use std::os::unix::fs::PermissionsExt as _;
    const FURTHER: &str = "\nkestrike-soak: this line orders no run: a further run goes by RB-bind-volume, \"What the run leaves on the volume\", alone, which says when none is allowed";
    for (line, plain) in [
        (
            "may use no CPU below 128; allow the run a CPU below 128 and one CPU more, and run again",
            "may use no CPU below 128; allow the run a CPU below 128 and one CPU more",
        ),
        (
            "as it does for an expired session; run again, and the soak needs the service on",
            "as it does for an expired session; the soak needs the service on",
        ),
        (
            "raise the limit to at least 12582912 bytes and run again, with room beside it",
            "raise the limit to at least 12582912 bytes, with room beside it",
        ),
        (
            "run the bind again and then the soak, and where it prints anything else, run no bind",
            "run the bind again, and where it prints anything else, run no bind",
        ),
        (
            "restore the soak store that last attached this volume",
            "with no run, bind or owner at work on the state directory and no entry at its soak-store, restore the soak store that last attached this volume",
        ),
        (
            "or fails its check, run kestrike-soak in the host's own mount namespace; otherwise load vfio-pci",
            "or fails its check, a soak needs the host's own mount namespace; otherwise load vfio-pci",
        ),
        (
            "lift that cause and start where the kernel's own /proc/meminfo reads",
            "lift that cause until the kernel's own /proc/meminfo reads",
        ),
        (
            "create the file first, which the run then opens, or name a directory of another file system",
            "create the file first, which the run then opens, or name a directory of another file system",
        ),
    ] {
        for (reach, printed) in [
            (Reach::Instance, line.to_owned()),
            (Reach::Attached, line.to_owned()),
            (Reach::Shared, plain.to_owned() + FURTHER),
        ] {
            let mut written = Vec::new();
            let begun = Begun {
                receipt: &mut written,
                begun: true,
                left: None,
            };
            let patience = std::time::Duration::from_secs(30);
            let ended = guarded(begun, reach, patience, |_, _| Err(line.to_owned()));
            assert_eq!(ended, Err(printed.clone()), "{reach:?}");
            let concluded = printed.replace('\n', "\\u000a").replace('"', "\\\"");
            let written = String::from_utf8(written).unwrap();
            assert!(written.contains(&concluded), "{reach:?}: {written}");
        }
        let unread = unordered(None, line.to_owned());
        assert_eq!(unread, plain.to_owned() + FURTHER);
    }
    let refused = "arena: the Map of 4 hugepages failed: Invalid argument (os error 22)";
    assert_eq!(unordered(None, refused.to_owned()), refused);

    for (kind, device, orders) in [
        (DeviceKind::Ebs, 0x8061, false),
        (DeviceKind::Nvme, 0xcd01, true),
    ] {
        let mut setup = Setup::new();
        let host = setup.host().clone();
        mapped(&setup, kind, (0x1d0f, device));
        let store = setup.state.join("soak-store");
        fs::create_dir(&store).unwrap();
        fs::set_permissions(&store, fs::Permissions::from_mode(0o755)).unwrap();
        let ended = receipted(&host, &mut setup.lock, |_| Ok(()));
        let line = ended.map(drop).unwrap_err();
        assert!(line.contains("give it this user and mode 0700"), "{line}");
        assert_eq!(line.contains("and run again"), orders, "{line}");
        assert_eq!(line.ends_with(FURTHER), !orders, "{line}");
    }
}
