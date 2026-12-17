#!/bin/bash
# Upgrade only a synthetic profile, never a user's desktop data.
set -euo pipefail
cd "$(dirname "$0")/.."
old=${1:-dist/rustbird_0.1.0_amd64.deb}
new=${2:-target/release/rustbird}
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
export XDG_DATA_HOME="$tmp/data" XDG_CONFIG_HOME="$tmp/config" QT_QPA_PLATFORM=offscreen
dpkg-deb -x "$old" "$tmp/old"
"$tmp/old/usr/bin/rustbird" --import samples/demo.mbox
cp "$XDG_DATA_HOME/rustbird/mail.sqlite3" "$tmp/before"
"$new" --snapshot "$tmp/after.png"
"$new" --import samples/demo.mbox
"$new" --search 'de:clara con:adjunto' | grep -q 'costa norte'
"$new" --show 1 | grep -q 'Clara'
python3 - "$tmp" <<'PY'
from pathlib import Path
import sqlite3, sys
tmp=Path(sys.argv[1])
before = sqlite3.connect(tmp/'before')
after = sqlite3.connect(tmp/'data/rustbird/mail.sqlite3')
backups = list((tmp/'data/rustbird').glob('mail.pre-v3-*.sqlite3'))
source_version=before.execute('PRAGMA user_version').fetchone()[0]
assert source_version in (2,3)
if source_version==2:
    assert len(backups)==1 and backups[0].stat().st_mode & 0o777==0o600
    backup=sqlite3.connect(backups[0])
    assert backup.execute('PRAGMA integrity_check').fetchall()==[('ok',)]
    assert backup.execute('PRAGMA user_version').fetchone()==(2,)
else:
    assert not backups
    backup=None
assert after.execute('PRAGMA user_version').fetchone()==(3,)
assert after.execute('PRAGMA integrity_check').fetchall()==[('ok',)]
assert not after.execute('PRAGMA foreign_key_check').fetchall()
for table in ['mail','source','attachments','settings','search']:
    cols=','.join(row[1] for row in before.execute('PRAGMA table_info('+table+')'))
    q='SELECT '+cols+' FROM '+table+' ORDER BY rowid'
    original=before.execute(q).fetchall()
    assert original==after.execute(q).fetchall(), table
    if backup is not None:
        assert original==backup.execute(q).fetchall(), table
assert after.execute("SELECT COUNT(*) FROM links").fetchone()==(7,)
assert after.execute("SELECT COUNT(*) FROM links WHERE message='ruta@example.org'").fetchone()==(1,)
assert (tmp/'after.png').read_bytes().startswith(b'\x89PNG')
print('Actualización verificada con 7 mensajes, adjuntos, índice y marcas originales')
PY
