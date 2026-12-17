#!/usr/bin/env python3
"""Install the locally built package under XDG_DATA_HOME, without sudo."""
from pathlib import Path
import hashlib
import os
import shutil
import subprocess
import tempfile
import tomllib

repo = Path(__file__).resolve().parents[1]
version = tomllib.loads((repo / "Cargo.toml").read_text())["package"]["version"]
arch = subprocess.check_output(["dpkg", "--print-architecture"], text=True).strip()
package = repo / "dist" / f"rustbird_{version}_{arch}.deb"
data = Path(os.environ.get("XDG_DATA_HOME") or Path.home() / ".local/share")
if not data.is_absolute() or any(c in str(data) for c in '"$%`\\\n\r'):
    raise SystemExit("Ruta de aplicaciones incompatible con el lanzador")
root = data / "rustbird-app"
entry = data / "applications/rustbird.desktop"
binary = Path.home() / ".local/bin/rustbird"
for link in (binary, entry):
    if (link.exists() or link.is_symlink()) and not (
            link.is_symlink() and link.resolve().is_relative_to(root.resolve())):
        raise SystemExit(f"Ya existe un archivo ajeno a esta instalación en {link}")
    link.parent.mkdir(exist_ok=True, parents=True)
root.mkdir(exist_ok=True, parents=True)
digest = hashlib.sha256(package.read_bytes()).hexdigest()[:12]
base = root / f"{version}-{digest}"
exe = base / "usr/bin/rustbird"
icon = base / "usr/share/icons/hicolor/scalable/apps/rustbird.svg"
with tempfile.TemporaryDirectory(dir=root) as work:
    stage = Path(work) / "bundle"
    subprocess.run(["dpkg-deb", "-x", package, stage], check=True)
    file = stage / "usr/share/applications/rustbird.desktop"
    desktop = file.read_text().replace("Exec=rustbird %u", f'Exec="{exe}" %u')
    desktop = desktop.replace("Icon=rustbird\n", f"Icon={icon}\n")
    file.write_text(desktop)
    subprocess.run(["desktop-file-validate", file], check=True)
    subprocess.run([stage / "usr/bin/rustbird", "--version"], check=True)
    if not base.exists():
        stage.rename(base)
    for target, link in ((exe, binary), (base / file.relative_to(stage), entry)):
        if not target.is_file():
            raise SystemExit(f"Falta {target}")
        pending = link.with_name(f".rustbird-{os.getpid()}")
        pending.symlink_to(target)
        pending.replace(link)
if shutil.which("update-desktop-database"):
    subprocess.run(["update-desktop-database", entry.parent], check=True)
print(binary, entry, sep="\n")
