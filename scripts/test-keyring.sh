#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
test_binary(){
    cargo test --locked "$@" --no-run --message-format=json |
        python3 -c 'import json,sys; print([m["executable"] for m in map(json.loads,sys.stdin) if m.get("executable") and m["profile"]["test"]][0])'
}
cargo build --locked --bin rustbird
bin=$(test_binary --test keyring)
session=$(test_binary --bin rustbird)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
mkdir -m 700 "$tmp/runtime"
env -i HOME="$tmp" TMPDIR="$tmp" PATH=/usr/bin:/bin LANG=C.UTF-8 XDG_RUNTIME_DIR="$tmp/runtime" \
    XDG_CONFIG_HOME="$tmp/config" XDG_DATA_HOME="$tmp/data" RUSTBIRD_TEST_VAULT=isolated \
    timeout 65 dbus-run-session -- bash -ec '
    printf "%s" "test-unlock-only" | gnome-keyring-daemon --unlock --components=secrets > /dev/null
    gnome-keyring-daemon --start --components=secrets > /dev/null
    "$1" --ignored --exact isolated_secret_service
    "$2" --ignored --exact desktop::session::tests::persisted_session_is_scoped_and_rotates
    python3 scripts/test-idle.py "$2" "$3"
    python3 scripts/test-dav.py "$2"
    if test -n "$4"; then PYTHONPATH="$4" python3 scripts/test-radicale.py "$2"; fi
' _ "$bin" "$session" "${CARGO_TARGET_DIR:-target}/debug/rustbird" "${RUSTBIRD_RADICALE_PATH:-}"
