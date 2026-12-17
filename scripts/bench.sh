#!/bin/bash
# Keep all input, SQLite writes and screen captures in a disposable profile.
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build --release --locked
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
export XDG_DATA_HOME="$tmp" XDG_CONFIG_HOME="$tmp" QT_QPA_PLATFORM=offscreen
python3 - "$tmp/input.mbox" <<'PY'
import sys
with open(sys.argv[1], 'w', encoding='utf-8') as f:
    for i in range(10000):
        f.write('From - Wed Dec 16 11:00:00 2026\n')
        f.write(f'From: Ana <ana{i%80}@example.org>\nTo: info@example.org\n')
        f.write(f'Subject: Reunión lote{i:05d}\nMessage-ID: <{i}@example.org>\n')
        f.write('Date: Wed, 16 Dec 2026 11:00:00 +0100\nContent-Type: text/plain; charset=UTF-8\n\n')
        f.write('Una prueba local de correo para la reunión del viernes. ' * 14 + '\n')
PY
bench(){
    local label=$1
    shift
    /usr/bin/time -f "$label · %e s · %M KiB RSS máximo" target/release/rustbird "$@"
}
stat --printf='Ejecutable · %s bytes\n' target/release/rustbird
stat --printf='mbox · %s bytes\n' "$tmp/input.mbox"
bench Importación --import "$tmp/input.mbox"
bench Búsqueda --search "asunto:reunion lote09999" | grep lote09999
bench Ventana --snapshot "$tmp/inbox.png"
stat --printf='SQLite · %s bytes\n' "$tmp/rustbird/mail.sqlite3"
