#!/bin/bash
set -euo pipefail
here=$(dirname "$0")
bin=${1:?directory holding latency-base and latency-after}
fixture=${2:?absolute path to reference-recording.cap}
out=${3:?new absolute directory for measurements}
count=${4:-9}
export DYLD_LIBRARY_PATH="${FFMPEG_DIR:?}/lib${DYLD_LIBRARY_PATH:+:$DYLD_LIBRARY_PATH}"
mkdir "$out"
shasum -a 256 "$bin/latency-base" "$bin/latency-after" | tee "$out/binaries.txt"
test "$(cut -d ' ' -f1 "$out/binaries.txt" | sort -u | wc -l)" -eq 2
for i in $(seq 1 "$count"); do
    versions='base after'
    if (( i % 2 == 0 )); then versions='after base'; fi
    for mode in open destinations; do
        unset PREVIEW_CONTROLS PREVIEW_SCENES PREVIEW_DESTINATIONS
        if [[ $mode == destinations ]]; then export PREVIEW_DESTINATIONS=1; fi
        for v in $versions; do
            id=$(printf '%02d-%s-%s' "$i" "$v" "$mode")
            tmp=$(mktemp -d "$out/.run.XXXXXX")
            cp -R "$fixture" "$tmp/test.cap"
            mkdir "$tmp/profile"
            echo "$id"
            PREVIEW_PROBE="$tmp/test.cap" CAP_GPUI_APP_DATA_DIR="$tmp/profile" CAP_GPUI_MUTE_AUDIO=1 \
                timeout 100 "$bin/latency-$v" >"$out/$id.jsonl" 2>"$out/$id.log" || { tail -30 "$out/$id.log"; exit 1; }
            rm -rf "$tmp"
        done
    done
done
python3 "$here/compare.py" "$out" | tee "$out/summary.tsv"
