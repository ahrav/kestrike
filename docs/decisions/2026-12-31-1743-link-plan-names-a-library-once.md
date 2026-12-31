# 2026-12-31. The link plan refuses a library that the install's metadata names as an archive and by `-l`

`link_plan` of `crates/spdk-sys/native/metadata.rs` fails, by the library's
name, where a library stands in the plan's system list, behind the
sanitizer's filter, and among its bundled or whole archives. It does so in
every build that makes a plan, with a lane's measure stated and with none.
Under a sanitizer it also refuses `libasan.a` as an archive of the plan,
bundled or whole.

Reason: the build script copies each archive of the plan, checks the copy
and names it on a link line under a name of its own. A second line
`dylib=<name>` for the same library resolves by the link's search, which
can end at the installed archive or at another file, and no check of the
run read that file. The sanitizer's filter takes the bare `asan` out of the
system list because Rust links its own runtime, and an archive of that
runtime would stand in the link beside Rust's.

What a caller sees: metadata that names `/x/libfoo.a` and `-lfoo` built
before this decision and handed on no digest of the install's patches.
It now fails the build. The pinned SPDK writes such metadata for ISA-L
where it is configured with its compression device
(`CONFIG_VBDEV_COMPRESS`), which the recipe of `native/install.sh` does
not ask for, so an install of that configuration is refused. A library
named by `-l` alone still links, one that stands in the library directory
among them. An archive that the metadata names more than once by its path
is still staged once; `rustc` refuses its repeated link line, as it did
before. Under a sanitizer, metadata that names `libasan.a` by its path or in
the whole-archive scope made a plan before and now fails the build; the bare
`-lasan` of a sanitized install is left out of the plan as before. A
bindings-only build makes no plan and refuses nothing here.

The build script's own lookup for such a library, which withheld the
digest, is gone from `bare_copy` of `crates/spdk-sys/build.rs`: no plan
reaches it.

The entry of 2026-12-15 in [Decisions](../DECISIONS.md) that opens "The
`spdk-sys` build script links copies of the install's archives" stands as
it is. Its sentence that no link line names a plan's archive by its
installed name now holds for such metadata too.

Limit: the refusal compares names. A library taken by a bare name alone
that stands outside the library directory is left to the link's search.
