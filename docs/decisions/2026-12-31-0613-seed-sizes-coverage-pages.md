# 2026-12-31. A seed sizes its coverage pages for four thirds of its keys' entries, with 1,704 entries a page or more

The seed of a fresh volume's records sizes the shard's coverage pages so
that the keys' entries stand at or under three quarters of the entries
the pages take in sum, and so that a page takes 426 entries or more for
each of a key's four intervals, 1,704 in all (`paged` and `PAGE_FLOOR` in
`crates/kestrike/src/host/owner_store.rs`). The sizing holds the store's
limit on a page's value and the bounds of a shard record's create
together: each page's cap inside the store's limit, the count of pages
inside the fence's span, and the entries of all pages at or under the
coverage ceiling. The most keys a seed sizes are 688,127. A configuration
whose keys have no such pages is refused ahead of the owner lock, with
nothing removed.

Reason: a key's entries stay on one page, so pages sized for the exact
sum of the entries fill unevenly, and a volume seeded so would meet a
full page under its planned keys.

This replaces no decision.
