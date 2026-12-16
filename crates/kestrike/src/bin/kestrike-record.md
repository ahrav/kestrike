Decodes one store record and prints its fields.

```text
kestrike-record <key> < value
kestrike-record --help
```

`<key>` is the `pk` of the record's item in the store table: `shard#<shard>`
for a shard record, `volume#<volume id>` for a volume record,
`page#<shard>#<page>` for a coverage page, `standbys#<zone number>` for the
standby census and `replacement#<shard>` for a replacement receipt, each
number in decimal with no leading zero. Standard input holds the bytes of
the item's `val`, the record's encoding, at most 409,600 bytes. The command
reads no store, no file and no credential; a read of the store hands it the
bytes, as in

```text
aws dynamodb get-item --table-name <table> --consistent-read \
    --key '{"pk":{"S":"shard#7"}}' --query Item.val.B --output text |
    base64 -d | kestrike-record 'shard#7'
```

The command prints the key and then the record's fields, one a line. A
shard record and a replacement receipt print each field under its name in
the record's type, with `(g)` beside the generation and `(E)` beside the
attempt counter, a volume by its ID, a host by its number and the namespace
in hexadecimal; a shard record adds one line for each suffix of its
ancestry, and a receipt its create request's token. A census prints its
zone, its count of entries and one line for each entry. A volume record and
a coverage page print in the form their decoder's type prints itself.

It exits 0 where the value decodes as the record of the key's kind and
names the key's shard, volume or zone; a coverage page names none. It exits
1, with the decoder's refusal or the two names on standard error, where
the value does not decode as that kind or names another shard, volume or
zone than the key. It exits 2, with the usage line, for a missing, second
or malformed key, an empty or longer standard input, and a read or write
error. `--help` or `-h` as the one argument prints this text and exits 0.
