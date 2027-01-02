# The promises of a block storage volume

A block storage engine in this repository has to keep each promise below.

The names S1 to S6, B1 to B7, D1 to D8 and V1 to V4 belong to this document. A record elsewhere writes the word ahead of the name, as `promise S1`. The four supplies that the cache takes from a device are other statements under the names S1 to S4, in `crates/kestrike/src/storage/device/acceptance.rs`, and a record writes one of those as `supply S1`.

Four words of this document name things outside it. The panel is the body that approves a change of these promises. No body approves a change that makes a promise weaker, and `AGENTS.md` says beside its section "Ownership and autonomy" what holds where a promise looks impossible: its words stay. The campaign is the work that builds the engine. The approved text is this document as it stands on the main branch. The plugin is the tool that takes a property into a ledger from that text.

A design that cannot keep one is dropped. How to keep them is open. A promise says what a user can rely on. If one turns out to demand a mechanism, that is a fault in its wording, and the panel may reword it as long as users lose nothing.

Shared parts:

- S1. Memory whose address a device holds is not reused or freed until the command has returned or the device is proven stopped.
- S2. A physical range is not handed out while a reader, a write, a holder or a recovery record still names it. A range whose write failed or has an unknown end stays out until a proven stop.
- S3. For each device, the shared layer states what event makes a write durable, the largest write that lands whole, and which losses the data survives. Without evidence it says "unknown". An engine refuses to open on a device that gives less than it needs.
- S4. Every failure, short transfer, late completion and lost device reaches the engine. The shared layer never drops, repairs or retries on its own.
- S5. Only the current owner's commands take effect.
- S6. Memory, commands in flight and work per turn each have a bound, fixed when the engine opens and never passed. The hot path allocates nothing.

Block storage:

- B1. Every acknowledged write survives a process crash, a host crash and a power loss, on a device whose S3 statement covers that loss.
- B2. A read returns the newest acknowledged write of that block, or a later write not yet acknowledged. It never returns older data or another volume's data. A value read after a recovery is not undone by a later crash.
- B3. After a crash each logical block is wholly old or wholly new.
- B4. Damage is reported. If damage cost an acknowledged write, recovery marks the affected range or refuses to open. It never opens as if whole. After a crash with no damage it opens, with no operator.
- B5. A block never written reads as zeros. A discard is a write of zeros.
- B6. A write the engine cannot store fails. A full volume refuses the write before acknowledging it.
- B7. After a new owner attaches, no write from an older owner takes effect.

Replicated and distributed volumes:

- D1. An acknowledged write survives the permanent loss of any f hosts and their drives. Each volume's f is fixed when it is created.
- D2. A volume behaves as one copy. B1 to B7 hold for the whole volume through failover, network splits and changes of membership.
- D3. When the volume cannot keep D1 and D2 for a new write, it does not acknowledge the write. It never splits into two histories.
- D4. The volume never relies on a copy for data that copy does not have. This covers copies that lost or forgot data, came back empty, or are still catching up.
- D5. A bad block on one copy is found before it is returned to a reader or used to repair another copy, and is repaired while the volume still holds enough good data to do it. Bad means damaged, out of date because a device write was lost, or holding data meant for another address. This holds while at most f copies of the block are bad or lost at once.
- D6. While at most f hosts are lost and the rest can talk, the volume comes back into service with no operator.
- D7. Losing any one failure zone loses no acknowledged write, and the volume comes back into service with no operator. If the cluster has too few zones for this, the engine says so when the volume is created and makes no zone claim.
- D8. The operator is warned before the cluster runs out of room to restore full protection after losing one more host or zone.

Snapshots, growth and moves:

- V1. A snapshot is the volume at one moment. It holds every write acknowledged before it was asked for. If it holds a write, it also holds every write that was acknowledged before that one was submitted, anywhere in the volume. Later writes, and the deletion of other snapshots, never change it.
- V2. A restore or a clone is a new volume equal to the snapshot. The original is untouched.
- V3. Growing or moving a volume loses no acknowledged write, and D2 holds throughout.
- V4. A backup can be restored without the cluster that made it, and the result equals the snapshot it came from.

Terms. The plugin treats a limit or fault assumption missing from the approved text as a guess, so these count as part of it:

- A crash can come at any point, any number of times in a row, and during recovery. Every host crashing at once is a crash, so B1 covers it.
- A logical block is 4 KiB and aligned. In a write of several blocks, each block is whole on its own.
- One write is newer than another if it was submitted after the other was acknowledged. Writes that overlap in time may take either order. It is one order: the answer of every read, ahead of a crash and behind it, fits that order, and no recovery changes it.
- Damage is wrong bytes or a read error from one 4 KiB block of a device at a time, the last record written included. An engine may claim more. A device write that was reported done and never landed, or landed at the wrong address, is outside B4, because one device may hold no evidence of it. With copies on other hosts it is covered by D5.
- A device is proven stopped when a read of its state shows that every transfer it started has ended, that it can start no more, and that no write it accepted can still land.
- A volume has one writer at a time.
- A copy is any form of the data kept on another host, whole or coded in fragments.
- Memory and processors are assumed to compute correctly. A fault there, before the engine has protected the data, is outside these promises.
- The promises end at the volume. If a platform leaves an old instance of an application running, the engine stops its writes, and cannot stop it from answering users out of its own memory.
- A failure zone is a group of hosts that the operator says can fail together, such as a rack that shares power or a switch.
- Hosts can stop, run slow, or come back empty. Messages can be lost, delayed, repeated, reordered or damaged, and the network can split in any way. No host lies on purpose.
- Correctness never depends on timing. The one exception is reads: a design may use leases if the claim states the clock error it assumes and the campaign tests it.

The object cache keeps the guarantees Kestrike states for it today, in `docs/durability-guarantees.md` and in its six invariants I1 to I6. At commit `cc74cf4f7ee878dac84b0a7a42959c698e511b62`, `verification/obligations.json` states I1, I2, I4 and I6 in the record `single-reach-power-cuts-restart-on-a-durable-prefix-of-the-ledger`, and I3 and I5 in the record `single-reach-replacements-depose-the-old-owner-and-refuse-the-old-device`. The shared layer reports what happened, and each engine decides what to do about it.

The panel may add promises for a design it picks, or make these stricter. It may not weaken one.
