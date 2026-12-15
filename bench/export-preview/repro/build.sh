#!/bin/bash
set -euo pipefail
here=$(dirname "$0")
out=${1:?new directory for baseline and changed builds}
base=6dda0f6e37ef664094d0d79c7ed156a3d9dabd85
src=apps/desktop-gpui/src/editor_export.rs
example=examples/preview-latency
test "$(git rev-parse --show-prefix)" = 'apps/desktop-gpui/'
git diff --quiet "$base" -- src ':!src/editor_export.rs'
mkdir "$out"
git diff -U1 "$base" -- src/editor_export.rs >"$out/product.patch"
test -s "$out/product.patch"
mkdir "$example"
links=()
cleanup() {
    rm -rf "$example"
    for link in "${links[@]-}"; do if test -L "$link"; then unlink "$link"; fi; done
}
trap cleanup EXIT
for item in assets Info.plist locales packaging tauri.conf.json licenses tests; do
    test ! -e "examples/$item"
    ln -s "$PWD/$item" "examples/$item"
    links+=("examples/$item")
done
for item in web media-server; do
    test ! -e "$item"
    ln -s "$PWD/../$item" "$item"
    links+=("$item")
done
cp -R src/. "$example/"
git show "$base:$src" > "$example/editor_export.rs"
cp "$here/preview_probe.rs" "$example/"
patch -d "$example" -p1 < "$here/instrument.patch"
for v in base after; do
    if [[ $v == after ]]; then
        patch -d "$example" -p4 < "$out/product.patch"
    fi
    cargo +1.95.0 build --locked -j 1 -p cap-desktop-gpui --features gpui_platform/test-support --example preview-latency
    cp target/debug/examples/preview-latency "$out/latency-$v"
done
