#!/bin/sh
# Build the native Linux package with a locked dependency graph.
set -eu
test "$(uname -s)" = Linux || { echo "Run this script on Linux." >&2; exit 1; }
cd "$(dirname "$0")/.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

cargo build --locked --release -p api-man --bin api-man \
    --message-format=json-render-diagnostics >"$work/build.jsonl"
binary=$(python3 - "$work/build.jsonl" <<'PY'
import json, sys
with open(sys.argv[1]) as messages:
    paths = [m["executable"] for m in map(json.loads, messages)
             if m["reason"] == "compiler-artifact" and m["target"]["name"] == "api-man"
             and "bin" in m["target"]["kind"] and m.get("executable")]
if len(paths) != 1:
    raise SystemExit("Expected one api-man executable from Cargo")
print(paths[0])
PY
)
test -x "$binary"
out=$(dirname "$binary")
version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)
arch=$(rustc -vV | sed -n 's/^host: \([^-]*\).*/\1/p')
name=api-man-$version-$arch-linux
mkdir -p "$work/$name/licenses"
install -m 755 "$binary" "$work/$name/api-man"
install -m 644 README.md "$work/$name/"
install -m 644 crates/app/assets/fonts/*.txt "$work/$name/licenses/"
tar --sort=name --owner=0 --group=0 --numeric-owner --mtime="@${SOURCE_DATE_EPOCH:-0}" \
    -C "$work" -czf "$out/$name.tar.gz" "$name"
cd "$out"
sha256sum "$name.tar.gz" >"$name.tar.gz.sha256"
sha256sum --check "$name.tar.gz.sha256"
printf 'Package written to %s/%s.tar.gz\n' "$out" "$name"
