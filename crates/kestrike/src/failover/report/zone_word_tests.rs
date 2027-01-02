use core::num::NonZeroU64;

use super::{BODY, HEAD, LABEL, Listed, Unheld, VERSION, WORD_LEN, ZoneWord, ZoneWords, judge};
use crate::failover::assignment::{self, Assignment, hmac};
use crate::failover::assignment_tests::sample;
use crate::failover::attachments::InstanceId;
use crate::failover::records::{Host, VolumeId};
use crate::failover::report::tests::{replacement_restarting, unhex, writer_for};
use crate::failover::report::{DOMAIN, Reader, ReportError, ReportKey};

/// The zone's name in the service's configuration.
const ZONE: &str = "us-east-1a";

fn host(number: u64) -> Host {
    Host::new(number).expect("a nonzero host number")
}

/// The host key of the host the directory lists under `number`.
fn key(number: u64) -> [u8; 32] {
    [number as u8; 32]
}

fn instance(number: u64) -> String {
    format!("i-{number:017x}")
}

fn volume(number: u64) -> String {
    format!("vol-{number:017x}")
}

fn named(volume: &str) -> VolumeId {
    VolumeId::new(volume).expect("a volume's name")
}

/// The word under `number` that the host holding `key` makes: the word of an assignment for `instance`, `volume`
/// and `zone` that verifies under `key`, sealed under the report key of `key`.
fn word(number: u64, key: &[u8; 32], instance: &str, volume: &str, zone: &str) -> Vec<u8> {
    let stated = Assignment {
        instance: instance.into(),
        volume: volume.into(),
        az: zone.into(),
        ..sample()
    };
    let signed = stated.sign(key).expect("a signed assignment");
    let verified = assignment::verify(&signed, key).expect("the assignment verifies under its key");
    ZoneWord::of(&verified, host(number))
        .sealed(&ReportKey::derive(key))
        .to_vec()
}

/// The word of host `number` for its own instance and volume in [`ZONE`], under its own key.
fn own(number: u64) -> Vec<u8> {
    word(
        number,
        &key(number),
        &instance(number),
        &volume(number),
        ZONE,
    )
}

/// `body` with the seal the reference HMAC gives it under the report key of `key` and `label`.
fn sealed(body: &[u8], key: &[u8; 32], label: &[u8; 16]) -> Vec<u8> {
    let seal = hmac(&ReportKey::derive(key).0, &[label, body]);
    [body, &seal[..]].concat()
}

/// The volume's field of a word.
const VOLUME: core::ops::Range<usize> = HEAD + 64..HEAD + 128;

/// The word under `number` that states no volume, as the host holding `key` seals it: the body of that number's
/// own word with the volume's field zero throughout, under the reference HMAC's seal. The case lays the form
/// out itself, so its bytes are no maker's.
fn bare(number: u64, key: &[u8; 32]) -> Vec<u8> {
    let mut body = own(number)[..BODY].to_vec();
    body[VOLUME].fill(0);
    sealed(&body, key, LABEL)
}

/// The directory's hosts 11, 12 and 13, each with its instance and the report key of its host key.
fn listing() -> Vec<Listed> {
    let listed = |number| Listed {
        host: host(number),
        instance: InstanceId::new(&instance(number)).expect("an instance's name"),
        key: ReportKey::derive(&key(number)),
    };
    [11, 12, 13].map(listed).to_vec()
}

fn judged(words: &[Vec<u8>]) -> ZoneWords {
    let words: Vec<&[u8]> = words.iter().map(Vec::as_slice).collect();
    judge(&words, &listing(), ZONE)
}

/// The answers of hosts 11, 12 and 13 where 11 and 13 hold and 12 reads `twelve`.
fn answers(twelve: Result<(), Unheld>) -> [(Host, Result<(), Unheld>); 3] {
    [(host(11), Ok(())), (host(12), twelve), (host(13), Ok(()))]
}

/// ZONE-WHOLE, the whole set: each of the three listed hosts gives its word, each holds, the zone's answer is
/// yes, and the yes names each host's volume. A judgment that answers no for a whole set fails here.
#[test]
fn the_words_of_every_listed_host_hold_and_the_zone_s_answer_is_yes() {
    let zone = judged(&[own(11), own(12), own(13)]);
    assert_eq!(zone.hosts(), answers(Ok(())));
    assert!(zone.holds());
    for number in [11, 12, 13] {
        assert!(zone.names(&named(&volume(number))), "host {number}");
    }
}

/// ZONE-WHOLE: with the word of one host of three missing, that host reads `None` and the zone's answer is no. A
/// judgment that counts the words it was given, and not the hosts the directory lists, answers yes here. Behind
/// a no the answer names no volume, a holding host's own included (YES-NAMES-VOLUMES).
#[test]
fn one_word_missing_of_three_hosts_is_a_no_that_names_no_volume() {
    let zone = judged(&[own(11), own(13)]);
    assert_eq!(zone.hosts(), answers(Err(Unheld::None)));
    assert!(!zone.holds(), "one word missing of three hosts");
    assert!(!zone.names(&named(&volume(11))));
}

/// WORD-SEALED: a word that names host 12 and states host 12's instance, sealed by the host that holds host 13's
/// key, does not verify under the report key the directory lists for host 12. A judgment that checks a seal
/// under any listed key, or none, takes it.
#[test]
fn a_word_sealed_under_another_host_s_key_reads_seal() {
    let forged = word(12, &key(13), &instance(12), &volume(12), ZONE);
    let zone = judged(&[own(11), forged, own(13)]);
    assert_eq!(zone.hosts(), answers(Err(Unheld::Seal)));
    assert!(!zone.holds(), "a word sealed under another host's key");
}

/// ZONE-WHOLE: host 12's key sealed a word for the instance that stood under its number before, and the
/// directory lists the instance that replaced it. A judgment that checks the seal alone takes it.
#[test]
fn a_word_of_the_instance_that_stood_there_before_reads_instance() {
    let earlier = word(12, &key(12), "i-0000000000000000a", &volume(12), ZONE);
    let zone = judged(&[own(11), earlier, own(13)]);
    assert_eq!(zone.hosts(), answers(Err(Unheld::Instance)));
    assert!(
        !zone.holds(),
        "a word of the instance that stood there before"
    );
}

/// ZONE-WHOLE: host 12's word states the neighbouring zone, whose name differs in its last letter. A judgment
/// that reads no zone, or compares a prefix, takes it.
#[test]
fn a_word_of_another_zone_reads_zone() {
    let elsewhere = word(12, &key(12), &instance(12), &volume(12), "us-east-1b");
    let zone = judged(&[own(11), elsewhere, own(13)]);
    assert_eq!(zone.hosts(), answers(Err(Unheld::Zone)));
    assert!(!zone.holds(), "a word of another zone");
}

/// WORD-SEALED: no report verifies as a word and no word as a report, under one key. Host 12's sealed report,
/// given in the place of its word, names no host as a word does, so host 12 reads `None`. The word's own body
/// under the seal a report carries, the report's label over it, reads `Seal`: a judgment that seals a word under
/// the report's label takes it. And the report reader refuses host 12's word at its magic.
#[test]
fn a_report_s_bytes_given_as_a_word_hold_for_no_host() {
    let (state, entries) = replacement_restarting();
    let period = NonZeroU64::new(1_000).expect("a period");
    let report = writer_for(host(12), &key(12), [0x5A; 16], period)
        .seal(&state, &entries, 1_750_000_000_000_000, 0)
        .expect("a sealed report");
    let zone = judged(&[own(11), report, own(13)]);
    assert_eq!(zone.hosts(), answers(Err(Unheld::None)));

    let as_report = sealed(&own(12)[..BODY], &key(12), DOMAIN);
    let zone = judged(&[own(11), as_report, own(13)]);
    assert_eq!(zone.hosts(), answers(Err(Unheld::Seal)));
    assert!(!zone.holds(), "a report's bytes given as a word");

    let read = Reader::default().accept(&own(12), |_| Some(ReportKey::derive(&key(12))));
    assert_eq!(read.err(), Some(ReportError::Magic));
}

/// YES-NAMES-VOLUMES: behind a yes, the answer names the volumes the words state and no other, so a plan that
/// holds a volume no word names is not carried out. A judgment whose yes names every volume answers true for
/// the fourth volume here.
#[test]
fn a_volume_that_no_word_names_is_not_named_behind_a_yes() {
    let zone = judged(&[own(11), own(12), own(13)]);
    assert!(zone.holds());
    assert!(zone.names(&named(&volume(12))));
    assert!(
        !zone.names(&named(&volume(14))),
        "a volume that no word names"
    );
    assert!(!zone.names(&named("vol-0")));
}

/// The bytes of one word as the form gives them, laid out by hand: the magic, version 1, host 7, and the three
/// texts of the sample assignment with zero bytes to the end of each 64-byte field, then the seal, which
/// `openssl` computed as HMAC-SHA256 over the label `ebs-zone-word-01` and those 206 bytes under the report
/// key, itself HMAC-SHA256 of `ebs-host-report-key` under the host key of 32 bytes 0x42. The sealer writes
/// exactly these bytes, and the judgment takes them.
#[test]
fn a_word_s_bytes_are_the_form_s_as_written_out_by_hand() {
    let by_hand = unhex(concat!(
        "5a575244",
        "0001",
        "0000000000000007",
        "692d303132333435363738396162636465663000000000000000000000000000",
        "0000000000000000000000000000000000000000000000000000000000000000",
        "766f6c2d30313233343536373839616263646566300000000000000000000000",
        "0000000000000000000000000000000000000000000000000000000000000000",
        "75732d656173742d316100000000000000000000000000000000000000000000",
        "0000000000000000000000000000000000000000000000000000000000000000",
        "9ec7ebd0c32d47d1edf9b6b223191360d304051be8d8189188fc15b883a287a8",
    ));
    assert_eq!(by_hand.len(), WORD_LEN);
    let sample = sample();
    let made = word(7, &[0x42; 32], &sample.instance, &sample.volume, &sample.az);
    assert_eq!(made, by_hand);
    let listed = Listed {
        host: host(7),
        instance: InstanceId::new(&sample.instance).expect("an instance's name"),
        key: ReportKey::derive(&[0x42; 32]),
    };
    let zone = judge(&[&by_hand], &[listed], &sample.az);
    assert_eq!(zone.hosts(), [(host(7), Ok(()))]);
    assert!(zone.names(&named(&sample.volume)));
}

/// WORD-FORM: another version, a byte too many and a byte too few are each turned down, and each still names
/// its host, which reads `Bytes`. The word of version 2 carries a seal that holds over its bytes, and the longer
/// word carries its whole self ahead of the added byte, so a judgment that reads no version, or the seal at its
/// place with no look at the length, takes them.
#[test]
fn another_version_a_byte_too_many_and_a_byte_too_few_are_each_turned_down() {
    let whole = own(12);
    let mut later = whole[..BODY].to_vec();
    later[4..6].copy_from_slice(&(VERSION + 1).to_be_bytes());
    let later = sealed(&later, &key(12), LABEL);
    let longer = [&whole[..], &[0]].concat();
    let shorter = whole[..WORD_LEN - 1].to_vec();
    for (bytes, row) in [
        (later, "version 2"),
        (longer, "a byte too many"),
        (shorter, "a byte too few"),
    ] {
        let zone = judged(&[own(11), bytes, own(13)]);
        assert_eq!(zone.hosts(), answers(Err(Unheld::Bytes)), "{row}");
        assert!(!zone.holds(), "{row}");
    }
}

/// WORD-FORM: a text outside the codec's rule, here an instance field with a byte behind its zero padding, reads
/// `Bytes` behind a seal that holds over it.
#[test]
fn a_text_outside_its_rule_reads_bytes_behind_a_seal_that_holds() {
    let mut body = own(12)[..BODY].to_vec();
    body[HEAD + 63] = b'x';
    let zone = judged(&[own(11), sealed(&body, &key(12), LABEL), own(13)]);
    assert_eq!(zone.hosts(), answers(Err(Unheld::Bytes)));
}

/// ZONE-WHOLE: a word of a host the directory does not list, and bytes that name no host, give no volume and
/// change no answer: the three listed hosts hold beside them, and the yes does not name the unlisted host's
/// volume.
#[test]
fn a_word_of_an_unlisted_host_gives_nothing_and_breaks_nothing() {
    let zone = judged(&[
        own(14),
        own(11),
        own(12),
        vec![0; WORD_LEN],
        own(13),
        Vec::new(),
    ]);
    assert_eq!(zone.hosts(), answers(Ok(())));
    assert!(zone.holds());
    assert!(!zone.names(&named(&volume(14))));
}

/// ZONE-WHOLE: a host with two disks gives a word for each, and the yes names both volumes. Where its second
/// word fails, that word is the host's reason, whatever its first word holds.
#[test]
fn a_host_with_two_disks_gives_a_word_for_each_and_each_has_to_hold() {
    let second = |zone| word(12, &key(12), &instance(12), &volume(0x2b), zone);
    let zone = judged(&[own(11), own(12), second(ZONE), own(13)]);
    assert_eq!(zone.hosts(), answers(Ok(())));
    assert!(zone.names(&named(&volume(12))) && zone.names(&named(&volume(0x2b))));

    let zone = judged(&[own(11), own(12), second("us-east-1b"), own(13)]);
    assert_eq!(zone.hosts(), answers(Err(Unheld::Zone)));
    assert!(!zone.names(&named(&volume(12))));
}

/// ZONE-WHOLE: a directory that lists no host gives no yes, whatever words stand.
#[test]
fn a_directory_that_lists_no_host_gives_no_yes() {
    let word = own(11);
    let zone = judge(&[&word], &[], ZONE);
    assert!(zone.hosts().is_empty());
    assert!(!zone.holds());
    assert!(!zone.names(&named(&volume(11))));
}

/// WORD-ENDS-WITH-ITS-ENTRY: the same three words over a directory that no longer lists host 12. Its word names
/// no listed host, so the zone's answer rests on hosts 11 and 13 alone and the volume that host 12 alone named
/// is named by nobody. A judgment that takes the volume of every word it can read names it still.
#[test]
fn a_word_whose_host_left_the_directory_names_no_volume() {
    let words = [own(11), own(12), own(13)];
    let words: Vec<&[u8]> = words.iter().map(Vec::as_slice).collect();
    let mut listed = listing();
    listed.remove(1);
    let zone = judge(&words, &listed, ZONE);
    assert_eq!(zone.hosts(), [(host(11), Ok(())), (host(13), Ok(()))]);
    assert!(zone.holds());
    assert!(zone.names(&named(&volume(11))) && zone.names(&named(&volume(13))));
    assert!(!zone.names(&named(&volume(12))));
}

/// YES-NAMES-VOLUMES: host 13 holds no volume and says so, in a word whose volume field is zero throughout,
/// beside two hosts that give their full words. The whole set holds, the yes names the two volumes, and it names
/// none for host 13. A judgment that takes a word only with a volume's text reads host 13 as `Bytes` and
/// answers no for a zone of hosts that are all the lab's own.
#[test]
fn a_host_that_holds_no_volume_gives_a_word_that_holds_and_names_none() {
    let zone = judged(&[own(11), own(12), bare(13, &key(13))]);
    assert_eq!(zone.hosts(), answers(Ok(())));
    assert!(zone.holds());
    assert!(zone.names(&named(&volume(11))) && zone.names(&named(&volume(12))));
    assert!(!zone.names(&named(&volume(13))));
}

/// WORD-FORM and WORD-SEALED over the word that states no volume. Bytes in the volume's field that are neither
/// zero throughout nor a text, here one letter behind five zero bytes, read `Bytes`: a judgment that takes a
/// field for empty by its first byte would hold a word whose field no rule reads. And the word of no volume
/// that host 13's key seals under host 12's number reads `Seal` for host 12.
#[test]
fn a_word_of_no_volume_with_bytes_in_that_field_or_under_another_host_s_number_does_not_hold() {
    let mut body = bare(12, &key(12))[..BODY].to_vec();
    body[VOLUME.start + 5] = b'x';
    let zone = judged(&[own(11), sealed(&body, &key(12), LABEL), own(13)]);
    assert_eq!(zone.hosts(), answers(Err(Unheld::Bytes)));
    assert!(!zone.holds());

    let zone = judged(&[own(11), bare(12, &key(13)), own(13)]);
    assert_eq!(zone.hosts(), answers(Err(Unheld::Seal)));
    assert!(!zone.holds());
}

/// ZONE-WHOLE over the word that states no volume: it holds under every rule of a full word. Host 12's word of
/// no volume that states the instance that stood under its number before reads `Instance`, and the one that
/// states the neighbouring zone reads `Zone`, each under host 12's own seal. A judgment that reads a word of no
/// volume as holding by its seal alone takes both.
#[test]
fn a_word_of_no_volume_of_another_instance_or_zone_does_not_hold() {
    let stating = |instance: &str, zone: &str| {
        let mut body = word(12, &key(12), instance, &volume(12), zone)[..BODY].to_vec();
        body[VOLUME].fill(0);
        sealed(&body, &key(12), LABEL)
    };
    let earlier = stating("i-0000000000000000a", ZONE);
    let zone = judged(&[own(11), earlier, own(13)]);
    assert_eq!(zone.hosts(), answers(Err(Unheld::Instance)));
    assert!(!zone.holds());

    let elsewhere = stating(&instance(12), "us-east-1b");
    let zone = judged(&[own(11), elsewhere, own(13)]);
    assert_eq!(zone.hosts(), answers(Err(Unheld::Zone)));
    assert!(!zone.holds());
}

/// YES-NAMES-VOLUMES: each of the three listed hosts gives the word of no volume. Every host holds, the zone's
/// answer is yes, and the yes names no volume, each host's own among them. A judgment that gives a yes only
/// where a word names a volume answers no here.
#[test]
fn a_yes_over_words_of_no_volume_alone_names_no_volume() {
    let zone = judged(&[11, 12, 13].map(|number| bare(number, &key(number))));
    assert_eq!(zone.hosts(), answers(Ok(())));
    assert!(zone.holds());
    for number in [11, 12, 13] {
        assert!(!zone.names(&named(&volume(number))), "host {number}");
    }
}

/// YES-NAMES-VOLUMES: host 12 holds a volume and hands in the word that states none. The judgment does not see
/// the volume: the word holds for host 12 and the zone's answer is yes. Nobody names host 12's volume, so a
/// plan that holds it is not carried out, while the volumes of the two full words stay named.
#[test]
fn a_full_host_that_hands_in_the_word_of_no_volume_leaves_its_volume_unnamed() {
    let zone = judged(&[own(11), bare(12, &key(12)), own(13)]);
    assert_eq!(zone.hosts(), answers(Ok(())));
    assert!(zone.holds());
    assert!(!zone.names(&named(&volume(12))));
    assert!(zone.names(&named(&volume(11))) && zone.names(&named(&volume(13))));
}

/// YES-NAMES-VOLUMES: host 12 gave the word of no volume, got its volume behind it and gives its full word,
/// and the earlier word still stands in the service's place. Both words hold, in either order, and the full
/// word names the volume. A judgment in which a host's word of no volume takes its volumes back, or which
/// reads two such words of one host as a fault, names nothing for host 12 or answers no.
#[test]
fn a_host_s_full_word_beside_its_earlier_word_of_no_volume_names_its_volume() {
    for words in [
        [own(11), bare(12, &key(12)), own(12), own(13)],
        [own(11), own(12), bare(12, &key(12)), own(13)],
    ] {
        let zone = judged(&words);
        assert_eq!(zone.hosts(), answers(Ok(())));
        assert!(zone.holds());
        assert!(zone.names(&named(&volume(12))));
    }
}
