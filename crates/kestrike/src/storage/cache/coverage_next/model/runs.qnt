/// Directed runs of `shardfloor.qnt`: the rule through a raise, a start that reads no base, a start that must
/// read the bases and a late fold, and one run for each wrong form that ends in the breach it is expected to
/// make. `quint test --backend typescript --max-samples 1 --main <module> runs.qnt`.
module ruleRuns {
  import shardfloor(BOUND = 60, TENURES = 3, START = 1, NPAGES = 1, TOP = 2, FLOOR = true, WRONG = 0).* from "./shardfloor"
  /// Tenure 1 commits `(1, 1)` and `(2, 2)` and raises the floor to 1: the first segment's name leaves with no
  /// fold. Tenure 2 fences, is ready with no base read, answers a repeat from its fence's reply, admits a fill
  /// above the floor and refuses one below it.
  run raiseDropsBelowAndSkips = init
    .then(invalidate(1, 1, 1)).then(applyId(1)).then(replyId(1)).then(applyId(2)).then(replyId(2))
    .then(invalidate(1, 2, 2)).then(applyId(3)).then(replyId(3)).then(applyId(4)).then(replyId(4))
    .expect(acks.size() == 2 and hd.named.size() == 2 and safety)
    .then(raise(1)).then(applyId(5)).then(replyId(5))
    .expect(hd.floor == 1 and hd.named == Set((1, 1)) and witnessFloorAlone and safety)
    .then(fence(2)).then(applyId(6)).then(replyId(6))
    .expect(ready(2) and based.get(2) == Set() and witnessSkip and covered(2, 1, 1) and covered(2, 2, 2) and safety)
    .then(repeat(2, 1, 1))
    .expect(witnessRepeat and safety)
    .then(fill(2, 1, 2)).then(fill(2, 2, 1))
    .expect(witnessAbove and witnessUnder and safety)
  /// Tenure 1 folds `(1, 2)` and trims: `folded` is 2. Tenure 2 is ready only behind its base read. It raises
  /// the floor twice, writes the base with the entry left out, and tenure 3 is ready with no base read.
  run foldThenMustRead = init
    .then(invalidate(1, 1, 2)).then(applyId(1)).then(replyId(1)).then(applyId(2)).then(replyId(2))
    .then(foldBase(1, 0)).then(applyId(3)).then(replyId(3))
    .then(trim(1)).then(applyId(4)).then(replyId(4))
    .expect(hd.folded == 2 and hd.named.size() == 0 and witnessFoldAndTrim and safety)
    .then(fence(2)).then(applyId(5)).then(replyId(5))
    .expect(must.contains(2) and not(ready(2)) and safety)
    .then(readBase(2, 0))
    .expect(ready(2) and covered(2, 1, 2) and witnessMust and safety)
    .then(raise(2)).then(applyId(6)).then(replyId(6))
    .then(raise(2)).then(applyId(7)).then(replyId(7))
    .expect(hd.floor == 2 and hd.folded == 2 and safety)
    .then(foldBase(2, 0)).then(applyId(8)).then(replyId(8))
    .expect(base.get(0).entries == Set() and witnessBaseShrank and safety)
    .then(fence(3)).then(applyId(9)).then(replyId(9))
    .expect(ready(3) and based.get(3) == Set() and covered(3, 1, 2) and safety)
  /// Tenure 1's fold is in flight when tenure 2 fences and is ready with no base read. The fold lands late.
  /// Tenure 2 reads the base before it trims the name, and the trim raises `folded`.
  run lateFoldBehindSkip = init
    .then(invalidate(1, 1, 2)).then(applyId(1)).then(replyId(1)).then(applyId(2)).then(replyId(2))
    .then(foldBase(1, 0))
    .then(fence(2)).then(applyId(4)).then(replyId(4))
    .expect(ready(2) and based.get(2) == Set() and covered(2, 1, 2) and safety)
    .then(applyId(3))
    .expect(witnessLateFold and safety)
    .then(readBase(2, 0)).then(trim(2)).then(applyId(5)).then(replyId(5))
    .expect(hd.folded == 2 and hd.named.size() == 0 and StoredUnion and safety)
}
module w1Runs {
  import shardfloor(BOUND = 60, TENURES = 2, START = 1, NPAGES = 1, TOP = 2, FLOOR = true, WRONG = 1).* from "./shardfloor"
  run ackAtSegment = init
    .then(invalidate(1, 1, 1)).then(applyId(2)).then(replyId(2))
    .expect(acks.size() == 1 and not(StoredUnion) and not(NoAckBeforeAuthoritative))
}
module w2Runs {
  import shardfloor(BOUND = 60, TENURES = 2, START = 1, NPAGES = 1, TOP = 2, FLOOR = true, WRONG = 2).* from "./shardfloor"
  run dropInlineOnSend = init
    .then(invalidate(1, 1, 1)).then(applyId(1)).then(replyId(1))
    .expect(StoredUnion)
    .then(trim(1)).then(applyId(3))
    .expect(acks.size() == 1 and not(StoredUnion) and not(StoredNeverDecreases))
}
module w3Runs {
  import shardfloor(BOUND = 60, TENURES = 2, START = 1, NPAGES = 1, TOP = 2, FLOOR = true, WRONG = 3).* from "./shardfloor"
  run dropNameOnSend = init
    .then(invalidate(1, 1, 1)).then(applyId(1)).then(replyId(1)).then(applyId(2)).then(replyId(2))
    .then(foldBase(1, 0)).then(trim(1)).then(applyId(4))
    .expect(acks.size() == 1 and not(StoredUnion) and not(StoredNeverDecreases))
}
module w4Runs {
  import shardfloor(BOUND = 60, TENURES = 2, START = 1, NPAGES = 1, TOP = 2, FLOOR = true, WRONG = 4).* from "./shardfloor"
  run numberAlone = init
    .then(invalidate(1, 1, 1))
    .then(fence(2)).then(applyId(3)).then(replyId(3)).then(readBase(2, 0))
    .then(invalidate(2, 2, 1))
    .then(applyId(2)).then(applyId(5)).then(replyId(5))
    .expect(durable.get(2).contains((0, 0)) and safety)
    .then(applyId(4)).then(replyId(4))
    .expect(acks.size() == 1 and safety)
    .then(trim(2)).then(applyId(6))
    .expect(not(StoredUnion) and not(StoredNeverDecreases))
}
module w5Runs {
  import shardfloor(BOUND = 60, TENURES = 1, START = 1, NPAGES = 1, TOP = 2, FLOOR = true, WRONG = 5).* from "./shardfloor"
  run baseReplaced = init
    .then(invalidate(1, 1, 1)).then(applyId(1)).then(replyId(1)).then(applyId(2)).then(replyId(2))
    .then(foldBase(1, 0)).then(applyId(3)).then(replyId(3))
    .then(trim(1)).then(applyId(4)).then(replyId(4))
    .expect(hd.named.size() == 0 and safety)
    .then(invalidate(1, 2, 1)).then(applyId(5)).then(replyId(5)).then(applyId(6)).then(replyId(6))
    .then(foldBase(1, 0)).then(applyId(7))
    .expect(acks.size() == 2 and not(StoredUnion) and not(StoredNeverDecreases))
}
module w6Runs {
  import shardfloor(BOUND = 60, TENURES = 2, START = 2, NPAGES = 1, TOP = 2, FLOOR = true, WRONG = 6).* from "./shardfloor"
  run baseAheadOfFence = init
    .then(readBase(2, 0))
    .then(foldBase(1, 0)).then(applyId(2)).then(replyId(2))
    .then(trim(1)).then(applyId(3)).then(replyId(3))
    .expect(hd.named.size() == 0 and StoredUnion)
    .then(fence(2)).then(applyId(4)).then(replyId(4))
    .expect(ready(2) and not(ReadyCoverageComplete) and not(FenceRead))
}
module w7Runs {
  import shardfloor(BOUND = 60, TENURES = 2, START = 1, NPAGES = 1, TOP = 2, FLOOR = true, WRONG = 7).* from "./shardfloor"
  run numberFromHead = init
    .then(invalidate(1, 1, 1)).then(timeoutId(1)).then(reread(1))
    .then(invalidate(1, 2, 1))
    .then(applyId(2)).then(applyId(4)).then(replyId(4))
    .expect(durable.get(1).contains((1, 0)) and safety)
    .then(applyId(3)).then(replyId(3))
    .expect(acks.size() == 1 and safety)
    .then(trim(1)).then(applyId(5))
    .expect(not(StoredUnion) and not(StoredNeverDecreases))
}
module w11Runs {
  import shardfloor(BOUND = 60, TENURES = 2, START = 1, NPAGES = 1, TOP = 2, FLOOR = true, WRONG = 11).* from "./shardfloor"
  run raiseDropsEveryName = init
    .then(invalidate(1, 1, 2)).then(applyId(1)).then(replyId(1)).then(applyId(2)).then(replyId(2))
    .expect(safety)
    .then(raise(1)).then(applyId(3))
    .expect(hd.floor == 1 and not(StoredUnion) and not(StoredNeverDecreases))
}
module w12Runs {
  import shardfloor(BOUND = 60, TENURES = 2, START = 4, NPAGES = 1, TOP = 2, FLOOR = true, WRONG = 12).* from "./shardfloor"
  run fenceResetsFloor = init
    .expect(safety)
    .then(fence(2)).then(applyId(2))
    .expect(hd.floor == 0 and not(StoredUnion) and not(StoredNeverDecreases))
}
module w13Runs {
  import shardfloor(BOUND = 60, TENURES = 2, START = 4, NPAGES = 1, TOP = 2, FLOOR = true, WRONG = 13).* from "./shardfloor"
  run admissionReadsEntriesAlone = init
    .then(fill(1, 1, 1))
    .expect(resident.contains((1, 1, 1)) and not(NoCoveredResidency))
}
module w14Runs {
  import shardfloor(BOUND = 60, TENURES = 2, START = 1, NPAGES = 1, TOP = 2, FLOOR = true, WRONG = 14).* from "./shardfloor"
  run raiseCoversAtReply = init
    .then(raise(1)).then(fill(1, 1, 1))
    .expect(resident.contains((1, 1, 1)) and safety)
    .then(applyId(1)).then(replyId(1))
    .expect(not(NoCoveredResidency))
}
module w15Runs {
  import shardfloor(BOUND = 60, TENURES = 2, START = 3, NPAGES = 1, TOP = 2, FLOOR = true, WRONG = 15).* from "./shardfloor"
  run baseBelowSentFloor = init
    .expect(safety)
    .then(raise(1)).then(foldBase(1, 0)).then(applyId(3))
    .expect(hd.floor == 0 and base.get(0).entries == Set() and not(StoredUnion) and not(StoredNeverDecreases))
}
module w16Runs {
  import shardfloor(BOUND = 60, TENURES = 2, START = 2, NPAGES = 1, TOP = 2, FLOOR = true, WRONG = 16).* from "./shardfloor"
  run trimLeavesFolded = init
    .then(foldBase(1, 0)).then(applyId(2)).then(replyId(2))
    .then(trim(1)).then(applyId(3))
    .expect(hd.folded == 0 and not(StoredUnion))
    .then(replyId(3)).then(fence(2)).then(applyId(4)).then(replyId(4))
    .expect(ready(2) and not(ReadyCoverageComplete))
}
module w17Runs {
  import shardfloor(BOUND = 60, TENURES = 2, START = 3, NPAGES = 1, TOP = 2, FLOOR = true, WRONG = 17).* from "./shardfloor"
  run startSkipsWhateverTheHeadSays = init
    .then(fence(2)).then(applyId(2)).then(replyId(2))
    .expect(StoredUnion and ready(2) and not(ReadyCoverageComplete) and not(FenceRead))
}
module w18Runs {
  import shardfloor(BOUND = 60, TENURES = 2, START = 1, NPAGES = 1, TOP = 2, FLOOR = true, WRONG = 18).* from "./shardfloor"
  run repeatFromSentFloor = init
    .then(raise(1)).then(repeat(1, 1, 1))
    .expect(acks.size() == 1 and not(NoAckBeforeAuthoritative) and not(StoredUnion))
}
/// The same histories as the floor's wrong forms, under the rule, where the rule has the step at all.
module sameUnderRule {
  import shardfloor(BOUND = 60, TENURES = 2, START = 1, NPAGES = 1, TOP = 2, FLOOR = true, WRONG = 0).* from "./shardfloor"
  run raiseKeepsTheNameAbove = init
    .then(invalidate(1, 1, 2)).then(applyId(1)).then(replyId(1)).then(applyId(2)).then(replyId(2))
    .then(raise(1)).then(applyId(3))
    .expect(hd.floor == 1 and hd.named == Set((1, 0)) and safety)
  run raiseCoversAtSubmit = init
    .then(raise(1)).then(fill(1, 1, 1))
    .expect(refused.contains((1, 1, 1)) and safety)
    .then(applyId(1)).then(replyId(1))
    .expect(safety)
}
