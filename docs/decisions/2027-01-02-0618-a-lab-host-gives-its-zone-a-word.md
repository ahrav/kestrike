# 2027-01-02. A lab host gives its zone a word, and one judgment reads the words of a zone

A lab build holds a zone word (`crates/kestrike/src/failover/report/zone_word.rs`):
a host's own statement of the zone it stands in, for the service of that zone.
A word holds the host's number in the zone's directory and the instance and
the zone name of the host's verified assignment, with that assignment's
volume or with no volume, sealed under the
host's report key with the label `ebs-zone-word-01`. A host that has no
assignment yet gives the word of no volume with the instance it shows and
the zone name its metadata gives. One function,
`judge`, takes the words of a zone, the hosts its directory lists and the
zone's configured name, and answers yes only where every listed host has a
word that holds. Its answer says whether it names a volume.

- The module is declared under `cfg(any(test, kestrike_lab))`. No shipped build
  compiles the word, the judgment or the maker, and `gates_closed_tests` holds
  the declaration and the maker in its seventh clause.
- The maker, `lab_zone_word`, is a lab item behind the lab door. It reads the
  host key and the assignment through the owner lock's one read, makes a
  full word only where the assignment names the instance the host shows and the
  volume the host's mappings bind, and
  returns the word's bytes alone. `kestrike-owner zone-word --config FILE
  --host N --out PATH` calls it behind `BuiltHere::ask`, holds the mappings
  to the host's instance and boot as a start of `run` does, and writes one
  new file. The last word `none` behind that line asks for the word that
  states no volume, which the maker makes where its caller passes no volume.
  Over a host key with no assignment it makes that word alone, as the sixth
  choice states.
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

Six choices stand with it:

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
- A word whose volume field is zero throughout says that its host binds no
  volume. It holds for its host under the rules of a full word and names no
  volume, so a listed standby gives its word ahead of its attach, and the
  service that attaches it waits for nobody. The maker writes that word only
  for a call that ends with the word `none`, over a record that is absent or
  is this host's from this boot and binds no volume, in a directory that is
  no owner's below a drive's record. A host that binds a volume hands in no
  such word by it, and a host with no volume gets no word without the word
  `none`. The assignment may name the volume the host is to get, and the
  word does not state it.
- A host that is listed ahead of its volume gets its host key ahead of its
  assignment. `kestrike-owner init --config FILE none` writes the principal
  key file and the host key, each only where absent, and signs no
  assignment: over a record that is absent or is this host's from this boot
  and binds no volume, in a directory that is no owner's below a drive's
  record and that holds no assignment. The maker's word `none` then takes an
  absent assignment, absent by its read and by a look at its name: the word
  states the instance the host shows and the zone name its metadata gives,
  under the report key of that host key. An assignment that stands is never
  passed over: it verifies and names the instance the host shows, or no word
  is made. The `init` that follows the bind keeps the key, draws no second
  one and signs under it, so the report key that the directory lists stays
  the host's own. A host key with no assignment starts no owner and serves
  nothing: each start reads the assignment beside it.

Open with the fifth choice: the maker reads the record and no device, so a
host that holds a volume and whose record a person removed gets the word of
no volume. Nobody then names its volume, and no plan that holds it is
carried out. The look above an owner's directory has the same limit: with
the drive's record removed by a person the command sees no drive. The look
itself was found by a run: a configuration whose state directory was an
`owner.<k>` below a drive that several owners share gave the maker a record
of this host and boot with a network function alone, and the maker without
the look wrote the word of no volume for a host that held the drive. The
word of no volume has no age either: behind the attach it
holds beside the host's full word and names nothing. `init` signs an
assignment only for a volume that the host's records bind. For a host that
never bound one nothing is signed: the sixth choice gives it its key and
its word with no assignment.

Open with the sixth choice: a host that held a volume and whose assignment
a person removed reads as one that never held any, and only its store
record could tell. The word of no volume is then true of today and silent
on yesterday. A state directory that holds a host key alone and is copied
to another machine gives a word there, and no zone takes it: the word
states the instance of the machine that made it, and the zone asks for the
instance that its directory lists for that number, under the report key it
lists. The form takes one owner: over a configuration that names several
owners it is turned down. The lab cases of the form and of the word over a
host key alone run in the owner binary's lab suite, which starts every case
of its test target, and no list of `scripts/rust-lane.sh` names them. They
stand in modules of their own, `lab_tests::unbound` and
`run::tests::unbound`, which the lane's rule on that list does not read. So
the lane does not require them by name: a filter that dropped them would
pass it until the list names them.

Not taken: an assignment for a volume that is not there yet. It would take
back that a volume is signed for only as the mappings' word, and its reach
would be a guess. Not taken: an assignment that names no volume, a new form
that every reader of an assignment would have to turn down. Not taken: a
file that states the zone. The maker reads the zone name from the host's
metadata as `init` does, and where it cannot be read and no assignment
stands it makes no word.

Not taken: a word the service reads from the host's own assignment. The
service's user cannot read an owner's state directory, and no mode and no
right is widened for it. Not taken: an age or a sequence in the word. A
service that starts again behind a loss has to take the word it took
before.
