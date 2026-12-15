#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
sum=$(sha256sum regenerate.sh native/bindings.h native/shim.h native/layout_table.rs native/macro_closure.rs native/pattern.rs | sha256sum)
echo "${sum%% *}"
