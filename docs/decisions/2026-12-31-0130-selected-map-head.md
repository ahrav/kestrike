# 2026-12-31. Keep the applied index, the map root and the count as one head

`block_volume::map::Map` is one selected head: the index of the last log
entry applied, the map root and the number of written blocks. Opening
checks the booking and the count/root combination, not the supplied log
index or the root's contents. `apply` accepts only the next index; `rebind`
selects a different head. An entry without blocks advances the index
alone. A hole returns no mapping. The caller decides
whether it may serve zeros; the map does not track what a copy owes.

Changing only a mark in `lay` does not release a payload place. The release list
is reserved at open and covers a full leaf. The map allocates nothing
more; the page store owns its memory.
An older selectable root or a replay may still need a returned place; the
caller owns its pins.
