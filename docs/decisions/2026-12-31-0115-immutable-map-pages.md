# 2026-12-31. Replace a map path and leave its old root whole

The booked block count sizes the member and sets the depth of its map, so
a path stays valid behind a change of the volume's current size. A leaf
names 204 blocks and a directory 128 children, up to four directory
levels. A replacement writes changed children ahead of their parent and
reports the path only on success, so a failed write leaves the older root
whole.

The store has to resolve the exact immutable page of an ID or report an
error. A page's kind, its first block and its own seal do not tell it from
an older page at the same address or from a page of another volume.
