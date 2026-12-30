#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
box=$(mktemp -d)
trap 'rm -rf "$box"' EXIT
mkdir -p "$box/scripts/linux" "$box/target" "$box/bin"
cp scripts/release.sh "$box/scripts/"
# Ensure a version tag does not trigger another complete run.
grep -Fq "branches: ['**']" .github/workflows/headless.yml
! grep -q 'tags:' .github/workflows/headless.yml || exit 1
cd "$box"
export HOME=$box PATH="$box/bin:$PATH"
echo 'version = "1.2.3"' >Cargo.toml
cat >bin/git <<'MOCK'
#!/bin/bash
case "$1" in
    config) echo true ;;
    rev-parse) echo abc ;;
    ls-remote) if [[ $3 == refs/heads/main ]]; then echo 'abc refs/heads/main'; fi ;;
esac
MOCK
cat >bin/gh <<'MOCK'
#!/bin/bash
echo "$*" >>actions
case "$1 $2" in
    'run list') echo 1 ;;
    'run view') echo '{"headSha":"abc","conclusion":"success","jobs":[{"conclusion":"success"},{"conclusion":"success"}]}' ;;
    'run watch') [[ $CASE != ci && ( $CASE != packages || $3 != 2 ) ]] ;;
    'workflow run') echo https://github.com/test/test/actions/runs/2 ;;
    'release view')
        [[ -f draft ]] || exit 1
        echo '{"isDraft":true,"targetCommitish":"abc"}' ;;
    'release create') touch draft ;;
    'release download') cp target/*.* "${!#}/" ;;
    'release edit') echo yes >published ;;
esac
MOCK
cat >bin/build <<'MOCK'
#!/bin/bash
cd target
for p in SubtitleCrew-Linux-x64.tar.gz SubtitleCrew-Linux-x64.deb SubtitleCrew-Windows-x64.zip; do
    echo binary >"$p"
    sha256sum "$p" >"$p.sha256"
done
if [[ $CASE == hash ]]; then echo broken >>SubtitleCrew-Windows-x64.zip; fi
if [[ $CASE == debhash ]]; then echo broken >>SubtitleCrew-Linux-x64.deb; fi
MOCK
chmod +x bin/*
ln -s build bin/pwsh
ln -s ../../bin/build scripts/linux/build.sh
for p in bin/cargo scripts/check.sh scripts/test-check.sh scripts/linux/verify.sh; do ln -s /bin/true "$p"; done
echo 'echo report >target/GPU-matrix.md' >scripts/gpu-matrix.sh
chmod +x scripts/gpu-matrix.sh
cat >scripts/graphify_sync.py <<'MOCK'
import os, sys
assert sys.argv[1:] == ["--force"]
sys.exit(1 if os.environ["CASE"] == "graphify" else 0)
MOCK
for CASE in version graphify hash debhash ci packages success; do
    export CASE
    rm -f published draft actions
    version=v1.2.3
    if [[ $CASE == version ]]; then version=v1.2.4; fi
    if ./scripts/release.sh "$version" >log 2>&1; then
        [[ $CASE == success && -f published ]] || exit 1
    else
        [[ $CASE != success && ! -f published ]] || { cat log; exit 1; }
    fi
    if [[ $CASE == packages ]]; then grep -q 'run watch 2' actions; fi
done
echo '發佈攔截測試通過'
