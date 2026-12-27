#!/usr/bin/env bash
set -euo pipefail
root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
if [[ -x $root/asr/bin/python3 ]]; then
    export PATH="$root/asr/bin:$PATH"
fi
exec "$root/target/release/subtitle-crew" "$@"
