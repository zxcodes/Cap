# Export preview benchmark

Opening Export took 234 ms on the baseline and 115 ms with the change. Selecting Clipboard while the
size estimate was still running took 206 ms and 10 ms respectively to draw with stats. The editor
kept the partial estimate and finished refining it instead of starting over.

This directory lives only on the benchmark branch. The production change and its regression tests
are in `apps/desktop-gpui/src/editor_export.rs`.

## Check the recorded results without building Cap

Run from the root of this branch. The comparison checks the 28 raw JSONL files in [paired](paired),
including preview hashes, predicted sizes, quality changes and job counts. It prints the medians and
the number of pairs that improved for each metric.

```sh
python3 bench/export-preview/repro/compare.py bench/export-preview/paired
```

The output should match [summary.tsv](paired/summary.tsv). The [controls](controls) ran separately
and include an untimed screenshot pass. Do not compare their timings.

## Run the native benchmark on macOS

Use an Apple Silicon Mac with a logged-in desktop, Xcode command line tools, Rust 1.95.0 with
rustfmt, Node 24, CMake, Python 3 and GNU `timeout` (Homebrew `coreutils`). Start in a fresh
directory. The first build needs several GB of disk space. The commands below use a temporary
checkout, a sibling `zed-cap` and one Cargo job at a time.

```sh
set -eu
work=$(mktemp -d)
echo "$work"
git clone --depth 4 -b bench/export-preview https://github.com/zxcodes/Cap.git "$work/Cap"
git init -q "$work/fixtures"
git -C "$work/fixtures" fetch --depth 1 https://github.com/CapSoftware/cap-performance-fixtures.git 75c8ed2ed92da26685c3b3590644b54c2460e55e
git -C "$work/fixtures" checkout FETCH_HEAD -- reference-recording.cap
fixture="$work/fixtures/reference-recording.cap"
mv "$fixture/output" "$work/unused-output"

cd "$work/Cap"
git restore --source=125a7d45ed8afcc3c2a821950c4d71975f1af96d -- apps/desktop-gpui/src/editor_export.rs
node scripts/setup.js
bash scripts/prepare-gpui-dependency.sh
export FFMPEG_DIR="$PWD/target/native-deps" CARGO_INCREMENTAL=0
unset CARGO_TARGET_DIR
bench="$PWD/bench/export-preview"
cd apps/desktop-gpui
bash "$bench/repro/build.sh" "$work/build"
bash "$bench/repro/run.sh" "$work/build" "$fixture" "$work/results" 7
```

The `git restore` line selects the
[timed revision](https://github.com/zxcodes/Cap/commit/125a7d45ed8afcc3c2a821950c4d71975f1af96d).
Omit it to measure the
[submitted revision](https://github.com/zxcodes/Cap/commit/5e4ee303d61375945e188a654ce35a8585656307),
which also forces a refresh if Link converts GIF to MP4. The timed cases use MP4 throughout.

The build script copies the editor into a temporary Cargo example, applies the same
[instrumentation](repro/instrument.patch) to both versions and saves distinct binaries. The baseline
uses `6dda0f6e37ef664094d0d79c7ed156a3d9dabd85`. The changed binary uses the working tree's
`editor_export.rs`. The script removes the example and its symlinks when it exits. Keep the checkout
disposable. Delete the temporary directory printed above after saving any results you want to keep.

## What the numbers measure

The run used an Apple M2 with 8 GB on macOS 27.0, the desktop dev profile and Cap's
[two-segment, 30.818 s reference recording](https://github.com/CapSoftware/cap-performance-fixtures/tree/75c8ed2ed92da26685c3b3590644b54c2460e55e/reference-recording.cap).
[Fixture hashes](fixture-files.tsv) exclude the previously exported video. Each workflow ran seven
pairs, alternating which binary went first. Each process used a new profile and recording copy. No
samples were dropped.

The [probe](repro/preview_probe.rs) waits for frame zero in a hidden Metal window. It drives the
editor handlers, decoder, renderer, JPEG decode, size sampler and GPUI draw. The times exclude app
startup, physical input, screen presentation and final encoding.

- `open`: open Export, wait for the final estimate, close and reopen at the same frame, then change
  Maximum to Web and back.
- `destinations`: select Clipboard at the first partial estimate, wait for completion, return to
  File, reselect File, select Link, then return to File.
- `dispatch_ms`, `image_ms` and `draw_ms` start at the handler and end at render dispatch, preview
  application and completion of the first offscreen draw with stats, respectively. A destination
  change can leave the old picture visible even when its stats disappear.
- `settled_ms` ends when the estimate finishes, or at the first draw if it was already complete.
  `renders` and `estimates` count additional jobs started by each selection, not individual frames.

To rerun the controls after the timed pass, stay in the same shell. These exercise rapid changes,
cancellation, formats, 4K, cursor-only mode, fallback failure and recovery. The fixture can produce
FFmpeg DTS warnings and project migration messages on both versions.

```sh
export DYLD_LIBRARY_PATH="$FFMPEG_DIR/lib"
for v in base after; do
    tmp=$(mktemp -d "$work/control.XXXXXX")
    cp -R "$fixture" "$tmp/test.cap"
    mkdir "$tmp/profile"
    PREVIEW_PROBE="$tmp/test.cap" PREVIEW_CONTROLS=1 CAP_GPUI_MUTE_AUDIO=1 \
        CAP_GPUI_APP_DATA_DIR="$tmp/profile" timeout 100 "$work/build/latency-$v" \
        > "$work/$v-controls.jsonl"
done
```
