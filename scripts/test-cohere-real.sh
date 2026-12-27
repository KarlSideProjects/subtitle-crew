#!/usr/bin/env bash
# Opt-in only: uses full Cohere weights with a synthetic, two-track movie.
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH" LIBRARY_PATH="$PWD/target/native:${LIBRARY_PATH:-}"
mkdir -p target
work=$(mktemp -d "$PWD/target/cohere-synthetic.XXXXXXXX")
trap 'rm -r -- "$work"' EXIT
espeak-ng -v en-us -s 145 -w "$work/first.wav" 'There is an orange on the table.'
espeak-ng -v en-us -s 145 -w "$work/second.wav" 'The train leaves at five in the morning. Please bring a bottle of water.'
export COHERE_SYNTHETIC_MOVIE="$work/雙音軌 測試.mkv"
ffmpeg -v error -f lavfi -i color=s=320x240:d=7 -i "$work/first.wav" -itsoffset 1 -i "$work/second.wav" \
    -map 0:v -map 1:a -map 2:a -metadata:s:a:1 language=eng -c:v mpeg4 -c:a pcm_s16le "$COHERE_SYNTHETIC_MOVIE"
unset SUBTRANS_SMOKE_ENDPOINT
cargo test --bin subtitle-crew --locked --offline asr::tests::cohere_synthetic_second_track -- --ignored --exact --nocapture
