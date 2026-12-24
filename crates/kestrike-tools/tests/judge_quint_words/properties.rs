//! `properties` prints the property names the passing cases of a model's family credit, with the
//! model's digest.

use std::collections::BTreeSet;
use std::fs;

use kestrike_tools::python::hexdigest;

use super::evidence::top;
use super::observed::{made, snapshot, started};

/// Each model under `quint/` with the names `properties` prints for it: the property of each
/// passing, unmutated check or simulation of the model's family, and each name of the model that
/// such a property reaches through its conjuncts. The rows ahead of `starting.qnt` and behind it
/// are the names the verifier's reader gave before the tool took its place.
const MODELS: [(&str, &[&str]); 48] = [
    (
        "allowance.qnt",
        &[
            "ChargeCountsRetired",
            "PressureGatesClaims",
            "RefusalChangesNothing",
            "safety",
        ],
    ),
    (
        "binder.qnt",
        &[
            "OneLiveRecordPerVfioDevice",
            "RecordBeforeDriverExit",
            "ReleaseRestoresOwnRecordOnly",
            "safety",
        ],
    ),
    ("board.qnt", &["OrphanConservation", "safety"]),
    (
        "burst.qnt",
        &[
            "HeldUntilProvenStop",
            "UncertainPoisons",
            "UnprovenStopKeepsHeld",
            "safety",
        ],
    ),
    (
        "capture.qnt",
        &[
            "CaptureConsistent",
            "LedgerConserved",
            "LoadGuardNeverFires",
            "LoadRetains",
            "SideBounded",
            "UnitsExclusive",
            "safety",
        ],
    ),
    (
        "claims.qnt",
        &[
            "ClaimsReturnOnce",
            "ReadyNeverRefusesFull",
            "RefusalKeepsIncumbent",
            "UploadHoldsClaims",
            "safety",
        ],
    ),
    (
        "coverage.qnt",
        &[
            "CoverageNeverDecreases",
            "FenceOrder",
            "FencedCoverageComplete",
            "NoAckBeforeAuthoritative",
            "NoAdoptionFromUnknown",
            "NoCoveredResidency",
            "safety",
        ],
    ),
    (
        "creation.qnt",
        &[
            "CreationReturnsItsOwnRecord",
            "OneAttachForLife",
            "PagesBeforeTheShard",
            "WitnessMeansRecorded",
            "safety",
        ],
    ),
    (
        "custody.qnt",
        &[
            "DeviceHeldStaysCharged",
            "ExitsOnlyByPortReturn",
            "FailedRestartReturnsEvery",
            "UnprovenStopKeepsHeld",
            "safety",
        ],
    ),
    (
        "detect.qnt",
        &[
            "DeclaredCountFollowsWindows",
            "DeclaredNeedsOnsetCount",
            "DeclaredReadingIsFresh",
            "DuplicateChangesNothing",
            "GapUnobserved",
            "GrayExitNeedsProgress",
            "GrayNominationHasSecondClass",
            "GrayPreserved",
            "HealthyWindowNeverDeclares",
            "UnhealthyWindowKeepsSilentExit",
            "declaredProgress",
            "progress",
            "safety",
        ],
    ),
    ("endbind.qnt", &[]),
    (
        "episode.qnt",
        &[
            "ExpiryKeepsQuarantine",
            "ExpiryLosesLinkAndContainsOnce",
            "FaultFreeDisarms",
            "NoStageAfterExpiry",
            "RefusedBeforeAnyStage",
            "safety",
        ],
    ),
    (
        "escrow.qnt",
        &[
            "ClaimSparesPromised",
            "CompleteAtLast",
            "Conservation",
            "EscrowIsRemaining",
            "EscrowWithinFree",
            "PromiseNeedsAllocatable",
            "RefundOnce",
            "RefusalChangesNothing",
            "safety",
        ],
    ),
    (
        "extent.qnt",
        &[
            "HeldDisjoint",
            "IndexNamesMaximalRuns",
            "IndexWithinCapacity",
            "NoDropsMeansWholeFreeSet",
            "PlacementFollowsFit",
            "safety",
        ],
    ),
    (
        "fill.qnt",
        &[
            "DepartsAfterOwnerEnded",
            "LiveOwnerKeepsRecord",
            "OneCurrentPerKey",
            "SerialIssuedOnce",
            "SerialWithinMaximum",
            "WellFormed",
            "safety",
        ],
    ),
    (
        "gate.qnt",
        &[
            "AdmitsExactlyOnce",
            "LoadingOnlyAfterTheGate",
            "NoMediumBeforeTheGate",
            "PassNeedsTheSoleReport",
            "RefusalEndsWithNoMedium",
            "safety",
        ],
    ),
    ("grace.qnt", &["Protected", "safety"]),
    (
        "identity.qnt",
        &[
            "Capacity",
            "ExactBinding",
            "ExactRelease",
            "OneAdmission",
            "OneBindingPerHandle",
            "safety",
        ],
    ),
    (
        "joins.qnt",
        &[
            "AcksAgree",
            "DropCovered",
            "ExclusionCovered",
            "FloorBelowReachable",
            "InvalidationNotReinstated",
            "ReachableHistoryIntact",
            "safety",
        ],
    ),
    (
        "keyops.qnt",
        &[
            "ClosedAdmitsNothing",
            "EvictNoReuse",
            "ExpiredIsLapsed",
            "HitIsLive",
            "NoServeAtDeadline",
            "OneAttempt",
            "OneMapping",
            "PublishComplete",
            "RefusalKeepsIncumbent",
            "RejectOwnsNothing",
            "RemovalLegal",
            "ReuseAtZero",
            "RevokedNeverPublishes",
            "UnitsConserved",
            "safety",
        ],
    ),
    ("lookup.qnt", &["HitOnVisible", "HitRetained", "safety"]),
    (
        "loss.qnt",
        &[
            "ActivatesOnlyUnheld",
            "AttemptAdvancesOnlyOnTerminal",
            "CorrelatedHold",
            "CreateAfterIssue",
            "EveryVolumeRecorded",
            "HeldReadCreatesNothing",
            "HostLossCreatesNothing",
            "NameUnderNamedShard",
            "OneVolumePerToken",
            "OnlyOperatorReleases",
            "ReleaseIsFinal",
            "RetireUnderNamedShard",
            "ShardFromRecords",
            "activatesOnce",
            "activeNotRetired",
            "advanceIsTerminal",
            "callCarriesIssued",
            "callFollowsIssue",
            "callNeedsIsolation",
            "callNeedsLoss",
            "clearIsRelease",
            "createdIsMade",
            "displacedLeftActive",
            "flipNamesShard",
            "flipNeedsLoss",
            "flipReadUnheld",
            "holdNeedsImpairment",
            "latchFollows",
            "latchKeeps",
            "madeIsRecorded",
            "madeKeepsShard",
            "markIsRelease",
            "namedActiveNotRetired",
            "opensHeld",
            "receiptNeedsLoss",
            "recordedHasRecord",
            "releaseStays",
            "releasedUnheld",
            "retireNamesShard",
            "retiredIsLost",
            "safety",
            "spareReadUnheld",
        ],
    ),
    (
        "marklog.qnt",
        &[
            "LoadsBeforeOrAfter",
            "MarksFillPrefix",
            "OneSlotPerKey",
            "ReturnedMarksAreDurable",
            "safety",
        ],
    ),
    (
        "mempool.qnt",
        &[
            "FreesOnlyWhenBothReleased",
            "NoStrayNoMismatch",
            "OutOnceBackOnce",
            "TokenNamesLiveIncarnation",
            "safety",
        ],
    ),
    (
        "mint.qnt",
        &[
            "CrossBehindMint",
            "EndedMintsNothing",
            "InDomain",
            "MintAfterBump",
            "NoEpochReuse",
            "safety",
        ],
    ),
    (
        "overlap.qnt",
        &["endBounded", "lockExcludes", "noH1", "noH2", "withinBound"],
    ),
    (
        "parked.qnt",
        &[
            "DepartureOwesFollowers",
            "OncePerPass",
            "OnlyOwedVisited",
            "OwedIsParked",
            "WithinWake",
            "safety",
        ],
    ),
    (
        "pool.qnt",
        &[
            "HeldStaysOffStack",
            "IncarnationIssuedOnce",
            "NoMutableViewWhileHeld",
            "Partition",
            "ReferencesCounted",
            "safety",
        ],
    ),
    (
        "prefix.qnt",
        &[
            "EntriesBounded",
            "NamedIsPossible",
            "NamedSlotHoldsItsCapture",
            "NoStaleLoad",
            "RefusalSubmitsNothing",
            "safety",
        ],
    ),
    (
        "preserve.qnt",
        &[
            "AttemptsAgree",
            "CutsOwned",
            "DroppedStaysOut",
            "FreeUnexposed",
            "LossIsFaultLocal",
            "NamedIsPossible",
            "NoResurrection",
            "OwnedIntact",
            "Partition",
            "Preserved",
            "RecoveredInstalled",
            "RefusalChangesNothing",
            "Retained",
            "Support",
            "TenureUnique",
            "safety",
        ],
    ),
    (
        "put.qnt",
        &[
            "HeaderLast",
            "PublishedClientBytes",
            "PublishedComplete",
            "SuccessorIsolated",
            "WriteCustody",
            "safety",
        ],
    ),
    (
        "read.qnt",
        &["ChunksVerified", "HeldBound", "OneDone", "safety"],
    ),
    (
        "reclaim.qnt",
        &[
            "ReadersPrecedeReuse",
            "ReturnsOnce",
            "ReusedAsNext",
            "safety",
        ],
    ),
    (
        "register.qnt",
        &[
            "AdmittedOnlyWhileOpen",
            "LeakedPinStays",
            "RefusedEntryKeepsNoNewPin",
            "safety",
        ],
    ),
    ("replay.qnt", &[]),
    (
        "report.qnt",
        &[
            "DataLeavesShare",
            "ReserveRetained",
            "SnapshotOnlyAfterHealthySuccess",
            "TickAdvances",
            "TimedOutEstablishesNothing",
            "safety",
        ],
    ),
    (
        "route.qnt",
        &["RouteMonotonic", "WithdrawalOrdered", "safety"],
    ),
    (
        "saturation.qnt",
        &[
            "LogInductive",
            "RefusalChangesNothing",
            "SlotInductive",
            "WriteMissesNamed",
            "safety",
        ],
    ),
    (
        "session.qnt",
        &[
            "activationBinds",
            "agreement",
            "bounded",
            "dataNamesActive",
            "distinctEpochs",
            "progress",
            "safety",
            "staleChangesNothing",
        ],
    ),
    (
        "settle.qnt",
        &[
            "AnsweredOnce",
            "RefusedOnlyWhileBound",
            "WatermarkCoversAnswered",
            "safety",
        ],
    ),
    ("standbys.qnt", &[]),
    (
        "starting.qnt",
        &[
            "finalNeverReplacesSuccessor",
            "oneAtATime",
            "safety",
            "startingFirst",
            "takenInOrder",
        ],
    ),
    (
        "suffix.qnt",
        &[
            "ColdOpenIsEmpty",
            "DroppedNeverReturns",
            "HandoffCutIsExact",
            "HistoryNotReused",
            "InTenureCapacity",
            "NoConflict",
            "NoResurrection",
            "OneOwner",
            "RecoveredIntact",
            "RefusalChangesNothing",
            "ReplayReflectsCut",
            "Retained",
            "TransferAtCertifiedHead",
            "TransferFollowsPublish",
            "UncertifiedBounded",
            "UnnamedHoldsNothing",
            "safety",
        ],
    ),
    ("tenure.qnt", &[]),
    (
        "visit.qnt",
        &[
            "BlockersHold",
            "ChargeFollowsExtents",
            "OneExtentPerVisit",
            "SlotUntilLastExtent",
            "safety",
        ],
    ),
    (
        "watchdog.qnt",
        &[
            "ContainsAtMostOnce",
            "DeadlineFromOwnArm",
            "ExpiredRefusesRearm",
            "IdleNeverContains",
            "WorkerOutlivesDisarm",
            "safety",
        ],
    ),
    (
        "watermark.qnt",
        &[
            "ClearFollowsPresence",
            "ClearIsAdmitted",
            "DropClearsActivated",
            "DropKeepsValue",
            "MarkIsDurable",
            "NameFollowsUnnamed",
            "NoAdoptionBelowFloor",
            "NoAdoptionBelowMark",
            "RefusalWithdraws",
            "WithdrawnIsSilent",
            "safety",
        ],
    ),
    (
        "window.qnt",
        &[
            "BoundManifest",
            "CompleteNeedsAll",
            "ExposedIsIncomplete",
            "InOrder",
            "InWindow",
            "safety",
        ],
    ),
];

#[test]
fn properties_prints_each_model_s_names_and_digest() {
    let scratch = made();
    let listed = fs::read_dir(top().join("quint")).expect("the models list");
    let models: BTreeSet<String> = listed
        .map(|entry| entry.expect("the models list").file_name())
        .map(|name| name.into_string().expect("a UTF-8 name"))
        .filter(|name| name.ends_with(".qnt"))
        .collect();
    let rows: BTreeSet<String> = MODELS
        .iter()
        .map(|(model, _)| (*model).to_owned())
        .collect();
    assert_eq!(models, rows, "each model has one row");
    std::thread::scope(|scope| {
        for (model, names) in MODELS {
            let directory = scratch.0.as_path();
            scope.spawn(move || {
                let ended = started(directory, &["properties", model], &[]);
                let bytes = fs::read(top().join("quint").join(model)).expect("the model reads");
                let names: Vec<String> = names.iter().map(|name| format!("\"{name}\"")).collect();
                let document = format!(
                    "{{\"properties\": [{}], \"sha256\": \"{}\"}}\n",
                    names.join(", "),
                    hexdigest(&bytes)
                );
                assert_eq!((ended.code, ended.err.as_str()), (Some(0), ""), "{model}");
                assert_eq!(ended.out, document, "{model}");
            });
        }
    });
    assert!(snapshot(&scratch.0).is_empty(), "properties writes no file");
}

#[test]
fn properties_names_a_model_that_does_not_stand_as_unreadable() {
    let scratch = made();
    let ended = started(&scratch.0, &["properties", "absent.qnt"], &[]);
    let document = format!(
        "{{\"unreadable\": \"{}/quint/absent.qnt cannot be read: No such file or directory (os \
         error 2)\"}}\n",
        top().display()
    );
    assert_eq!((ended.code, ended.err.as_str()), (Some(0), ""));
    assert_eq!(ended.out, document);
    assert!(snapshot(&scratch.0).is_empty(), "properties writes no file");
}
