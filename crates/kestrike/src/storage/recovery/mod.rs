//! Recovery metadata: the qualified blocks of the metadata prefix, the root slots, the session every attach writes under, the RESET root a cold attach makes durable before its first payload write, and the slot position words and durable prefix that gate extent reuse.
//!
//! Invariants owned by this module:
//!
//! - ONE-QUALIFIED-WRITE-PER-BLOCK: the prefix `[0, M * IO_UNIT)` splits into blocks of the persistence profile's unit `U`, block 0 root slot A and block 1 root slot B; attach admits only a prefix that is a whole number of at least two blocks, each of whose ranges qualifies, with both root blocks inside the root area of the prefix's first [`ROOT_UNITS`](crate::failover::records::ROOT_UNITS) units and the activation unit inside the prefix, and each metadata block reaches the device as one write of its whole range ([`Area`]). The activation record, the checkpoint slots and the delta region lie past the root area, each written in whole 4096-byte units, so no write of theirs covers a byte of either root block. Under the `Sealed` verdict, which an `nvme` or `hdd` device whose unit is below 4096 bytes takes, `U` is 4096 and each aligned block of the prefix qualifies by its range alone; that unit is a whole multiple of 512 bytes and at least 512, because the Identify decode refuses a logical block below 512 bytes and the profile refuses a sector size that does not divide 4096, so a tear of it leaves whole 512-byte sectors; such a write can tear in 512-byte sectors, so every sector of a root slot, checkpoint unit and delta block of that area carries the write identity of its block (SECTOR-IDENTITY in `sector`), and the block's reader checks the crc and each sector's identity and follows the block's corruption row on a mismatch of either. A sector that holds bytes of no write of this encoding is read as its block's only when its identity bytes equal the block's and the crc matches as well; that is the limit of the two checks. Within one attach one root write is outstanding at a time, the second submitted after the first one's `Persisted` (EVIDENCE-ORDER), so a tear of that attach damages one root; the premise is that no root write of an earlier volume can still land, which the next attach's device reset gives on `nvme` and `hdd`; STALE-LOWER-ROOT states what an open decides over a pair in which such a write landed. One delta block write is outstanding at a time and a block is taken again until its write ends `Written` (UNIQUE-BLOCK), so a torn delta block has no later block of its suffix on the device and is the suffix's tail. A unit of 4096 bytes or more refuses the `Sealed` verdict, and a unit below 4096 bytes refuses the `Atomic` one. A checkpoint-unit run writes consecutive units of its stage's reserved slot with one command, so a tear of a run damages units of that reserved slot alone, and a reader of the slot skips each damaged unit as rows `unit-header` and `unit-chunk` state: the unit fails its header check, its chunk crc or, under `Sealed`, a sector's write identity, and the entries with a row on it are lost. Under `Atomic`, which an `nvme` or `hdd` device with a unit of 4096 bytes or more takes as `ebs` does, a run longer than the atomic unit is an unqualified write, and a reader skips a torn unit of it by the same header and chunk crc checks.
//! - EVIDENCE-ORDER: [`Persisted`] stands only for a successful write terminal of a mapped metadata command of that area; a write that depends on a block waits for its `Persisted`.
//! - WHOLE-OR-ABSENT: a block decodes only when its magic, version, layout, crc32c, role, format ID, generation and self-index match, in the order `block` states.
//! - NO-REISSUE: every RESET and format root, and every payload record header, carries the tenure's [`Session`] `g·2^32 + a`, taken from the shard record: `g` is the record's generation and `a = 2n + 2` the activated epoch of the attempt's own acknowledged `E` bump from `n`. The store raises `E` with every committed bump and `g` with every flip, so no two tenures of a shard share a session. The bootstrap refuses `StaleSession` when a valid root holds a generation at or above the session, so the roots it writes stay the highest. A stale write that lowers a root slot changes no later session, since no session input sits on the medium.
//!   Premise: a `Written` terminal stands for persistence under the profile's completion-without-volatile-cache assumption, which the backend service contract carries and Identify evidence alone cannot prove, so the claims here are ordering claims under that assumption.
//! - RESET-BEFORE-OVERWRITE: the RESET goes first to the slot without the highest valid root, or to A when both hold the same root, and then to the other slot once the first is persisted; payload writes start only after both are persisted, or, on the warm bootstrap, which writes no root, after its allocation-readiness commit. A late root write of a dropped volume can lower one slot after that; the next attach's session still exceeds it.
//! - STALE-LOWER-ROOT: a root carries its writer's session as its generation, and no two tenures of a shard share a session (NO-REISSUE), so the lower `(generation, root sequence)` of a valid pair marks the earlier write where tenures of one shard wrote both roots. Premise: tenures of the record's shard wrote both roots. A root names no shard and the sessions of two shards have no order, so a device that a second shard enrolled after its root area was cleared stands outside the rule. If both roots are valid and only the root with the strictly higher `(generation, root sequence)` carries the committed label's format ID, the label decision and the warm gate treat the lower slot as invalid (`under` in `root`). Cold bootstrap RESETs the lower slot first under the label's ID (RESET-BEFORE-OVERWRITE); warm bootstrap loads the checkpoint the shard record names. Every other pair of two format IDs keeps the outcome rows `root-format` and `root-other-device` state.
//! - EXCLUSION-BEFORE-REUSE: a resident retirement's position is `NO_RECORD`, or the suffix position of the newest recorded removal once one exists, and [`reusable`] admits a retired slot's return once no right remains; while admission is open, a slot whose position names a block is admitted only once that block lies inside the durable prefix, and once a service call observed admission closed, a slot is admitted at zero rights whatever its position.
//!
//! The one role `block` frames is the root.
//!
//! A version with its high bit set marks the encoding provisional, and every version keeps the issuance prefix's offsets.
//!
//! # Corruption classes
//!
//! The table names each class of damage or refusal a recovery reader distinguishes in what it reads from the device, a root block or the root pair, the activation record, a checkpoint unit or slot, or a delta block or suffix, and in the verdicts the load guard and the warm attach give the entries those readers yield. A row names the class label its typed refusal maps to, or `none` for a class with no typed refusal, and the damage cell of a row of each label's class names the variants that map to it. The action is the reader's own: `recover` proceeds and loses nothing beyond what the damage destroyed, `skip` yields nothing from the damaged unit, or from the damaged record of a decoded delta block, except that a REPLACE that decoded whole still excludes its old identity, and continues without what depends on it, and `refuse` ends the load or the attach with a typed outcome and installs nothing. A `skip` row states what the warm attach then does. The attach takes the first refusal that applies, in the order of these: the slot's verdict, `Unreadable`, `OtherEncoding`, `StaleWrite` for damaged suffix history or a slot left with no whole entry, then `Unrestorable`, except that an `Entries` verdict of the final set yields to `Unreadable` when a suffix block's read failed. A row's attach consequence holds when no refusal earlier in that order applies. Test paths are relative to `storage`. The test `recovery::corruption_tests::every_corruption_class_has_a_row_and_a_running_test` checks the table against the label functions of the refusal types and against the source its `SOURCES` list pairs with each cited test's module: each cited test is an unindented `fn` outside block comments with `#[test]` on the line above it, and the nearest line above that attribute that has code before any `//` ends in `}` or `;` and does not start with `#[`. The check fails a cited test when a line between its `fn` line and the next line that is `}` alone has `#![` as its first non-whitespace characters.
//!
//! | Row | Unit and reader | Damage and outcome | Class | Action | Tests |
//! |---|---|---|---|---|---|
//! | `root-invalid` | Root block: block open and root decode | The block has another length, or its magic, crc, role, format ID, generation, self-index or a root payload field fails its check (`Undecodable::Invalid`), or every byte of the block is zero (`Undecodable::Blank`); on an area of the `Sealed` verdict, also a block whose magic matches, whose version or recorded layout differs and whose crc fails over the whole block, a torn landing of a root write, and a root of that area's encoding version whose crc checks and in which a sector's write identity differs from the header's, a landing of whole sectors of two writes. The slot holds no root, and the RESET goes over it. | `root-invalid` | recover | `recovery::root_tests::decode_checks_each_header_field_in_the_whole_or_absent_order`, `volume::bootstrap_tests::corrupting_one_slot_after_a_reset_still_admits_a_higher_session_and_corrupting_both_writes_nothing` |
//! | `root-unformatted` | Root pair: decision | Both slots decode invalid. A cold bootstrap ends `Unformatted` and writes nothing before a format; a warm bootstrap under `Labeled::Shared` goes on to its load, and under another label it ends `OtherDevice`, `BlankDevice` or `SlotUnreadable` as rows `root-other-device`, `root-blank-device` and `root-slot-unreadable` state, after the reads row `root-format` states on an area of the `Sealed` verdict. On an area of the `Sealed` verdict a cold bootstrap ends `Unformatted` only after it read the first 4096 bytes of each slot B position row `root-format` names, and the rest of a position's length where those bytes hold the magic and record the position's offset as the unit, and none held a whole root: the blocks at bytes 8192, 12288 and 16384 and, after a slot A whose crc failed over a recorded unit `U` above `MAX_ROOT_UNIT`, the block at byte `U`. A read of one of them that fails or comes short is row `root-slot-unreadable`. Under `Labeled::Unlabeled` or `Labeled::Pending`, cold bootstrap then rereads slot A and slot B and returns `Unformatted` only when each reread matches the slot's first read by crc32c; a failed or differing reread is row `root-slot-unreadable`. | `root-unformatted` | refuse | `volume::bootstrap_tests::corrupting_one_slot_after_a_reset_still_admits_a_higher_session_and_corrupting_both_writes_nothing`, `volume::label_tests::a_blank_device_is_unformatted_under_no_label_or_a_pending_one_behind_a_second_read_of_each_nominal_slot` |
//! | `root-unsupported` | Root block: block open | The magic matches and the version differs, and the role byte or the crc fails (`Undecodable::Unsupported`), or a whole root of another version lies beside a valid root. On an area of the `Sealed` verdict a failed crc reads as row `root-invalid` states, so this row holds there a block of another version whose crc checks and whose role byte differs, and the whole root beside a valid one. That whole root may stand at a longer layout's slot B position, which a sealed cold bootstrap reads before it writes (row `root-format`) and reports as slot B. A cold bootstrap ends `Unsupported` with the slot and the version, and writes nothing; a warm bootstrap under `Labeled::Shared` goes on to its load. On an atomic area under any other label, a warm bootstrap beside a valid root of the label's ID ends `Unsupported` at the slot that holds a whole block of another version, and a failed crc there counts as a torn slot. Under another label a warm bootstrap goes on to its load only beside a valid root that carries a committed label's format ID, and otherwise it ends with `validate`'s refusal of the pair, which is `Unsupported` unless an unreadable slot or a whole root of another version beside no valid root ends the pair first (rows `root-slot-unreadable` and `root-foreign`). | `root-unsupported` | refuse | `volume::bootstrap_tests::format_refuses_and_writes_nothing_unless_both_slots_decode_invalid` |
//! | `root-foreign` | Root pair: validation | A slot holds a root whose magic and role match, whose version differs and whose crc checks (`Undecodable::Foreign`), and neither slot holds a valid root of this version. The bootstrap, cold or warm, ends `ForeignFormat` with the slot and the version after its two root probes, and writes nothing. On an area of the `Sealed` verdict a whole root of another version under a longer unit of at most 262,144 bytes is such a root for a cold bootstrap, which reads it at its recorded length, and for a warm bootstrap under a label other than `Labeled::Shared` whose two slots both decode invalid on the bytes of their one read, which then reads it the same way (row `root-format`); every other warm bootstrap's gate judges the bytes of its first read, where that root reads invalid. A whole root of another version at a longer layout's slot B position, which a sealed cold bootstrap reads before it writes (row `root-format`), ends `ForeignFormat` beside two invalid sealed slots, with that position reported as slot B. Where the other slot's read failed the pair is undecided, and the bootstrap, cold or warm, ends `SlotUnreadable` at that slot. | `root-foreign` | refuse | `volume::bootstrap_tests::a_root_pair_of_another_format_refuses_foreign_format_and_a_damaged_version_refuses_unsupported`, `volume::warm::read_tests::a_warm_attach_holds_at_an_unreadable_root_beside_a_whole_root_of_another_version` |
//! | `root-format` | Root block and root pair | A slot records the layout of another prefix or block length (`Undecodable::ForeignLayout`), or the slots hold roots of two format IDs. On an area of the `Sealed` verdict the recorded layout counts only in a block whose crc checks; a failed crc reads as row `root-invalid` states. A slot A there whose block records a longer unit that is a whole number of area blocks and at most 262,144 bytes (`block::WIDER_READ`), past the root area included, is read at that length by a cold bootstrap, one 4096-byte read at a time into the maintenance buffer, and its crc is checked over the whole recorded block; a root of an earlier encoding version may record a unit above `MAX_ROOT_UNIT`, because that version's writer held no cap on a root's unit. Each read ends within the device's usable capacity, and a read past that end is one that comes short. A slot A that records any other unit is decoded on the bytes held. After a longer root that verified, the bootstrap reads slot B where that layout puts it, as the pair's second probe; a whole root of another version there ends `ForeignFormat` at slot B (row `root-foreign`), which `validate` checks ahead of the recorded layout. Otherwise it reads slot B at its own block and decodes the bytes held. Before a sealed cold bootstrap writes a RESET or ends unformatted it reads the slot B position of each longer layout the root area holds: the blocks at bytes 8192, 12288 and 16384, each at the length of its own offset. When slot A's block recorded a unit `U` above `MAX_ROOT_UNIT` that the longer read admits, and its crc failed over that length, the bootstrap then reads one more position: the block at byte `U` at length `U`, where that older layout puts slot B. The scan reads these positions alone, so a slot A header that lost its magic, or that records a unit the longer read does not admit, names no further position. At each position the first 4096 bytes are read; when they hold the magic and record the position's offset as the unit, the rest of that length follows and the crc is checked over it. A whole root there refuses with no write, beside a valid sealed root included (`probe`, `candidates` and `beside` in `root`): a root of this version ends `FormatMismatch`, and a root of another version ends as rows `root-unsupported` and `root-foreign` state, with that position reported as slot B. A whole block there of another version and another role, whose crc checks over its recorded length, ends `Unsupported` at slot B (row `root-unsupported`). A block there with no magic, with another recorded unit or with a failed crc changes nothing. A read of those that fails, comes short or would end past the device's usable capacity is row `root-slot-unreadable`. A warm bootstrap judges each slot on the bytes of its one read, except that on an area of the `Sealed` verdict under a label other than `Labeled::Shared`, when both slots decode invalid on those bytes, it reads on as the cold bootstrap does before it writes: slot A at the longer unit its block records, then slot B where a verified longer root's layout puts it, or else each slot B position above. A whole root those reads find, and a read of them that fails, end the bootstrap with the refusal this row and rows `root-unsupported`, `root-foreign` and `root-slot-unreadable` state; with none it ends as rows `root-other-device` and `root-blank-device` state. Under a committed label a pair that row `root-other-device` ends is read on in the same way, at each slot B position above, cold and warm. For a slot that records another layout and for roots of two format IDs a cold bootstrap ends `FormatMismatch` and writes nothing, unless an unreadable slot or a root of another version ends the pair first in `validate`'s order (rows `root-slot-unreadable`, `root-foreign` and `root-unsupported`), or row `root-below-session` states the pair under a committed label. Under `Labeled::Shared` a warm bootstrap's root gate refuses neither (`warm_gate` in `root`) and goes on to its load. Under another label `warm_gate_under` goes on to the load only beside a valid root that carries a committed label's format ID and no valid root of another, or the lower root of another that row `root-below-session` states, and every other such pair ends `FormatMismatch` in `validate`'s order as for the cold bootstrap. | `root-format` | refuse | `volume::bootstrap_tests::format_refuses_and_writes_nothing_unless_both_slots_decode_invalid`, `volume::bootstrap_tests::foreign_format_ids_tied_roots_and_a_root_above_the_session_refuse_with_no_write` |
//! | `root-tied` | Root pair: validation | Both slots hold roots of equal generation and root sequence whose other fields differ. The bootstrap ends `TiedRoots` and writes nothing. | `root-tied` | refuse | `volume::bootstrap_tests::foreign_format_ids_tied_roots_and_a_root_above_the_session_refuse_with_no_write` |
//! | `root-stale-session` | Root pair: decision | A valid root holds a generation at or above the tenure's session. The bootstrap ends `StaleSession` and writes no root. | `root-stale-session` | refuse | `volume::bootstrap_tests::foreign_format_ids_tied_roots_and_a_root_above_the_session_refuse_with_no_write` |
//! | `root-other-device` | Root pair: label decision | On a single-reach record, bootstrap returns `OtherDevice` before any write if a valid root carries a format ID that differs from the label's, apart from the lower root that row `root-below-session` states, or accompanies an unlabeled record, except that under a committed label a second valid root of the label's ID ends `FormatMismatch` (row `root-format`) and a damaged or unread slot beside the other ID's root ends `SlotUnreadable` (row `root-slot-unreadable`). Under `Labeled::Unlabeled` or `Labeled::Pending` the warm root gate returns `OtherDevice` for every root pair that root validation passes; on an area of the `Sealed` verdict the wider reads behind two invalid nominal slots can end the bootstrap with their own refusal first. | `root-other-device` | refuse | `volume::label_tests::a_device_with_other_valid_roots_ends_other_device_with_no_write`, `volume::warm::read_tests::a_sealed_warm_attach_under_a_label_reads_a_damaged_version_slot_as_invalid_and_loads_only_beside_its_label_s_root` |
//! | `root-blank-device` | Root pair: label decision | On a single-reach record under a committed label, bootstrap returns `BlankDevice` before any write when every byte of both slots is zero, and `SlotUnreadable` at the damaged slot, A first, when neither slot holds a valid root and one is damaged (row `root-slot-unreadable`). On a sealed area, warm bootstrap reads the wider roots before declaring the device blank. On an atomic area, bootstrap reads the root area's other blocks first. | `root-blank-device` | refuse | `volume::label_tests::a_blank_device_under_a_committed_label_ends_blank_device_with_no_write`, `volume::warm::read_tests::a_sealed_warm_attach_under_a_label_reads_the_wider_roots_before_it_reads_two_invalid_slots_as_blank` |
//! | `root-slot-unreadable` | Root block and root pair | The read of a root slot fails, or a slot read under a committed label is damaged and the other slot holds no valid root of the label's ID. Such a damaged slot ends the bootstrap, cold or warm, `SlotUnreadable` at that slot, A first, with no write, since its bytes can be the label's own root; two blank slots end `BlankDevice` (row `root-blank-device`). Where a read fails, a cold bootstrap ends `SlotUnreadable` with that slot and writes nothing. Under `Labeled::Unlabeled` or `Labeled::Pending`, if both slots decode invalid, cold bootstrap rereads slot A then slot B. It returns the same result for the first slot whose reread fails or whose crc32c differs between reads. A warm bootstrap under `Labeled::Shared` records the slot as unread and goes on to its load, unless the other slot holds a whole root of another version, where it ends `SlotUnreadable` as row `root-foreign` states. Under another label a warm bootstrap goes on to its load past an unread slot only beside a valid root that carries a committed label's format ID, and otherwise it ends `SlotUnreadable` with the unread slot, A first. A failed read of the longer slot A or of a slot B position, which a sealed warm bootstrap under such a label reads over two invalid slots (row `root-format`), ends `SlotUnreadable` with slot A or slot B. | `root-slot-unreadable` | refuse | `volume::bootstrap_tests::format_refuses_and_writes_nothing_unless_both_slots_decode_invalid`, `volume::bootstrap_tests::a_failed_read_at_each_probe_position_refuses_slot_unreadable_with_no_write`, `volume::label_tests::a_start_that_misreads_both_nominal_slots_once_ends_slot_unreadable_with_no_write`, `volume::label_tests::a_second_reading_that_fails_or_differs_ends_slot_unreadable_at_its_slot_with_no_write`, `volume::warm::read_tests::a_warm_attach_past_a_damaged_foreign_or_unreadable_root_goes_on_to_its_load` |
//! | `root-below-session` | Root pair: decision | A valid root lies below the session. RESET preserves the highest valid root until the second write; for identical roots, RESET writes A first. If both roots are valid and only the root with the strictly higher `(generation, root sequence)` carries the committed label's format ID, the label decision and warm gate treat the lower slot as invalid (STALE-LOWER-ROOT, `under` in `root`). Cold bootstrap RESETs the lower slot first under the label's ID; warm bootstrap proceeds to load. | none | recover | `volume::bootstrap_tests::a_cold_attach_resets_over_a_root_that_names_history_reading_only_the_root_slots`, `volume::bootstrap_tests::a_late_format_write_from_a_dropped_volume_leaves_two_format_ids_and_only_the_committed_label_s_attach_opens` |
//! | `activation-torn` | Activation record: read-back | The read-back returns no bytes, has another length or fails its crc32c (`Damage::Torn`). The step reads once more, and a second torn read refuses `Fault::Damaged(Torn)`. | `activation-torn` | refuse | `volume::activation_tests::torn_readback_retries_once_then_refuses`, `volume::activation_tests::activation_record_refuses_torn_and_invalid_records` |
//! | `activation-invalid` | Activation record: read-back | The crc32c matches and the bytes match no record the encoder writes for any volume and tenure (`Damage::Invalid`). The step refuses `Fault::Damaged(Invalid)`. | `activation-invalid` | refuse | `volume::activation_tests::torn_readback_retries_once_then_refuses`, `volume::activation_tests::activation_record_refuses_torn_and_invalid_records` |
//! | `activation-foreign` | Activation record: read-back | The read-back decodes the record of another volume or another tenure (`Fault::Foreign`). | `activation-foreign` | refuse | `volume::activation_tests::torn_readback_retries_once_then_refuses`, `volume::activation_tests::foreign_session_refuses` |
//! | `header-framing` | Record header of a checkpoint unit or a delta block: checkpoint unit decode and delta block decode | The bytes end before the fixed fields or before the header their lengths derive, or the magic or the version differs (`Truncated`, `Magic`, `Version`). Both readers pass only whole units to the header check and read short bytes as unread, as rows `unit-unread` and `block-unread` state; `Truncated` comes from the record header's own readers, such as `claim_header`. The unit yields nothing, and the attach does what row `unit-header` or `block-header` states. | `header-framing` | skip | `record::header_tests::each_forged_field_yields_its_own_mismatch_in_order`, `recovery::corruption_tests::every_matrix_case_ends_in_its_declared_refusal_and_action`, `recovery::stored_generation_tests::every_stored_checkpoint_generation_loads_its_entries_or_refuses_at_its_version`, `recovery::stored_generation_tests::every_stored_delta_generation_decodes_to_its_records_or_refuses_at_its_version` |
//! | `header-lengths` | Record header of a checkpoint unit or a delta block: checkpoint unit decode and delta block decode | The whole lengths, the verified length or the chunk parameters differ from the extent's (`Lengths`, `ExtentLength`, `ChunkParameters`). The unit yields nothing, and the attach does what row `unit-header` or `block-header` states. | `header-lengths` | skip | `record::header_tests::each_forged_field_yields_its_own_mismatch_in_order`, `recovery::corruption_tests::every_matrix_case_ends_in_its_declared_refusal_and_action` |
//! | `header-checksum` | Record header of a checkpoint unit or a delta block: checkpoint unit decode and delta block decode | The header crc or the context crc differs from the computed one (`HeaderCrc`, `ContextCrc`); an edited key byte with no reseal fails here, before the identity. The unit yields nothing, and the attach does what row `unit-header` or `block-header` states. | `header-checksum` | skip | `record::header_tests::each_forged_field_yields_its_own_mismatch_in_order`, `recovery::corruption_tests::every_matrix_case_ends_in_its_declared_refusal_and_action` |
//! | `header-identity` | Record header of a checkpoint unit or a delta block: checkpoint unit decode and delta block decode | The key, allocation, session or cache version differs from the expected unit's or block's (`Key`, `Allocation`, `Session`, `CacheVersion`): a unit of another capture, session or shard, a block of another LSN, session or shard, or a unit or block of the other verdict's encoding, whose key differs. The unit yields nothing, and the attach does what row `unit-header` or `block-header` states. | `header-identity` | skip | `recovery::checkpoint_tests::a_unit_of_another_checkpoint_fails_its_identity`, `recovery::delta_tests::a_block_of_another_lsn_session_or_shard_fails_identity_before_its_payload`, `recovery::corruption_tests::every_matrix_case_ends_in_its_declared_refusal_and_action` |
//! | `header-session` | Record header of a checkpoint unit or a delta block: checkpoint unit decode and delta block decode | The identity matches and the session has another generation than the reader's, or an odd, zero or later epoch (`ForeignSession`). Every unit of the slot fails and the slot loads warm and empty, so the attach refuses `Unloadable(StaleWrite)` whenever the slot has a data unit and every unit and suffix block was read; a block is a hole, as row `block-header` states. | `header-session` | skip | `record::header_tests::session_predicate_rejects_foreign_or_future_sessions`, `checkpoint::tests::a_later_tenure_reads_the_checkpoint_and_another_generation_does_not`, `recovery::corruption_tests::every_matrix_case_ends_in_its_declared_refusal_and_action` |
//! | `header-position` | Record header of a checkpoint unit or a delta block: checkpoint unit decode and delta block decode | The extent index or the payload offset differs from the reader's (`ExtentIndex`, `Offset`); both readers expect a one-extent record at index 0 and offset 0. The unit yields nothing, and the attach does what row `unit-header` or `block-header` states. | `header-position` | skip | `record::header_tests::each_forged_field_yields_its_own_mismatch_in_order` |
//! | `unit-header` | Checkpoint unit: unit decode | The unit's record header fails (`UnitDamage::Header` with the mismatch of a `header-` row). The unit adds no row and is listed as failed, the entries with a row on it are lost, and the alarm is `StaleWrite`. The attach refuses `Unloadable(StaleWrite)` when the failed data units left no whole entry of the slot. | `unit-header` | skip | `recovery::corruption_tests::every_matrix_case_ends_in_its_declared_refusal_and_action`, `recovery::checkpoint_tests::a_unit_of_another_checkpoint_fails_its_identity`, `recovery::checkpoint_tests::a_torn_unit_loses_only_the_entries_with_a_row_on_it` |
//! | `unit-chunk` | Checkpoint unit: unit decode | The payload's chunk crc differs from the header's, or, on an area of the `Sealed` verdict, a sector's write identity differs from the header's (`UnitDamage::Chunk`). The unit adds no row and is listed as failed, the entries with a row on it are lost, and the alarm is `StaleWrite`. The attach refuses `Unloadable(StaleWrite)` when the failed data units left no whole entry of the slot. | `unit-chunk` | skip | `recovery::checkpoint_tests::a_torn_unit_loses_only_the_entries_with_a_row_on_it`, `checkpoint::tests::a_torn_unit_zero_loses_no_entry_and_raises_the_stale_write_alarm`, `recovery::stored_generation_tests::every_stored_checkpoint_generation_loads_its_entries_or_refuses_at_its_version`, `recovery::compact_unit_tests::every_torn_landing_of_a_compact_unit_reads_old_new_or_unit_header_or_unit_chunk` |
//! | `unit-data-content` | Checkpoint unit: unit decode | The decoder reports `UnitDamage::Content` when a data unit names an unknown form, its row count is zero or exceeds the unit's row capacity, a reserved byte or a byte after the rows is nonzero, or a row is malformed. Recovery marks the unit as failed, skips its rows, and drops every entry with a row on that unit. The unit's form, when it names form 0 or form 1, still counts for the slot, and a slot whose units count both forms loads cold as row `slot-contradiction` states. Attach returns `Unloadable(StaleWrite)` if failed data units affect every entry in the slot. | `unit-content` | skip | `recovery::checkpoint_tests::a_unit_with_a_zero_row_count_adds_no_row`, `recovery::checkpoint_tests::a_unit_with_a_nonzero_byte_anywhere_in_4_to_8_of_its_payload_adds_no_row`, `recovery::checkpoint_tests::a_unit_with_a_row_count_above_its_rows_adds_no_row`, `recovery::checkpoint_tests::a_unit_with_a_nonzero_byte_after_its_rows_adds_no_row`, `recovery::compact_unit_tests::a_compact_data_unit_that_fails_its_form_or_content_checks_adds_no_row` |
//! | `unit-count` | Checkpoint unit 0: unit decode | An intact unit 0 records another unit count than the store names (`UnitDamage::Units`). The slot loads cold with `StaleWrite`. | `unit-count` | refuse | `recovery::checkpoint_tests::an_intact_unit_0_naming_another_unit_count_loads_the_slot_cold` |
//! | `unit-0-counts` | Checkpoint unit 0: unit decode | The slot loads cold with `StaleWrite` when intact unit 0 has an unknown form, a key pair word other than 0 or 1 at offset 24, a nonzero byte behind a zero key pair word or from offset 48 behind a stated key pair, an entry count above its row count, or a row count whose unit span misses the named count: `units(rows)` units under form 0, and `ceil(rows / capacity) + 1` to `units(rows)` units under the compact form, whose row count also stays within the rows the decode's estimate charges. A torn unit 0 reads as row `unit-header` or `unit-chunk` and loses no entry. | `unit-content` | refuse | `recovery::corruption_tests::every_matrix_case_ends_in_its_declared_refusal_and_action`, `recovery::compact_unit_tests::a_compact_unit_0_of_another_form_or_counts_out_of_range_loads_the_slot_cold` |
//! | `unit-unread` | Checkpoint unit: slot read | The device could not read the unit, or its read returned fewer bytes than the whole unit (`UnitDamage::Unread`), which a failed check outranks. The unit adds no row, the entries with a row on it are lost, and the alarm is `Unreadable`. The attach refuses `Unloadable(Unreadable)` when the slot passes the guard. Under a warm source whose tenure runs capture passes, a slot read that ends in the NVMe status Unrecovered Read Error is followed by a read of each of its units alone. A data unit is lost when `1 + metadata_retries` reads of it alone each end in that status, the load has classed fewer units lost than one read window holds, and the slot's decoded units hold a whole entry: the attach installs the other entries and counts the unit in `unread_units`. Until the tenure's Publish names another slot, a restored slot refuses its grant and a fill reservation refuses `Bootstrapping`. Unit 0, a slot with no whole entry, a unit past that count, and a unit whose read ends any other way stay unread, and behind the first such unit the load reads no further unit alone. | `unit-unread` | skip | `recovery::checkpoint_tests::a_unit_arriving_after_its_failed_read_stays_unread`, `recovery::checkpoint_tests::a_slot_missing_a_unit_keeps_the_rest_and_a_unit_0_naming_another_count_fails`, `checkpoint::tests::a_failed_read_loses_only_its_units_and_a_failed_check_outranks_it`, `checkpoint::tests::a_short_completion_counts_its_missing_units_as_unread`, `checkpoint::tests::an_entry_straddling_a_failed_read_is_lost_as_unreadable`, `volume::warm::read_tests::a_failed_slot_read_counts_as_unread_and_installs_nothing`, `recovery::corruption_tests::a_slot_with_each_unit_unfed_in_turn_skips_that_unit_as_unread`, `volume::warm::read_tests::a_failed_read_at_each_position_of_a_warm_attach_installs_nothing`, `volume::warm::read_tests::lost_unit_tests::a_data_unit_the_device_cannot_read_costs_its_rows_alone_and_no_restored_slot_grants_until_the_slot_is_replaced`, `volume::warm::read_tests::lost_unit_tests::a_unit_stays_unread_and_holds_the_load_unless_each_read_of_its_budget_ended_in_an_unrecovered_read_error`, `volume::warm::read_tests::lost_unit_tests::a_load_loses_at_most_the_units_of_one_read_window_and_holds_above_that`, `checkpoint::tests::a_load_that_can_only_hold_splits_no_further_read_and_reads_no_further_unit_alone` |
//! | `slot-contradiction` | Checkpoint slot: slot finish | Intact units contradict each other or unit 0's counts: a row breaks an entry other than by continuing the entry an undecoded unit cut; a data unit before the last is short; a data unit names another form than unit 0 or than another data unit; the rows miss or exceed the counts, beside undecoded units by more than those units hold; unit 0's row count is less than the decoded rows, the rows that their entries need on undecoded units and one row for each counted entry with no decoded row; unit 0's counts leave rows on undecoded units and no counted entry to own them; or the rows pass the rows the decode's estimate charges. The first damage is `UnitDamage::Content` at the short unit, the unit of the second form or the unit of the row break, else at the highest decoded data unit of a compact slot or the last named unit of a form 0 slot, which can be an undecoded unit; the lowest failed unit's damage outranks it when a unit failed its own check. An intact unit 0 counts its form, and a data unit that names form 0 or form 1 counts its form once its header, its chunk crc and, on an area of the `Sealed` verdict, its sector stamps pass, also where its content check then fails. A unit that the load reads twice counts its form only where both reads agree. The slot loads cold with `StaleWrite` and, where the reader's limits pass their own check, the cause `Saved`. | `unit-content` | refuse | `recovery::checkpoint_tests::a_slot_whose_intact_units_break_an_entry_loads_cold`, `recovery::checkpoint_tests::a_short_unit_before_the_last_loads_cold_beside_a_damaged_unit`, `recovery::checkpoint_tests::an_entry_shortfall_beyond_the_lost_rows_loads_cold`, `recovery::checkpoint_tests::an_entry_surplus_over_unit_0s_count_loads_cold`, `recovery::slot_counts_tests::a_cut_entry_needing_more_rows_than_a_form_0_tail_holds_loads_the_slot_cold`, `recovery::slot_counts_tests::an_entry_count_with_no_row_left_for_its_last_entry_loads_the_slot_cold`, `recovery::slot_counts_tests::counted_rows_that_no_counted_entry_can_own_load_the_slot_cold`, `recovery::compact_unit_tests::compact_units_that_contradict_each_other_or_unit_0_load_the_slot_cold` |
//! | `slot-repeat` | Checkpoint slot: slot decode | If a unit arrives twice or out of order and all units in its first landing pass their checks, the decoder accepts the unit from that landing. The slot loads as it would in unit order. If any unit fails a check, the decoder waits for the window's second read (`unit-unread`). | none | recover | `recovery::checkpoint_tests::a_unit_arriving_twice_decodes_once_before_and_after_it_stitches`, `recovery::checkpoint_tests::a_slot_round_trips_in_any_arrival_order` |
//! | `block-header` | Delta block: block decode | The block's record header fails (`BlockHole::Header` with the mismatch of a `header-` row), and the block is a hole. The attach refuses `Unloadable(StaleWrite)` when the hole lies below the certified end or before a block of its suffix that passed its identity and crc checks, as row `suffix-damage` states. | `block-header` | skip | `recovery::corruption_tests::every_matrix_case_ends_in_its_declared_refusal_and_action`, `recovery::delta_tests::a_block_of_another_lsn_session_or_shard_fails_identity_before_its_payload` |
//! | `block-chunk` | Delta block: block decode | The payload's chunk crc differs from the header's, or, on an area of the `Sealed` verdict, a sector's write identity differs from the header's (`BlockHole::Chunk`), and the block is a hole. The attach refuses `Unloadable(StaleWrite)` when the hole lies below the certified end or before a block of its suffix that passed its identity and crc checks, as row `suffix-damage` states. | `block-chunk` | skip | `recovery::delta_tests::a_flipped_or_truncated_block_is_a_hole_and_never_another_decode`, `recovery::stored_generation_tests::every_stored_delta_generation_decodes_to_its_records_or_refuses_at_its_version` |
//! | `block-content` | Delta block: block decode and record assembler | The block decode finds the parts malformed, or the assembler finds that the block does not continue the record or sequence before it (`BlockHole::Content`); the block is a hole and yields nothing. Or a record of a decoded block is not one body of its kind, its body passes the widest body, or its insert lies outside the reader's limits, is of a session the reader does not admit, or names the incarnation 0 or an expiry pair that is neither absent nor well-formed (`BlockHole::Content`); the block is a hole at that record, which yields nothing, except that a REPLACE that decoded whole still excludes its old identity where its insert fails that check (FRONTIER in `delta_replay`); the block's earlier records apply as any record before the suffix's first hole does, and its later records are records behind that hole, as row `suffix-dropped` states. The block passed its identity and crc checks, so the hole is damage at any LSN and the attach refuses `Unloadable(StaleWrite)`. | `block-content` | skip | `recovery::delta_tests::a_block_whose_parts_do_not_chain_or_hold_a_malformed_body_is_a_hole`, `recovery::delta_replay_tests::an_oversized_or_misshapen_record_is_a_content_hole`, `recovery::delta_replay_tests::a_replace_whose_new_entry_fails_the_limits_excludes_its_old_identity_and_its_hole_is_damage`, `recovery::delta_replay_tests::an_insert_or_a_new_entry_that_no_writer_makes_is_a_saved_hole_and_supersedes_no_entry`, `recovery::delta_replay_tests::a_suffix_whose_first_block_continues_an_unseen_record_is_a_hole`, `recovery::delta_replay_tests::a_malformed_record_or_an_unopened_continuation_is_a_hole_that_names_the_inserts_it_drops` |
//! | `block-unread` | Delta block: suffix read | A read error, a byte count different from the unit size, or a mismatch between the block's two reads classifies the block as `BlockHole::Unread`. The replay lists the LSN as unread, and the attach refuses `Unloadable(Unreadable)` when the slot passes the guard or fails only the `Entries` rule of the final set. | `block-unread` | skip | `recovery::delta_tests::a_flipped_or_truncated_block_is_a_hole_and_never_another_decode`, `recovery::delta_replay_tests::a_remove_that_never_reached_the_medium_keeps_its_entry`, `recovery::delta_replay_tests::a_failed_read_at_each_position_of_a_suffix_lists_its_lsn_unread_and_holds_the_load`, `volume::warm::read_tests::a_failed_read_at_each_position_of_a_warm_attach_installs_nothing` |
//! | `suffix-damage` | Suffix replay | On a read failure, the replay lists the LSN as unread and treats its block as a hole. The replay classifies the suffix's first hole as damage when it lies below the certified end, its block passed its identity and crc checks, or a later block of the suffix passed those checks; otherwise the hole is the tail. A record still open at the suffix's end is damage. Damage or an unread LSN blocks installation. The row covers the blocks that a replay reads. | none | refuse | `recovery::delta_replay_tests::a_hole_is_damage_below_the_certified_end_or_before_a_passed_block_and_otherwise_the_tail`, `recovery::delta_replay_tests::a_remove_that_never_reached_the_medium_keeps_its_entry`, `recovery::delta_replay_tests::a_replace_on_another_extent_excludes_the_old_identity_and_installs_the_new_or_neither`, `recovery::delta_replay_tests::a_failed_read_at_each_position_of_a_suffix_lists_its_lsn_unread_and_holds_the_load` |
//! | `suffix-tail` | Suffix replay | Any other hole ends the suffix's unflushed tail, and the records before it apply. While the suffix is the ancestry's last, or suffixes of its own session alone follow it, a later load applies the records behind the hole that then read whole. | none | recover | `recovery::delta_replay_tests::a_hole_is_damage_below_the_certified_end_or_before_a_passed_block_and_otherwise_the_tail` |
//! | `suffix-closed` | Suffix replay | When a suffix from another session follows in the ancestry, replay reads the earlier suffix only below its certified end (`BlockHole::Closed`). Records at or above that end apply at no later load. | `suffix-closed` | recover | `recovery::delta_replay_tests::a_suffix_another_sessions_suffix_follows_is_read_only_below_its_certified_end` |
//! | `suffix-dropped` | Suffix replay | Each insert behind a suffix's first hole, in a whole record that passes its own checks, is dropped and named. It comes from a block that passed its identity and crc checks, so that suffix's hole is damage, and the attach refuses `Unloadable(Unreadable)` when a unit or block went unread and `Unloadable(StaleWrite)` otherwise, as rows `attach-unreadable` and `attach-stale-write` state. | none | skip | `recovery::delta_replay_tests::a_damaged_remove_block_stops_inserts_and_leaves_one_owner_per_unit`, `recovery::delta_replay_tests::a_malformed_record_or_an_unopened_continuation_is_a_hole_that_names_the_inserts_it_drops` |
//! | `guard-refusal` | Load guard, batch and streamed | The entries break a guard rule: more than `n_max` entries (`Entries`), an entry out of bounds (`Bounds`), a shared key (`Key`) or slot (`Slot`), an extent total past the capacity (`Units`), or overlapping extents (`Overlap`). The warm attach refuses `Units` at its marks where the entries it restores hold more units than the capacity, behind each refusal of the stage and of the conversion. Nothing loads, and the attach refuses `Unloadable` with the rule, or `Unloadable(Unreadable)` for the `Entries` rule of the final set beside a suffix block whose read failed. | `guard-refusal` | refuse | `recovery::capture_tests::load_guard_refuses`, `recovery::load_guard_tests::random_checkpoints_get_the_reference_verdict`, `recovery::checkpoint_tests::an_out_of_bounds_row_outranks_units_wherever_it_lies`, `volume::warm::tests::a_load_past_the_unit_capacity_waits_for_the_clock_and_a_trusted_reading_opens_it_or_refuses_its_units` |
//! | `attach-unreadable` | Warm attach: stage | A unit of the slot or a block of its suffix went unread, and the slot passed the guard; or a block of its suffix failed its read, and the slot failed only the `Entries` rule of the final set. The attach refuses `Unloadable(Unreadable)` and installs nothing. | `attach-unreadable` | refuse | `volume::warm::read_tests::a_failed_slot_read_counts_as_unread_and_installs_nothing`, `volume::warm::read_tests::a_failed_read_at_each_position_of_a_warm_attach_installs_nothing`, `volume::warm::read_tests::a_final_set_past_the_entry_cap_beside_a_failed_suffix_read_ends_unreadable` |
//! | `attach-stale-write` | Warm attach: stage | The slot loads cold with `StaleWrite`, the suffix history is damaged, or the slot's failed data units left no whole entry. The attach refuses `Unloadable(StaleWrite)` and installs nothing. | `attach-stale-write` | refuse | `volume::warm::tests::a_damaged_load_installs_its_survivors_only_with_its_loss_record`, `volume::warm::read_tests::a_suffix_remove_reaches_the_warm_load_and_the_predecessor_suffix_is_certified_to_its_hole` |
//! | `attach-other-encoding` | Warm attach: suffix replay and stage | When a suffix block at or above its suffix's certified end matches the other block-write encoding for the same shard, session and LSN, warm attach returns `Unloadable(OtherEncoding)` before installing data. The readiness is withheld, the attach writes neither the device nor the shard record, and a host restart over such a block holds with the same checkpoint named. The row covers the blocks that a replay reads. | `attach-other-encoding` | refuse | `volume::warm_encoding_tests::a_warm_load_over_a_suffix_block_of_the_other_encoding_refuses_and_holds_with_nothing_written`, `volume::warm_encoding_tests::a_warm_load_over_a_tail_block_of_neither_encoding_keeps_the_rule_for_a_tail_hole`, `volume::warm_encoding_tests::a_block_of_the_other_encoding_below_the_certified_end_keeps_the_stale_write_refusal`, `volume::warm_encoding_tests::a_host_restart_over_a_suffix_block_of_the_other_encoding_holds_with_the_same_checkpoint_named`, `volume::warm_encoding_tests::a_block_of_the_other_encoding_above_a_hole_at_the_certified_end_refuses_as_the_other_encoding`, `volume::warm::tests::a_block_of_the_other_encoding_refuses_behind_the_guard_s_refusal_and_an_unread_block` |
//! | `withheld-entry` | Slot decode, suffix replay and warm attach | A valid checkpoint unit holds an entry of a session the reader does not admit, or two suffix entries of one level, neither superseded, share a unit or a slot. The reader withholds them, and the attach refuses `Unloadable(Unrestorable)` and installs nothing. | `attach-unrestorable` | refuse | `recovery::delta_replay_tests::entries_of_one_level_sharing_a_unit_or_slot_are_both_withheld_and_adjacent_spans_are_kept`, `recovery::delta_replay_tests::a_withheld_entry_bars_its_units_from_earlier_levels`, `recovery::delta_replay_tests::many_entries_claiming_one_unit_are_withheld_together_or_superseded_by_a_later_level`, `volume::warm::tests::a_slot_entry_the_decode_withholds_refuses_the_stage` |

mod capture;
#[cfg(test)]
pub(crate) use capture::NO_SIDE_CAP;
pub use capture::{
    Capture, CaptureEntry, CaptureEpoch, CaptureError, CaptureStarted, CutIntact, SideCap,
    SideMark, Unvisited,
};
mod capture_policy;
pub use capture_policy::{CaptureConfig, CapturePolicy};
mod load_guard;
#[cfg(kani)]
mod load_guard_kani;
pub use load_guard::{
    EvictCause, GuardedLoad, LoadCause, LoadEvent, LoadLimits, LoadRefusal, guarded_load,
    load_guard,
};
mod block;
crate::outside_net_unit! {
#[cfg(test)]
mod capture_membership_tests;
}
#[cfg(test)]
pub(crate) mod capture_tests;
#[cfg(test)]
#[path = "capture_trace_tests.rs"]
pub(crate) mod capture_trace;
crate::outside_net_unit! {
#[cfg(test)]
mod capture_unrecorded_leave_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod cause_tests;
}
pub mod checkpoint;
#[cfg(test)]
pub(crate) mod checkpoint_tests;
crate::outside_net_unit! {
#[cfg(test)]
pub(crate) mod compact_unit_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod confirm_read_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod confirm_rule_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod corruption_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod damaged_slot_tests;
}
pub(crate) mod delta;
pub(crate) mod delta_replay;
#[cfg(test)]
pub(crate) mod delta_replay_tests;
#[cfg(test)]
pub(crate) mod delta_tests;
mod durable;
crate::outside_net_unit! {
#[cfg(test)]
mod first_landing_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod guarded_load_cold_tests;
}
pub(crate) mod io_share;
crate::outside_net_unit! {
#[cfg(test)]
mod io_share_tests;
}
pub use io_share::HostShare;
pub(crate) use io_share::{IoClass, IoShare};
mod journal;
crate::outside_net_unit! {
#[cfg(test)]
pub(crate) mod key_pair_tests;
}
#[cfg(test)]
pub(crate) mod label_tests;
mod layout;
crate::outside_net_unit! {
#[cfg(test)]
mod layout_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod load_guard_tests;
}
pub(crate) mod look;
mod persisted;
crate::outside_net_unit! {
#[cfg(test)]
mod persisted_tests;
}
mod root;
crate::outside_net_unit! {
#[cfg(test)]
mod root_tests;
}
#[cfg(test)]
pub(crate) mod sealed_tests;
mod sector;
#[cfg(kani)]
mod sector_kani;
crate::outside_net_unit! {
#[cfg(test)]
mod sector_tests;
}
mod session;
crate::outside_net_unit! {
#[cfg(test)]
mod session_move_tests;
}
#[cfg(test)]
mod session_tests;
crate::outside_net_unit! {
#[cfg(test)]
mod slot_counts_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod stale_root_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod stored_generation_tests;
}
pub(crate) mod suffix;
crate::outside_net_unit! {
#[cfg(test)]
mod suffix_margin_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod suffix_refusal_tests;
}
#[cfg(test)]
pub(crate) mod suffix_tests;
crate::outside_net_unit! {
#[cfg(test)]
mod tail_confirm_tests;
}
#[cfg(test)]
pub(crate) mod unwritten_tests;
#[cfg(test)]
pub(crate) use session_tests::{
    next_session, restart_sessions, session_at, session_on, session_over, upcoming_session,
};

pub use block::FormatId;
#[cfg(test)]
pub(crate) use block::Layout;
pub(crate) use block::SECTORED as SEALED_BLOCK_VERSION;
pub(crate) use block::Undecodable;
pub(crate) use block::VERSION as BLOCK_VERSION;
pub(crate) use block::{Pattern, Roots, field, patterned, roots, zero};
#[cfg(test)]
pub(crate) use durable::LSN_SHIFT;
#[cfg(test)]
pub(crate) use durable::position;
pub(crate) use durable::{LSN_LIMIT, LSN_READ_LIMIT, NO_RECORD, reusable};
#[cfg(all(test, loom))]
pub(crate) use durable::{advance, position as journal_position};
pub(crate) use journal::{Attachment, JournalHold, JournalWords, PARKED_EPOCH, epoch_of};
pub(crate) use layout::UNIT_BYTES;
pub use layout::{Slot, TileRefusal};
pub(crate) use look::{HeldBack, Looked};
pub use persisted::AreaRefusal;
pub(crate) use persisted::{Area, Persisted, Recorded};
pub(crate) use root::{
    Decision, Elsewhere, Labeled, Probe, Probed, ROOT_AREA, Root, StoreLabel, Wide, beside,
    candidates, damaged, decide, decide_kept, decide_under, elsewhere, encode_in, probe, unowned,
    warm_format, warm_gate_under,
};
#[cfg(test)]
pub(crate) use root::{PROBES, decode, decode_written, encode};
pub use session::{Session, SessionRefusal};

/// The volume reports attach-bootstrap progress, bootstrap refusal, or terminal metadata failure ([`MetadataFailed`](Self::MetadataFailed)).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MetadataOutcome {
    /// The bootstrap is waiting for serving authority or running its attach gate, probing the root slots, writing its RESET roots, or loading a warm bootstrap, or a stop or the volume's loss ended it with no evidence of whether a root write landed.
    Bootstrapping,
    /// Both root slots decode invalid; the volume writes to them only after [`Volume::format`](super::Volume::format).
    Unformatted,
    /// Both RESET roots are persisted and payload writes are admitted, or a warm bootstrap committed allocation readiness over its guarded slot load with no root write.
    Open,
    /// The read of `slot` ended in a failure or a stop, or the table refused its submit for good while the device stayed live.
    /// Under `Labeled::Unlabeled` or `Labeled::Pending`, if both slots decode as invalid, cold bootstrap rereads A then B and returns `SlotUnreadable` for the first slot whose reread fails or whose crc32c differs between reads.
    SlotUnreadable { slot: Slot },
    /// `slot` holds a block of encoding version `version`, which this build reads as foreign: a block whose role byte
    /// or crc does not check, such as a root whose version field was damaged, or a whole root of another version
    /// beside a valid root of this version.
    /// A sealed cold bootstrap also ends `Unsupported` with `slot` `B` for a whole block of another version at a longer
    /// layout's slot B position: a root there beside a valid sealed root, or a block of another role.
    Unsupported { slot: Slot, version: u16 },
    /// The slots hold roots of two format IDs, or a slot records the layout of another prefix or block length.
    /// A sealed cold bootstrap also ends `FormatMismatch` for a whole root of this version under a longer unit, in
    /// slot A or at a longer layout's slot B position.
    FormatMismatch,
    /// Both slots hold roots of equal `(generation, root sequence)` whose other decoded fields differ.
    TiedRoots,
    /// A valid root holds a generation at or above the tenure's session; the bootstrap writes no root.
    StaleSession,
    /// The attach refused at its gate for the reason given, before any medium command.
    Unfenced(super::volume::GateRefusal),
    /// The format's entropy draw failed or returned all zeros.
    EntropyUnavailable,
    /// A warm bootstrap's setup, allocator rebuild, worker, pool or capture gate, or index publication failed, its recovery helpers could not start, or one of its helper jobs panicked, with no device or record write; or a pending suffix block of a log packed under another block-write verdict than the metadata area's, or a suffix log opened under another shard or session than the volume's attached authority, or one that holds a record and no shard and session. The delta writer also reports `MetadataFailed` for a suffix log whose recorded layout the volume does not admit (`Volume::admits_layout`), before it applies a block's result or takes the next block. Admission closed.
    /// A RESET root write whose `Failed` terminals exceed `metadata_retries`, or whose submit the table refused for good while the device stayed live, ends the metadata `MetadataFailed`.
    /// A suffix block whose failed writes exceed `metadata_retries`, or a taken block whose unit maps to no range the metadata area qualifies, ends the metadata `MetadataFailed`. A log over a layout whose delta units lie outside the metadata area is refused for its layout, ahead of the take.
    /// Warm bootstrap ends with `MetadataFailed` when `SlotDecode::finish` returns `None` because a helper failed a job or the allocator refused a decode allocation.
    MetadataFailed,
    /// Two restored keys share one fingerprint under this storage's hasher.
    Collided,
    /// `slot` holds a whole root of encoding version `version`, which this build refuses, and neither slot holds a valid
    /// root of this build's version: a volume another build formatted (FOREIGN-FORMAT in `recovery::root`). A cold or
    /// a warm bootstrap ends so after its two root probes, before any other read and with no write.
    /// On a sealed area a cold bootstrap first reads a longer root at its recorded length and the slot B candidates,
    /// and ends `ForeignFormat` with `slot` `B` for a whole root of another version at a candidate beside two invalid
    /// sealed slots.
    ForeignFormat { slot: Slot, version: u16 },
    /// A warm load refused for the reason given before its readiness commit, with no device or record write: the guard's verdict, an unread unit or suffix block (`Unreadable`), a suffix block of the other block-write verdict's encoding (`OtherEncoding`), damaged suffix history (`StaleWrite`), warm allocations past the engine budget (`Memory`), an extent, tail or slot past this storage's geometry, or a chunk or a place in its run that 32 bits cannot name (`Bounds`), an entry the install cannot restore, a slot or suffix entry the decode withheld, or a clock contract, reading or sample that withholds a present pair the load may hold (`Unrestorable`), overlapping restored extents (`Overlap`), or a restored slot the pool cannot take or an exhausted insertion clock (`Slot`).
    Unloadable(LoadRefusal),
    /// On a single-reach shard record, bootstrap returns `OtherDevice` when a valid root carries a format ID that differs
    /// from the label's or accompanies an unlabeled record. The bootstrap leaves both root slots unchanged.
    OtherDevice,
    /// On a single-reach shard record under a committed label, bootstrap returns `BlankDevice` when both slots decode
    /// invalid after root validation. On a sealed area, warm bootstrap reads the wider roots before declaring the device
    /// blank. The bootstrap leaves both root slots unchanged.
    BlankDevice,
}
