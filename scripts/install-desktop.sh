#!/usr/bin/env bash
set -euo pipefail

root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)
start="$root/start.sh"
[[ $start != *$'\n'* && $start != *$'\r'* ]] || { printf 'Project path contains a newline\n' >&2; exit 1; }

# Desktop entries decode backslashes before parsing the quoted Exec argument.
escaped=
for ((i = 0; i < ${#start}; i++)); do
    char=${start:i:1}
    case $char in
        '\') escaped+='\\\\' ;;
        '"') escaped+='\\"' ;;
        '$') escaped+='\\$' ;;
        '`') escaped+='\\`' ;;
        '%') escaped+='%%' ;;
        *) escaped+=$char ;;
    esac
done

data=${XDG_DATA_HOME:-"$HOME/.local/share"}
applications="$data/applications"
icons="$data/icons/hicolor/512x512/apps"
mkdir -p -- "$applications" "$icons"
install -m 644 -- "$root/assets/logo.png" "$icons/subtitle-crew.png"
printf '[Desktop Entry]\nType=Application\nName=字幕小隊\nExec=/usr/bin/env "%s" %%f\nIcon=subtitle-crew\nStartupWMClass=subtitle-crew\nTerminal=false\nCategories=AudioVideo;\n' "$escaped" > "$applications/subtitle-crew.desktop"
if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "$applications"
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -q -t -f "$data/icons/hicolor"
fi
