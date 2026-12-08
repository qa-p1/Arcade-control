#!/usr/bin/env python3
"""Builds the shipped installers from the single workspace version (Arcade Find's recipe)."""
import os
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
os.chdir(ROOT)
version = subprocess.check_output([sys.executable, str(ROOT / 'scripts/check-version.py')], text=True).strip()
target = Path(os.environ.get('CARGO_TARGET_DIR', 'target')).resolve()


def run(*args):
    subprocess.run(args, check=True)


if sys.platform == 'darwin':
    arches = ('x86_64-apple-darwin', 'aarch64-apple-darwin')
    for arch in arches:
        run('rustup', 'target', 'add', arch)
        run('cargo', 'build', '--locked', '--release', '-p', 'arcade-control', '--target', arch)
    (target / 'release').mkdir(exist_ok=True)
    run('lipo', '-create', '-output', str(target / 'release/arcade-control'), *(str(target / a / 'release/arcade-control') for a in arches))
    run('packaging/macos/build-app.sh', str(target / 'release/arcade-control'), version, 'universal', 'dist')
elif sys.platform == 'win32':
    run('cargo', 'build', '--locked', '--release', '-p', 'arcade-control')
    compiler = Path(os.environ['ProgramFiles(x86)']) / 'Inno Setup 6/ISCC.exe'
    run(str(compiler), f'/DVersion={version}', f'/DSource={target / "release"}', 'packaging/windows/arcade-control.iss')
else:
    run('cargo', 'build', '--locked', '--release', '-p', 'arcade-control')
    run('packaging/linux/build-appimage.sh', str(target / 'release/arcade-control'), 'dist')
