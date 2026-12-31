#!/usr/bin/env bash
set -euo pipefail
fixture=$(mktemp -d)
trap 'rm -rf "$fixture"' EXIT
mkdir "$fixture/scripts"
cp "$(dirname "$0")/"{gui-assertions.sh,gui-probe.sh,gui-diagnostics.sh} "$fixture/scripts/"
cd "$fixture"
run=run.Fixture401
log="target/gui-runs/$run/gui-smoke/asr"
mkdir -p "$log"
printf 'SMOKE_ASR_PICKER 2\nprivate clue: sample-not-for-upload\n' > "$log/app.log"
printf 'SMOKE_ASR_PICKER sample-not-for-upload\n' > "$log/request.log"
cat > scripts/gui-fixture.sh <<'SH'
#!/usr/bin/env bash
set -euo pipefail
source scripts/gui-probe.sh
source scripts/gui-assertions.sh
log=$1
app=$$
if [[ -n ${DISPLAY:-} ]]; then
    window=$(xwininfo -root | awk '/Window id:/ {print $4}')
fi
gui_probe_start "$log" "$log/app.log" "${0##*/}"
trap 'gui_probe_exit "$?"' EXIT
gui_probe_wait SMOKE_ASR_PICKER 1 "$SECONDS"
gui_probe_capture audio-tracks
gui_probe_wait SMOKE_ASR_SELECTED 1 "$SECONDS"
SH
printf '%s\n' 'private clue: sample-not-for-upload' '等待事件失敗：SMOKE_ASR_SELECTED（0/1）' \
    'AssertionError: 980x660 第 1 次本機模型按鈕未顯示成功提示' > "$log/journey-session.log"
touch "$log/model-buttons-failed-980x660.png" "$log/model-local-980x660-1.png" "$log/model-buttons-failed-sample.png"
status=0
if command -v xvfb-run >/dev/null && command -v xwininfo >/dev/null && command -v ffmpeg >/dev/null; then
    # xvfb-run exits 5 when its own cleanup fails, so record the fixture's status directly.
    xvfb-run -a -s '-screen 0 640x480x24' bash -c 'bash scripts/gui-fixture.sh "$1"; echo "$?" > fixture-status' _ "$log" || true
    status=$(cat fixture-status)
    [[ -s $log/failure.png ]]
else
    env -u DISPLAY bash scripts/gui-fixture.sh "$log" || status=$?
    printf '%s\n' 'SKIP: 診斷截圖自測缺少 Xvfb、xwininfo 或 FFmpeg'
fi
[[ $status == 1 ]]
printf 'phase=gui-smoke elapsed=8s status=1\nprivate clue: sample-not-for-upload\n' > "target/gui-runs/$run/phases.txt"
scripts/gui-diagnostics.sh "$run"
grep -qx 'phase=gui-smoke elapsed=8s status=1' "target/gui-diagnostics/$run/phases.txt"
if grep -R -q 'sample-not-for-upload' "target/gui-diagnostics/$run"; then exit 1; fi
report="target/gui-diagnostics/$run/gui-smoke/asr"
grep -qE '^event=SMOKE_ASR_SELECTED expected=1 observed=0 elapsed=[0-9]+s status=1$' "$report/trace.txt"
grep -qE '^script=gui-fixture.sh line=[1-9][0-9]* elapsed=[0-9]+s status=1$' "$report/trace.txt"
grep -qx 'SMOKE_ASR_PICKER' "$report/observed.txt"
grep -qx '等待事件失敗：SMOKE_ASR_SELECTED（0/1）' "$report/reasons.txt"
grep -qx 'AssertionError: 980x660 第 1 次本機模型按鈕未顯示成功提示' "$report/reasons.txt"
[[ -e $report/model-buttons-failed-980x660.png ]]
[[ ! -e $report/model-local-980x660-1.png && ! -e $report/model-buttons-failed-sample.png && ! -e $report/journey-session.log ]]
[[ ! -e $report/request.log && ! -e $report/app.log ]]
if [[ -f $log/failure.png ]]; then cmp "$log/failure.png" "$report/failure.png"; fi

source scripts/gui-probe.sh
source scripts/gui-assertions.sh
crash() {
    log="target/gui-runs/$run/gui-smoke/$1"
    mkdir "$log"
    (
        printf '%s\n' "${@:2}" > "$log/app.log"
        (exit 101) & app=$!
        gui_probe_start "$log" "$log/app.log" gui-fixture.sh
        while kill -0 "$app" 2>/dev/null; do :; done
        gui_probe_exit 1
    )
}
panic="thread 'gui_tests::gui_smoke' (42) panicked at src/main.rs:12:34:"
crash startup 'no Vulkan device' "$panic" 'window failed'
crash running 'SMOKE_FILE_LOADED' 'private clue: sample-not-for-upload' "$panic" 'index out of bounds'
rm -r "target/gui-diagnostics/$run"
scripts/gui-diagnostics.sh "$run"
report="target/gui-diagnostics/$run/gui-smoke"
grep -qx 'app_exit=101' "$report/startup/trace.txt"
grep -qx 'no Vulkan device' "$report/startup/crash.txt"
diff -u - "$report/running/crash.txt" <<CRASH
$panic
index out of bounds
CRASH

ln -s "$run" target/gui-runs/run.Alias
if scripts/gui-diagnostics.sh run.Alias || scripts/gui-diagnostics.sh ../../outside; then exit 1; fi
