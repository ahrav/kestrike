#!/usr/bin/env bash
set -euo pipefail
# For a relative `cd` operand whose first component is neither `.` nor `..`, CDPATH can direct Bash to another
# directory, and Bash prints that path before the digest.
unset CDPATH
cd "$(dirname "$0")/.."
sum=$(sha256sum regenerate.sh native/bindings.h native/shim.h native/layout_table.rs native/macro_closure.rs native/pattern.rs | sha256sum)
echo "${sum%% *}"
