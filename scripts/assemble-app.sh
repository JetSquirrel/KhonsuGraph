#!/bin/bash
# Lay out KhonsuGraph.app: the window that `nsh package` builds, with the `khonsu` command and the
# built-in plugins added to it.
#
# Usage: scripts/assemble-app.sh <dir with the release khonsu and plugins> <out.app> [version] [arch]
#
# Contents/MacOS: the window's runner (named by nsh) and `khonsu`, the command line.
# Contents/Resources/plugins/<id>/: khonsu-plugin-<id> for each built-in plugin, with its manifest so
# its declared permissions travel with it. Not under MacOS: codesign takes every file there for code
# and refuses the manifest. `khonsu` and the window find built-in plugins there from either executable.
#
# Unsigned: scripts/package-macos.sh signs it.
set -euo pipefail

BIN="$1"
APP="$2"
VERSION="${3:-}"
ARCH="${4:-arm64}"
PLUGINS="csv"

OUT="$(mktemp -d)"
trap 'rm -rf "$OUT"' EXIT
args=(package --target macos --arch "$ARCH" -o "$OUT")
if [ -n "$VERSION" ]; then
  # The build number is one whole number that must grow with every release: 1.2.3 is 10203.
  IFS=. read -r major minor patch <<< "${VERSION%%[-+]*}"
  args+=(--app-version "$VERSION" --build "$((10#$major * 10000 + 10#${minor:-0} * 100 + 10#${patch:-0}))")
fi
(cd app && nsh "${args[@]}")
BUILT=$(find "$OUT" -maxdepth 2 -name '*.app' -type d | head -1)
[ -n "$BUILT" ] || { echo "assemble-app: nsh package made no .app in $OUT" >&2; exit 1; }

rm -rf "$APP"
cp -R "$BUILT" "$APP"

cp "$BIN/khonsu" "$APP/Contents/MacOS/khonsu"
chmod +x "$APP/Contents/MacOS/khonsu"
for id in $PLUGINS; do
  mkdir -p "$APP/Contents/Resources/plugins/$id"
  cp "$BIN/khonsu-plugin-$id" "$APP/Contents/Resources/plugins/$id/"
  chmod +x "$APP/Contents/Resources/plugins/$id/khonsu-plugin-$id"
  cp "plugins/$id/khonsu-plugin.json" "$APP/Contents/Resources/plugins/$id/"
  # Investigation templates a plugin ships: files that are read, never run.
  if [ -d "plugins/$id/templates" ]; then
    cp -R "plugins/$id/templates" "$APP/Contents/Resources/plugins/$id/"
  fi
done
