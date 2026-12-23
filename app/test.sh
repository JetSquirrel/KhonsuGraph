#!/bin/sh
# Runs the window's tests (`*.test.tsx`) headless, away from your own settings and graphs.
#
#   ./test.sh                  every test
#   ./test.sh --filter home    as `nsh test` takes them
#
# Each run gets an empty settings directory (KHONSU_CONFIG_DIR) and a small graph of its own, made by
# `ext/khonsugraph-native/examples/test_graph.rs`: three people, two companies, WORKS_AT and KNOWS. The
# settings name it as the graph last opened, so the window starts with it open. Its path is in
# KHONSU_TEST_GRAPH.
set -eu
cd "$(dirname "$0")"
# The real path: on macOS mktemp gives /var/…, which is /private/var/…, and the window records the latter.
work=$(cd "$(mktemp -d)" && pwd -P)
# On Windows (Git Bash) that is /tmp/…, which only Git Bash's own programs know, and the settings below are
# read by the window: C:/… is a path to both.
if command -v cygpath > /dev/null; then work=$(cygpath -m "$work"); fi
trap 'rm -rf "$work"' EXIT
export KHONSU_CONFIG_DIR="$work/config"
export KHONSU_TEST_GRAPH="$work/people"
mkdir -p "$KHONSU_CONFIG_DIR"
# Secrets go in a file of this run, not in your keychain (khonsu-core's secrets.rs).
export KHONSU_TEST_SECRETS="$work/secrets.json"
cargo run --quiet -p khonsugraph-native --example test_graph -- "$KHONSU_TEST_GRAPH"
printf '{"recent":["%s"],"last_opened":"%s","values":{"language":"en","update_check":"off"}}\n' "$KHONSU_TEST_GRAPH" "$KHONSU_TEST_GRAPH" > "$KHONSU_CONFIG_DIR/settings.json"
# What the graph's labels mean, for the tests of concepts: a company is an Organization, working at one is
# being a member of it. A person is left unmapped, as most labels of a new graph are.
mkdir -p "$KHONSU_CONFIG_DIR/ontology"
printf '%s\n' '{"format": "khonsu-mapping", "version": 1, "id": "people-test", "revision": "1", "labels": [{"label": "Company", "concept": "Organization"}], "relationship_types": [{"type": "WORKS_AT", "relationship": "member_of"}]}' > "$KHONSU_CONFIG_DIR/ontology/people.mapping.json"
# The source tests sync CSV files with the built-in CSV plugin. A plugin runs in its own folder, so the sample
# tables beside it are `csv/assets.csv` and `csv/links.csv` to a source's form.
cargo build --quiet -p khonsu-plugin-csv
export KHONSU_PLUGIN_PATH="$work/builtin"
mkdir -p "$KHONSU_PLUGIN_PATH"
cp "${CARGO_TARGET_DIR:-../target}/debug/khonsu-plugin-csv" "$KHONSU_PLUGIN_PATH/"
cp -R ../examples/csv "$KHONSU_PLUGIN_PATH/csv"
# One file at a time: every test opens the same graph, and HawDB leases a graph to one process.
nsh ${NSH_TEST_FLAGS:-} test --jobs 1 "$@"
