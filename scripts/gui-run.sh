#!/usr/bin/env bash
# Allocate a fresh suite directory under a unique run.
gui_run_dir() {
    local suite=$1 root="$PWD/target/gui-runs" run
    [[ $suite =~ ^gui-[a-z0-9-]+-smoke$ || $suite == gui-smoke ]] || return 2
    mkdir -p "$root"
    if [[ -n ${GUI_RUN_ID:-} ]]; then
        [[ $GUI_RUN_ID =~ ^run\.[a-zA-Z0-9]+$ && -d $root/$GUI_RUN_ID && ! -L $root/$GUI_RUN_ID ]] || return 2
        run="$root/$GUI_RUN_ID"
    else
        run=$(mktemp -d "$root/run.XXXXXXXXXX") || return
    fi
    mkdir "$run/$suite" || return
    printf 'GUI 日誌：%s\n' "$run/$suite" >&2
    printf '%s\n' "$run/$suite"
}

# Build the test window before any startup timeout begins, and print its path.
gui_build_app() {
    cargo test --bin subtitle-crew --locked --offline --no-run --message-format=json 2>> "$1" | tee -a "$1" | python3 -c '
import json, sys
for line in sys.stdin:
    result = json.loads(line)
    if result["reason"] == "compiler-artifact" and result.get("executable"):
        if result["target"]["name"] == "subtitle-crew" and result["profile"]["test"]:
            print(result["executable"])
'
}

# The desktop portal leaves FUSE mounts behind. Deleting through one is unsafe.
gui_remove_tmp() {
    local dir=$1 mount attempt
    [[ $dir == /*/tmp.* && ! -L $dir ]] || { printf '不是測試暫存目錄，未清除：%s\n' "$dir" >&2; return 1; }
    gui_mounts() { awk -v dir="$dir/" 'index($5, dir) == 1 {print $5}' /proc/self/mountinfo; }
    for attempt in {1..25}; do
        while read -r mount; do fusermount3 -uz -- "$mount" 2>/dev/null || true; done < <(gui_mounts)
        [[ -n $(gui_mounts) ]] || rm -rf --one-file-system -- "$dir" 2>/dev/null || true
        [[ -e $dir ]] || return 0
        sleep .2 # wait: 桌面服務結束後才會放開掛載
    done
    printf '測試暫存目錄未能清除：%s\n' "$dir" >&2
    return 1
}
