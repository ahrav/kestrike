//! The cases of `init` with `none`, the form of a host that binds no volume, and of the word `zone-word` with
//! `none` over a host key with no assignment. They stand in a module of their own below the lab cases, whose
//! helpers they use. The lab suite starts them with every case of the owner binary's test target; the lane's
//! list of lab cases names the cases of the files its rule reads, and this file is none of them.

use super::*;

/// The end of the line of an `init` with `none`, behind its two files.
const UNSIGNED: &str = "no assignment is signed: this host binds no volume, and init without none signs one once its mappings name the volume\n";

/// `init` with the last word `none` is the form of a host that binds no volume: over an absent record it writes
/// the principal key file and the host key, each closed to group and others, signs no assignment and says
/// both, on a host whose zone cannot be read, since it signs for none. A second call keeps both files and
/// changes no byte, over the absent record and over this host's record of this boot that binds none. Once the
/// record names the volume, `init` signs the assignment under the key that the form laid and draws no second
/// one, so the full word holds under the report key of that first key, which is the one the zone's directory
/// lists. A form that drew a key at each call, or an `init` that drew one over the key that stood, fails here.
#[test]
fn init_with_none_lays_the_host_key_and_signs_nothing_and_the_later_init_signs_under_that_key() {
    let _locks = locking();
    let (files, state, config) = lab_host("init-none", None);
    let config = config.to_str().expect("a path of text");
    let mapped = kestrike::bind::mappings_path(&state);
    let bound = {
        let lock = OwnerLock::acquire(&state).expect("the owner lock");
        lock.mappings().expect("the mappings")
    };
    std::fs::remove_file(&mapped).expect("the mappings' removal");
    let none = ["init", "--config", config, "none"];
    let own = Some((INSTANCE, BOOT));
    let unzoned = Reader(None);
    let laid = invoked_on(&none, own, &unzoned);
    let wrote = format!("init: the principal key file written, the host key written; {UNSIGNED}");
    assert_eq!(laid, (Some(DONE), wrote, String::new()));
    let loaded = Config::load(Path::new(config)).expect("the configuration");
    let principals: Vec<u32> = (loaded.clients.iter())
        .map(|client| client.principal)
        .collect();
    PrincipalKeys::load(&loaded.keys, &principals, &loaded.put)
        .expect("the key source loads the key file");
    for path in [files.join("principals.1"), state.join("host.key")] {
        let mode = std::fs::metadata(&path).expect("the file").mode() & 0o7777;
        assert_eq!(mode, 0o600, "{}", path.display());
    }
    let key = std::fs::read(state.join("host.key")).expect("the host key");
    assert_eq!(key.len(), 32);
    let unassigned = std::fs::symlink_metadata(state.join("assignment"));
    assert!(unassigned.is_err(), "no entry at the assignment's name");

    let before = snapshot([&files, &state]);
    let kept = format!("init: the principal key file kept, the host key kept; {UNSIGNED}");
    let again = (Some(DONE), kept, String::new());
    assert_eq!(invoked_on(&none, own, &unzoned), again);
    assert_eq!(snapshot([&files, &state]), before);
    record(&state, None);
    assert_eq!(invoked_on(&none, own, &unzoned), again);
    assert_eq!(
        std::fs::read(state.join("host.key")).ok(),
        Some(key.clone())
    );

    // The bind: the record names the volume, and `init` signs under the key that stands.
    std::fs::remove_file(&mapped).expect("the mappings' removal");
    bound.write(&mapped).expect("the mappings");
    let signed = "init: the principal key file kept, the host key kept, the assignment written\n";
    assert_eq!(
        invoked(&["init", "--config", config], Some(INSTANCE)),
        (Some(DONE), signed.to_owned(), String::new())
    );
    assert_eq!(
        std::fs::read(state.join("host.key")).ok(),
        Some(key.clone())
    );
    let out = files.join("word");
    let path = out.to_str().expect("a path of text");
    let line = [
        "zone-word",
        "--config",
        config,
        "--host",
        "12",
        "--out",
        path,
    ];
    let (status, ..) = invoked(&line, Some(INSTANCE));
    assert_eq!(status, Some(DONE));
    let word = std::fs::read(&out).expect("the word's file");
    let host = OwnerHost::new(12).expect("a host's number");
    let first: [u8; 32] = key.try_into().expect("a key of 32 bytes");
    let listed = Listed {
        host,
        instance: InstanceId::new(INSTANCE).expect("an instance's name"),
        key: ReportKey::derive(&first),
    };
    let zone = judge(&[&word], &[listed], ZONE);
    assert_eq!(zone.hosts(), [(host, Ok(()))]);
    assert!(zone.names(&volume(SERVED)));
    for dir in [files, state] {
        std::fs::remove_dir_all(dir).expect("the directory's removal");
    }
}

/// The two the other way round: behind an `init` that signed for the volume of the record, `init` with `none`
/// is turned down and changes no byte, while the record binds the volume and behind its removal, where the
/// assignment that stands says that the host holds a volume or held one. The host key stays the one `init`
/// drew, and a further `init` keeps all three files. A form that signed nothing and still replaced the key,
/// or that took a released host for one that never held a volume, fails here.
#[test]
fn init_with_none_behind_an_init_is_turned_down_and_draws_no_second_key() {
    let _locks = locking();
    let (files, state, config) = lab_host("init-none-behind", None);
    let config = config.to_str().expect("a path of text");
    let init = ["init", "--config", config];
    let (status, ..) = invoked(&init, Some(INSTANCE));
    assert_eq!(status, Some(DONE));
    let none = ["init", "--config", config, "none"];
    let stand =
        "of the three files these stand: the principal key file, the host key, the assignment\n";
    let before = snapshot([&files, &state]);
    let bound = format!(
        "kestrike-owner: init: the mappings bind a volume, and init with none is for a host that binds \
         none: this host gets its assignment by init without none; {stand}"
    );
    assert_eq!(
        invoked(&none, Some(INSTANCE)),
        (Some(FAILED), String::new(), bound)
    );
    assert_eq!(snapshot([&files, &state]), before);
    // Released: the record is gone and the assignment stands.
    let mapped = kestrike::bind::mappings_path(&state);
    let aside = files.join("record.aside");
    std::fs::rename(&mapped, &aside).expect("the record set aside");
    let released = snapshot([&files, &state]);
    let assigned = format!(
        "kestrike-owner: init: an assignment stands, so this host holds a volume or held one, and init \
         with none signs none and replaces none; it is kept as it stands and nothing is written; {stand}"
    );
    assert_eq!(
        invoked(&none, Some(INSTANCE)),
        (Some(FAILED), String::new(), assigned)
    );
    assert_eq!(snapshot([&files, &state]), released);
    std::fs::rename(&aside, &mapped).expect("the record put back");
    assert_eq!(snapshot([&files, &state]), before);
    let kept = "init: the principal key file kept, the host key kept, the assignment kept\n";
    assert_eq!(
        invoked(&init, Some(INSTANCE)),
        (Some(DONE), kept.to_owned(), String::new())
    );
    assert_eq!(snapshot([&files, &state]), before);
    for dir in [files, state] {
        std::fs::remove_dir_all(dir).expect("the directory's removal");
    }
}

/// `init` with `none` writes nothing without its ground, and each row leaves both directories byte for byte.
/// Another last word than `none`, and `none` behind `reset`, is another command line. A record that binds no
/// volume and is of another boot or another instance, a record whose text does not read and a link at the
/// record's name are turned down: none of them is an absent record. Over an absent record, a host whose
/// instance or boot cannot be read, a held lock, an entry at the assignment's name that no read would take,
/// a host key that group can read and one a byte short are turned down, the key as `init` turns it down
/// today. So is a configuration that names several owners, and an owner's directory below a drive's record,
/// which binds no volume of its own while its host holds the drive. A form that took each failed read for an
/// absent record, that skipped the record, or that drew a key over one it could not keep writes in one of
/// these rows.
#[test]
fn init_with_none_is_turned_down_without_its_ground_and_writes_nothing() {
    let _locks = locking();
    let (files, state, config) = lab_host("init-none-refused", None);
    let config_path = config.clone();
    let config = config.to_str().expect("a path of text");
    let none = ["init", "--config", config, "none"];
    let usage = "kestrike-owner: usage: kestrike-owner init --config FILE\n       kestrike-owner init --config FILE none\n       kestrike-owner reset --config FILE\n";
    let lines: [&[&str]; 5] = [
        &["init", "--config", config, "None"],
        &["init", "--config", config, "--none"],
        &["init", "--config", config, ""],
        &["init", "--config", config, "none", "none"],
        &["reset", "--config", config, "none"],
    ];
    for line in lines {
        let refused = (Some(REFUSED), String::new(), usage.to_owned());
        assert_eq!(invoked(line, Some(INSTANCE)), refused, "{line:?}");
    }
    let short = |line: &[&str], identity: Option<(&str, &str)>, reason: &str| {
        let before = snapshot([&files, &state]);
        let (status, written, err) = invoked_in(line, identity);
        assert_eq!((status, written.as_str()), (Some(FAILED), ""), "{err}");
        let told = format!("kestrike-owner: init: {reason}");
        assert!(err.starts_with(&told) && err.ends_with('\n'), "{err}");
        assert_eq!(snapshot([&files, &state]), before, "{reason}");
    };
    let own = Some((INSTANCE, BOOT));
    let nothing = "none of the three files stands\n";
    // The lock's file stands from a first acquisition on.
    drop(OwnerLock::acquire(&state).expect("the owner lock"));

    // A record that binds no volume and is not this host's from this boot.
    let mapped = kestrike::bind::mappings_path(&state);
    std::fs::remove_file(&mapped).expect("the mappings' removal");
    record(&state, None);
    let later = "6f2a9a1c-0000-4000-8000-000000000002";
    let earlier = format!("the mappings are of another boot than this one; {nothing}");
    short(&none, Some((INSTANCE, later)), &earlier);
    let other = "i-0fedcba9876543210";
    let carried = format!("the mappings are of another instance than this host; {nothing}");
    short(&none, Some((other, BOOT)), &carried);

    // A record that does not read is no absent record.
    std::fs::write(&mapped, b"no record\n").expect("a text that is no record");
    let unread = "a record that does not read is not absent";
    let text = format!("the mappings do not read (Version), and {unread}; {nothing}");
    short(&none, own, &text);
    std::fs::remove_file(&mapped).expect("the mappings' removal");
    std::os::unix::fs::symlink(files.join("nowhere"), &mapped)
        .expect("a link at the record's name");
    short(&none, own, "the mappings do not read (Io(");
    std::fs::remove_file(&mapped).expect("the link's removal");

    // The record is absent.
    short(
        &none,
        None,
        "the host's instance or its boot cannot be read\n",
    );
    let lock = OwnerLock::acquire(&state).expect("the owner lock");
    short(&none, own, "refused: the state directory's lock is held\n");
    drop(lock);
    let assignment = state.join("assignment");
    std::os::unix::fs::symlink(files.join("nowhere"), &assignment)
        .expect("a link at the assignment's name");
    let assigned = "an assignment stands, so this host holds a volume or held one, and init with none \
                    signs none and replaces none; it is kept as it stands and nothing is written; of the \
                    three files these stand: the assignment\n";
    short(&none, own, assigned);
    std::fs::remove_file(&assignment).expect("the link's removal");
    let key_file = state.join("host.key");
    let keyed = "the host key is no private file of 32 bytes; of the three files these stand: the host key\n";
    for (bytes, mode) in [(&[0x43; 32][..], 0o640), (&[0x43; 31][..], 0o600)] {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(mode)
            .open(&key_file)
            .expect("the host key's file");
        file.write_all(bytes).expect("the key's bytes");
        drop(file);
        let open = std::fs::Permissions::from_mode(mode);
        std::fs::set_permissions(&key_file, open).expect("the key's mode");
        short(&none, own, keyed);
        std::fs::remove_file(&key_file).expect("the key's removal");
    }

    // Several owners: the form lays one owner's key.
    let text = std::fs::read_to_string(&config_path).expect("the configuration");
    let owners = [0, 1].map(|owner| state.join(format!("owner.{owner}")));
    for owner in &owners {
        let made = DirBuilder::new().mode(0o700).create(owner);
        made.expect("an owner's directory");
    }
    let several = files.join("several.conf");
    crate::run::tests::private(&several, &format!("{text}owners=2\n"));
    let several = several.to_str().expect("a path of text");
    let ranges = format!(
        "the configuration names several owners, and init with none lays the host key of a host whose \
         one owner binds no volume; {nothing}"
    );
    short(&["init", "--config", several, "none"], own, &ranges);

    // An owner's directory below a drive's record.
    let drive = NvmeBinding {
        volume: "vol-0123456789abcd".into(),
        ..mapping(DeviceKind::Nvme, 0xcd01)
    };
    record(&state, Some(&drive));
    record(&owners[0], None);
    let (above, below) = (state.display().to_string(), owners[0].display().to_string());
    let ranged = files.join("range.conf");
    let own_text = text.replace(&format!("state={above}\n"), &format!("state={below}\n"));
    assert_ne!(
        own_text, text,
        "the owner's directory is the configuration's state"
    );
    crate::run::tests::private(&ranged, &own_text);
    let ranged = ranged.to_str().expect("a path of text");
    let below = format!(
        "the state directory is an owner's below a drive's record, which binds a volume, and init with \
         none is for a host that binds none; {nothing}"
    );
    short(&["init", "--config", ranged, "none"], own, &below);
    for dir in [files, state] {
        std::fs::remove_dir_all(dir).expect("the directory's removal");
    }
}

/// Over a state directory that holds the host key alone, as `init` with `none` leaves it, a `reset` keeps the
/// key and removes no entry, and `retire` and `abandon` end at the assignment's read, which finds none, and
/// open no store. Each leaves the key's bytes as the form wrote them. A form that left an assignment of any
/// kind behind, which an act would then verify, fails here.
#[test]
fn a_reset_and_the_act_words_over_a_host_key_alone_keep_the_key_and_open_no_store() {
    let _locks = locking();
    let (files, state, config) = lab_host("init-none-acts", None);
    let config = config.to_str().expect("a path of text");
    let mapped = kestrike::bind::mappings_path(&state);
    std::fs::remove_file(&mapped).expect("the mappings' removal");
    let laid = invoked(&["init", "--config", config, "none"], Some(INSTANCE));
    let wrote = format!("init: the principal key file written, the host key written; {UNSIGNED}");
    assert_eq!(laid, (Some(DONE), wrote, String::new()));
    let before = snapshot([&files, &state]);
    let store = state.join(kestrike::soak::STORE_DIR);
    let acts: [&[&str]; 2] = [
        &[
            "retire", "--config", config, "--shard", "1", "--volume", STRAY,
        ],
        &[
            "abandon", "--config", config, "--shard", "1", "--volume", MADE, "--others", "0",
        ],
    ];
    for line in acts {
        let unassigned = format!(
            "kestrike-owner: {}: the assignment: Assignment(Length)\n",
            line[0]
        );
        assert_eq!(
            invoked(line, Some(INSTANCE)),
            (Some(FAILED), String::new(), unassigned)
        );
        assert!(!store.exists(), "an absent assignment opens no store");
        assert_eq!(snapshot([&files, &state]), before);
    }
    let emptied = "reset: 0 entries removed\n".to_owned();
    assert_eq!(
        invoked(&["reset", "--config", config], Some(INSTANCE)),
        (Some(DONE), emptied, String::new())
    );
    // A reset makes the store's directory, as over every state directory, and seeds nothing in it.
    let mut behind = snapshot([&files, &state]);
    behind.retain(|(path, ..)| *path != store);
    assert_eq!(behind, before);
    let seeded = std::fs::read_dir(&store).expect("the store directory");
    assert_eq!(seeded.count(), 0);
    for dir in [files, state] {
        std::fs::remove_dir_all(dir).expect("the directory's removal");
    }
}

/// KEY-AHEAD: over a state directory that holds a host key and no assignment, as `init` with `none` leaves
/// it, `zone-word` with `none` writes the word of no volume on the host key, the instance the host shows and
/// the zone its metadata names, and its line says that no assignment stands. The zone's judgment takes the
/// word for the host's number under the report key of that host key, and it names no volume. The assignment
/// is absent by its read and by a look at its name, and by nothing else: a link at the name and bytes that
/// verify under no key are turned down as an assignment that does not read, as they were. A host whose zone
/// cannot be read, a host key that group can read and a call without `none` get no word. A state directory
/// copied from another host gives no word that a zone takes: on the second host the word names the instance
/// that host shows under the first host's key, so under the first host's number the judgment reads
/// `Instance`, and under the second host's own number, listed with its own key, `Seal`. A maker that took the
/// instance from anything but the running host, or that read each failed read as no assignment, fails here.
#[test]
fn the_word_zone_word_with_none_rests_on_the_host_key_alone_where_no_assignment_stands() {
    let _locks = locking();
    let (files, state, config) = lab_host("zone-word-key-ahead", None);
    let config = config.to_str().expect("a path of text");
    let mapped = kestrike::bind::mappings_path(&state);
    std::fs::remove_file(&mapped).expect("the mappings' removal");
    let (status, ..) = invoked(&["init", "--config", config, "none"], Some(INSTANCE));
    assert_eq!(status, Some(DONE));
    let out = files.join("word");
    let path = out.to_str().expect("a path of text");
    let plain = [
        "zone-word",
        "--config",
        config,
        "--host",
        "12",
        "--out",
        path,
    ];
    let none = [&plain[..], &["none"]].concat();
    let own = Some((INSTANCE, BOOT));
    let short = |line: &[&str], metadata: &dyn Metadata, reason: &str| {
        let before = snapshot([&files, &state]);
        let (status, written, err) = invoked_on(line, own, metadata);
        assert_eq!((status, written.as_str()), (Some(FAILED), ""), "{err}");
        let told = format!("kestrike-owner: zone-word: {reason}");
        assert!(err.starts_with(&told) && err.ends_with('\n'), "{err}");
        assert!(!out.exists(), "{reason}");
        assert_eq!(snapshot([&files, &state]), before, "{reason}");
    };
    let zoned = Reader(Some(ZONE));
    short(&plain, &zoned, "the mappings: Io(");
    let unzoned = "no assignment stands, and the host's zone cannot be read\n";
    short(&none, &Reader(None), unzoned);
    short(&none, &Reader(Some("no zone")), unzoned);

    // An entry at the assignment's name is no absent assignment.
    let assignment = state.join("assignment");
    std::os::unix::fs::symlink(files.join("nowhere"), &assignment)
        .expect("a link at the assignment's name");
    short(&none, &zoned, "the assignment: Assignment(Length)\n");
    std::fs::remove_file(&assignment).expect("the link's removal");
    crate::run::tests::private(&assignment, &"\0".repeat(assignment::ASSIGNMENT_BYTES));
    short(&none, &zoned, "the assignment: Assignment(");
    std::fs::remove_file(&assignment).expect("the bytes' removal");
    let key_file = state.join("host.key");
    let closed = std::fs::Permissions::from_mode(0o600);
    let open = std::fs::Permissions::from_mode(0o640);
    std::fs::set_permissions(&key_file, open).expect("the key's mode");
    short(&none, &zoned, "the assignment: HostKey\n");
    std::fs::set_permissions(&key_file, closed).expect("the key's mode");

    let before = snapshot([&state, &state]);
    let done = format!(
        "zone-word: the word of host 12 is written to {path}: it states that this host binds no volume, \
         on its host key, the instance it shows and the zone its metadata names: no assignment stands\n"
    );
    assert_eq!(
        invoked(&none, Some(INSTANCE)),
        (Some(DONE), done, String::new())
    );
    assert_eq!(snapshot([&state, &state]), before);
    let word = std::fs::read(&out).expect("the word's file");
    assert_eq!(word.len(), WORD_LEN);
    let field = |text: &str| {
        let mut field = text.as_bytes().to_vec();
        field.resize(64, 0);
        field
    };
    assert_eq!(word[14..78], field(INSTANCE)[..], "the instance's field");
    assert_eq!(word[78..142], [0; 64], "the volume's field");
    assert_eq!(word[142..206], field(ZONE)[..], "the zone's field");
    let host = |number| OwnerHost::new(number).expect("a host's number");
    let listed = |number, instance: &str, key: &[u8; 32]| Listed {
        host: host(number),
        instance: InstanceId::new(instance).expect("an instance's name"),
        key: ReportKey::derive(key),
    };
    let key = std::fs::read(&key_file).expect("the host key");
    let key: [u8; 32] = key.try_into().expect("a key of 32 bytes");
    let zone = judge(&[&word], &[listed(12, INSTANCE, &key)], ZONE);
    assert_eq!(zone.hosts(), [(host(12), Ok(()))]);
    assert!(zone.holds() && !zone.names(&volume(SERVED)));

    // The state directory's key carried to a second host, which shows another instance.
    let other = "i-0fedcba9876543210";
    let (copied_files, copied_state, copied_config) = lab_host("zone-word-key-copied", None);
    let copied_config = copied_config.to_str().expect("a path of text");
    let copied_mapped = kestrike::bind::mappings_path(&copied_state);
    std::fs::remove_file(&copied_mapped).expect("the mappings' removal");
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(copied_state.join("host.key"))
        .expect("the copied host key's file");
    file.write_all(&key).expect("the key's bytes");
    drop(file);
    let kept = format!("init: the principal key file written, the host key kept; {UNSIGNED}");
    assert_eq!(
        invoked(&["init", "--config", copied_config, "none"], Some(other)),
        (Some(DONE), kept, String::new())
    );
    let copied_out = copied_files.join("word");
    let line = [
        "zone-word",
        "--config",
        copied_config,
        "--host",
        "12",
        "--out",
        copied_out.to_str().expect("a path of text"),
        "none",
    ];
    let (status, ..) = invoked(&line, Some(other));
    assert_eq!(status, Some(DONE));
    let copied = std::fs::read(&copied_out).expect("the word's file");
    assert_eq!(copied[14..78], field(other)[..], "the instance's field");
    let zone = judge(&[&copied], &[listed(12, INSTANCE, &key)], ZONE);
    assert_eq!(zone.hosts(), [(host(12), Err(Unheld::Instance))]);
    let zone = judge(&[&copied], &[listed(12, other, &KEY)], ZONE);
    assert_eq!(zone.hosts(), [(host(12), Err(Unheld::Seal))]);
    for dir in [files, state, copied_files, copied_state] {
        std::fs::remove_dir_all(dir).expect("the directory's removal");
    }
}
