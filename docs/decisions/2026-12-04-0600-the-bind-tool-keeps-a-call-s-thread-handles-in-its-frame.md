The bind tool keeps the handles of the threads a call
starts in an array of the call's frame, lends `joined` the slots it filled,
and joins them under a guard that also joins when the call's own share
panics. Reason: the `Vec` that held the handles asked the allocator for 96
bytes a walk round and a write-combining check on one core, and up to four
times and 768 bytes a round on 32 cores, and filling and draining it ran
beside the allocator's own work. Two other forms were weighed. An array that
`joined` takes whole and maps slot by slot asks the allocator for nothing
too, and walks all 32 slots of a round's array for one walker. Joining each
thread in the loop that starts them keeps no handle and runs the walkers
one after another. The walk forgets its array behind the join, where every
slot is empty, which spares the drop's look at 32 slots. The cost that
stays is the join itself in place of the detach it replaces.
