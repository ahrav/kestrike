# 2026-12-31. The settings reader of `kestrike-end-to-end` holds `mappings` to its form

From 2026-12-31 `Settings::read` of
`crates/kestrike/benches/end_to_end/settings.rs` refuses a `mappings`
that is no absolute path, or whose last component is not `mappings` by
the library's `soak::names_mappings`, as `mappings is out of its form`.
The run ends at status 2 with the settings file's path and that
sentence, ahead of the read of the plan, of any child and of the
client's start, and the sentence holds no byte of the value.

Before, the reader took every value of `mappings`, and such a value
reached the client's start. The start refused it by its own check of
the same form, and the program printed that refusal with the value in
it: `the hosted client did not start: Config(Mappings(...))`, the value
quoted inside. The settings file holds the credential, and by the
reader's rule no sentence it hands to the error stream holds a byte of
the file, also where the credential stands on another line than its
own: here the credential's digits as the value of `mappings`, alone or
as a relative directory of it, reached the error stream.

The start's own check stays in the library, where a value that this
reader took no longer fails it. Every refusal of a start behind that
check keeps its words, the one that names the reboot among them.

Reason: the program names a fault of a value of the settings file by
the setting and never by the value, as it does for the plan, the tape,
the samples file and `page_command`.

Limits: a `mappings` in its form is still a value of the file, and a
refusal of the start that states the mappings' path prints an absolute
path that ends in `mappings`. Digits that stand as a directory of such a
path reach that sentence. The rows of
`a_value_out_of_its_form_is_refused_under_its_name` hold the credential's
digits alone, under a relative directory and as the last component of an
absolute path. No run with a hosted client on a device was made for this
entry.
