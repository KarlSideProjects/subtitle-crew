#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH"
export LIBRARY_PATH="$PWD/target/native${LIBRARY_PATH:+:$LIBRARY_PATH}"
tag=${1:-}
[[ $tag =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ && $tag == "v$(awk -F'"' '/^version = / {print $2;exit}' Cargo.toml)" ]] || {
    echo '版號與 Cargo.toml 不符' >&2; exit 2
}
shift
sha=$(git rev-parse HEAD)
check_source() {
    git diff --quiet HEAD --
    [[ $(git rev-parse HEAD) == "$sha" && $(git ls-remote origin refs/heads/main | awk '{print $1}') == "$sha" ]] ||
        { echo '本機或遠端 main 已變動，停止發佈' >&2; exit 1; }
    local existing
    existing=$(git ls-remote origin "refs/tags/$tag")
    [[ -z $existing ]] || { echo '標籤已存在' >&2; exit 1; }
}
check_source
mkdir -p target
exec 9>target/release.lock
flock -n 9 || exit 1
ulimit -c 0
if [[ $(git config --local --bool --get subtitlecrew.graphify) == true ]]; then
    python3 -I -B scripts/graphify_sync.py --force
fi
./scripts/test-check.sh
./scripts/check.sh
./scripts/gpu-matrix.sh "$@" --report target/GPU-matrix.md
export CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS="--remap-path-prefix=$HOME=/build"
linux_flags=()
if [[ -n ${LINUX_LIB_DIR:-} ]]; then linux_flags=(-L "native=$LINUX_LIB_DIR"); fi
cargo rustc --locked --offline --release --bin subtitle-crew -- "${linux_flags[@]}"
./scripts/linux/build.sh
./scripts/linux/verify.sh
export CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS="--remap-path-prefix=$HOME=/build"
cargo xwin build --locked --offline --release --target x86_64-pc-windows-msvc --bin subtitle-crew
pwsh -NoProfile -File scripts/windows/Build.ps1 -CrossBuilt
files=(SubtitleCrew-Windows-x64.zip{,.sha256} SubtitleCrew-Linux-x64.tar.gz{,.sha256} SubtitleCrew-Linux-x64.deb{,.sha256} GPU-matrix.md)
(cd target && sha256sum --strict -c SubtitleCrew-{Windows-x64.zip,Linux-x64.tar.gz,Linux-x64.deb}.sha256)
check_source
draft=$(gh release view "$tag" --json isDraft,targetCommitish 2>/dev/null || true)
if [[ -n $draft ]]; then
    jq -e --arg sha "$sha" '.isDraft and .targetCommitish==$sha' <<<"$draft" >/dev/null
    gh release upload "$tag" "${files[@]/#/target/}" --clobber
else
    gh release create "$tag" --target "$sha" --draft --title "字幕小隊 $tag｜Windows 與 Linux x64" \
        --notes-file docs/release.md "${files[@]/#/target/}"
fi
check_run() {
    [[ $1 =~ ^[0-9]+$ ]]
    # 剛觸發的工作要過幾秒才查得到。
    for _ in {1..10}; do
        gh run view "$1" --json status >/dev/null 2>&1 && break
        sleep 3
    done
    gh run watch "$1" --exit-status --interval 30
    gh run view "$1" --json headSha,conclusion,jobs | jq -e --arg sha "$sha" --argjson n "$2" \
        '.headSha==$sha and .conclusion=="success" and (.jobs|length)>=$n and all(.jobs[]; .conclusion=="success")' >/dev/null
}
core=$(gh run list --workflow headless.yml --branch main --event push --commit "$sha" --limit 1 --json databaseId --jq '.[0].databaseId')
check_run "$core" 1
url=$(gh workflow run windows-installer.yml --ref main -f "tag=$tag")
echo "$url"
check_run "${url##*/}" 2
check_source
verify=$(mktemp -d)
trap 'rm -rf "$verify"' EXIT
gh release download "$tag" --dir "$verify"
for file in "${files[@]}"; do cmp "target/$file" "$verify/$file"; done
gh release view "$tag" --json isDraft,targetCommitish | jq -e --arg sha "$sha" '.isDraft and .targetCommitish==$sha' >/dev/null
gh release edit "$tag" --draft=false --latest
