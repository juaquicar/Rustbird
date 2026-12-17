"""Collect upstream notices from Cargo's locked dependency sources."""
import json
from pathlib import Path
import subprocess

host = next(x.split()[1] for x in subprocess.check_output(
    ['rustc', '-vV'], text=True).splitlines() if x.startswith('host:'))
metadata = json.loads(subprocess.check_output([
    'cargo', 'metadata', '--locked', '--offline', '--format-version', '1',
    '--filter-platform', host
]))
for package in metadata['packages']:
    if not package['source']:
        continue
    root = Path(package['manifest_path']).parent
    files = [p for p in root.iterdir() if p.is_file() and p.name.upper().startswith(
        ('LICENSE', 'COPYRIGHT', 'COPYING', 'NOTICE'))]
    if package['name'] == 'aws-lc-sys':
        files.append(root / 'aws-lc/LICENSE')
    if not files:
        raise RuntimeError(f"No se encuentra la licencia de {package['name']}")
    print(f"\n{package['name']} {package['version']}  ·  {package['license']}")
    print(package.get('repository') or '')
    for path in sorted(files):
        print(f"\n--- {path.relative_to(root)} ---\n")
        print(path.read_text(encoding="utf-8"))
