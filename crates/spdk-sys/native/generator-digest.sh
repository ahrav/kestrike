#!/usr/bin/env bash
set -euo pipefail
# Under a CDPATH a relative `cd` searches its entries first and prints the directory it enters. The `cd` below
# enters this script's crate and prints nothing, so the digest is the one line the script prints.
unset CDPATH
cd "$(dirname "$0")/.."
sum=$(sha256sum regenerate.sh native/bindings.h native/shim.h native/layout_table.rs native/macro_closure.rs native/pattern.rs | sha256sum)
echo "${sum%% *}"
