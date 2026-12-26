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
