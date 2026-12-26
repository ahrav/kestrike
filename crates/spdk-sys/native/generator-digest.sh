#!/usr/bin/env bash
set -euo pipefail
# For a relative `cd` operand whose first component is neither `.` nor `..`, CDPATH can direct Bash to another
# directory, and Bash prints that path before the digest.
unset CDPATH
# Bash forms a logical `cd` from the path of its working directory as it read it at its start, the text PWD shows,
# and that path names another checkout once the started one was renamed. A physical `cd` hands the relative
# operand to the kernel, which resolves it from the directory the process stands in, so a script started by a
# relative path hashes the files of the checkout it was started in.
cd -P -- "$(dirname -- "$0")/.."
sum=$(sha256sum regenerate.sh native/bindings.h native/shim.h native/layout_table.rs native/macro_closure.rs native/pattern.rs | sha256sum)
echo "${sum%% *}"
