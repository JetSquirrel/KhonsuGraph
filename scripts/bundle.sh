#!/bin/bash
# Build KhonsuGraph.app, unsigned, for trying a build locally on a Mac.
# scripts/package-macos.sh makes the signed, notarized dmg that ships.
#
# The bundle holds the window, the `khonsu` command beside it, and the built-in plugins in
# Contents/Resources, where both find them. Needs nsh (https://nsh.dev/docs/installation).
set -euo pipefail

cd "$(dirname "$0")/.."

cargo build --release --locked -p khonsu-cli -p khonsu-plugin-csv

APP="target/release/KhonsuGraph.app"
scripts/assemble-app.sh target/release "$APP"
echo "Built $APP"
