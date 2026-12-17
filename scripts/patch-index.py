#!/usr/bin/env python3
"""Track the selected Betterbird series by revision and manifest line.
No upstream patches are imported, executed or distributed by this script.
"""
from collections import Counter
import csv
import hashlib
from pathlib import Path
import sys
import urllib.request

rev = "cc4386c89dc4740c535e52e221e044ca31af5fc7"
manifest = f"Betterbird/thunderbird-patches/{rev}/153/series"
expected = "e98aeea9dc6a5780578617347e1247bb365b74f8244b2742cabdd1ca92a262df"
if len(sys.argv) > 1:
    data = Path(sys.argv[1]).read_bytes()
else:
    with urllib.request.urlopen(f"https://raw.githubusercontent.com/{manifest}", timeout=15) as f:
        data = f.read(1024 * 1024)
if hashlib.sha256(data).hexdigest() != expected:
    sys.exit("El listado ha cambiado. Revisa la versión y los números de línea.")
# A related Rustbird test is a starting point for a manual comparison.
# It does not imply the complete behaviour of the patch has been replicated.
checks = {
    232: "src/folders.rs#startup_folder_ignores_invalid_or_ephemeral_keys",
    252: "tests/mailbox.rs#tags_filter_combine_and_rollback_on_error",
    270: "tests/mailbox.rs#preview_reads_indexed_body_and_attachment_metadata",
    273: "tests/desktop.cpp#testReading",
    291: "tests/mailbox.rs#threads_cross_folders_handle_missing_parents_and_cycles",
    293: "src/folders.rs#parent_counts_and_mark_read_use_literal_folder_paths",
    300: "src/folders.rs#parent_counts_and_mark_read_use_literal_folder_paths",
    394: "tests/desktop.cpp#testReading",
}
rows = []
for number, line in enumerate(data.decode().splitlines(), 1):
    entry = line.partition("#")[0].strip()
    if not entry:
        continue
    category = entry.split("/", 1)[0]
    url = f"https://github.com/Betterbird/thunderbird-patches/blob/{rev}/153/series#L{number}"
    related = checks.get(number, "")
    if related:
        file, symbol = related.split("#")
        if symbol not in (Path(__file__).resolve().parents[1] / file).read_text():
            sys.exit(f"Falta la prueba {related}")
    rows.append((number, category, url, related, "Sin verificar"))
if not set(checks).issubset({r[0] for r in rows}):
    sys.exit("Faltan entradas en la serie")
print(len(rows), dict(Counter(r[1] for r in rows)), file=sys.stderr)
writer = csv.writer(sys.stdout, delimiter="\t", lineterminator="\n")
writer.writerow(("Línea", "Área", "Referencia", "Prueba relacionada", "Equivalencia completa"))
writer.writerows(rows)
