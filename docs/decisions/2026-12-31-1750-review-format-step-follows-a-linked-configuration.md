# 2026-12-31. One gap of the hosted review's format step stays open

rustfmt follows a link at `rustfmt.toml` or `.rustfmt.toml`, and the
format step of the hosted review does not close this. By reading, with no
case run; the step has no secret in its environment. The repair is a line
of the review's workflow, `--config-path` with a regular file from the
merge base, and a change of that file waits for its code owner's review.
The entry of 2026-12-20 on the review's diff step names the option
`skip_children` and stands as it is.
