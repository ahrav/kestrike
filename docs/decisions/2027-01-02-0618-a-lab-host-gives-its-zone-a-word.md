# 2027-01-02. A lab host gives its zone a word, and one judgment reads the words of a zone

A lab build holds a zone word (`crates/kestrike/src/failover/report/zone_word.rs`):
a host's own statement of the zone it stands in, for the service of that zone.
A word holds the host's number in the zone's directory and the instance, the
volume and the zone name of the host's verified assignment, sealed under the
host's report key with the label `ebs-zone-word-01`. One function,
`judge`, takes the words of a zone, the hosts its directory lists and the
zone's configured name, and answers yes only where every listed host has a
word that holds. Its answer says whether it names a volume.

- The module is declared under `cfg(any(test, kestrike_lab))`. No shipped build
  compiles the word, the judgment or the maker, and `gates_closed_tests` holds
  the declaration and the maker in its seventh clause.
- The maker, `lab_zone_word`, is a lab item behind the lab door. It reads the
  host key and the assignment through the owner lock's one read and returns
  the word's bytes alone. `kestrike-owner zone-word --config FILE --host N
  --out PATH` calls it behind `BuiltHere::ask` and writes one new file.
- The seal is the tag of `report::sha256`, which seals a report and a status.
  The label and the magic are the word's own, so no report verifies as a
  word and no word as a report.
- The judgment constructs no gate. `StandbyGate::lab` stays the one door by
  which a lab build acts on a zone's plan, with its one argument.

Reason: a zone's service that carries out its plan takes disks away from
hosts. In the lab that is allowed for a zone whose hosts are all the lab's
own, and only a host can say that it is one: it holds its key and its
assignment, and the service holds neither and cannot read them as its user
stands. The service holds each host's report key in its directory file, so
it can check a seal of each host of its zone.

Five choices stand with it:

- The host's number comes from the maker's command line. The assignment
  states none. The judgment holds the number: a word verifies under the key
  the directory lists for the number it names, so a word under another
  host's number reads as a broken seal for that host and as no word for its
  own.
- Bytes that open with the word's magic and name a listed host, and are of
  another version or another length or hold a text outside its rule, count
  against that host. Bytes that name no host count for nobody.
- Every word that names a host has to hold. A host with several volumes
  gives a word for each.
- A word has no age. The directory takes it back: the host's entry goes out
  first, and from the next directory on the word names no listed host.
- A word whose volume field is zero throughout says that its host holds no
  volume. It holds for its host and names no volume, so a listed host that
  only probes can give its word. The maker makes the full word of a host
  whose assignment verifies, or none: which key a host with no volume holds,
  and which command makes its word, is not decided here, and no code of this
  tree makes that word.

Not taken: a word the service reads from the host's own assignment. The
service's user cannot read an owner's state directory, and no mode and no
right is widened for it. Not taken: an age or a sequence in the word. A
service that starts again behind a loss has to take the word it took
before.
