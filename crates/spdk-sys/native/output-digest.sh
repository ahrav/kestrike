#!/usr/bin/env bash
# Usage: output-digest.sh <output directory>
set -euo pipefail
# For a relative `cd` operand whose first component is neither `.` nor `..`, CDPATH can direct Bash to another
# directory, and Bash prints that path before the digest.
unset CDPATH
cd "$1"
sum=$(sha256sum bindings.rs layout.inc layout_table.rs | sha256sum)
echo "${sum:0:16}"
