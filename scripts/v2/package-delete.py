"""Repackage the v2 Personal release with the network-aware cavectl and Control Room.
Run from the workspace root with 'prepare' after the Linux release build.
Run 'finish' after compiling ControlRoom in release mode with the new pins.
Pass the path of the original Personal Windows ZIP as the second argument.
For the managed-PC release run build-dashboard.ps1 first, and add --dashboard to
both prepare and finish. Put the complete output ZIP in a new directory.
"""
from pathlib import Path
import argparse
import copy
import gzip
import hashlib
import io
import re
import shutil
import tarfile
import zipfile


BASE_SHA = 'ace71262eae2bf26fc0e37ecb145f678d309fb28f38031be6a8ac313cb0f9a30'
TOOL = Path('target/x86_64-unknown-linux-musl/release/cavectl')
BOOT = Path('crates/windows/src/bootstrap.rs')
STAGE = Path('target/network')
OUTPUT = STAGE / 'Caveman-v2-Network-Windows.zip'
LINUX = 'caveman-linux-x86_64.tar.gz'
DOCS = ('docs/V2-WINDOWS.md', 'docs/V2-LINUX.md')
EXTRA = {}


def require(value, message):
    if not value:
        raise ValueError(message)


def digest(file):
    with Path(file).open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def prepare(base):
    control = TOOL.read_bytes()
    require(control[:6] == b'\x7fELF\x02\x01' and control[18:20] == b'\x3e\x00', 'Expected AMD64 Linux')
    changed = {'bin/cavectl': control, **{key: Path(key).read_bytes() for key in DOCS}}
    linux = STAGE / LINUX
    with (tarfile.open(fileobj=io.BytesIO(base.read(LINUX)), mode='r:gz') as original,
          linux.open('wb') as raw,
          gzip.GzipFile(filename='', mode='wb', fileobj=raw, mtime=0) as gzip_stream,
          tarfile.open(fileobj=gzip_stream, mode='w|') as bundle):
        for member in original:
            require(member.isfile(), 'Invalid Linux archive member')
            data = changed.get(member.name)
            if data is None:
                data = original.extractfile(member).read()
            target = tarfile.TarInfo(member.name)
            target.mode, target.size = member.mode, len(data)
            bundle.addfile(target, io.BytesIO(data))
    with tarfile.open(linux) as verified:
        for name, data in changed.items():
            require(verified.extractfile(name).read() == data, 'Linux payload mismatch')
        require(verified.getmember('bin/cavectl').mode & 0o111, 'Executable mode missing')
    pins = BOOT.read_text(encoding='utf-8')
    for key, file in [('CAVECTL_SHA256', TOOL), ('SHA256', linux)]:
        pins, n = re.subn(r'(const ' + key + r': &str = ")[a-f0-9]{64}', lambda m: m[1] + digest(file), pins)
        require(n == 1, 'Bad release pin')
    BOOT.write_text(pins, encoding='utf-8', newline='\n')
    print('Verified Linux archive and set Control Room pins.')


def finish(base):
    replacements = {LINUX: STAGE / LINUX, 'ControlRoom.exe': Path('target/release/ControlRoom.exe')}
    replacements.update({name: Path(name) for name in DOCS})
    if (STAGE / "server.oci.tar").is_file() and STAGE.name in {"user-pc","pod-check"}:
        replacements["server.oci.tar"]=STAGE/"server.oci.tar"
    gui = replacements['ControlRoom.exe'].read_bytes()
    for p in (replacements[LINUX], TOOL):
        require(digest(p).encode() in gui, 'Control Room does not match the release')
    require(b'--fingerprint' in gui and 'Pod 삭제'.encode() in gui, 'Deletion UI missing')
    require(b'allow-gateway' in gui and '연결 및 방화벽 검사'.encode() in gui, 'Network UI missing')
    require(b'ufw-after-forward' in TOOL.read_bytes(), 'Network tool missing')
    if EXTRA:
        require(b'OpenCodexDashboard.exe' in gui and '대시보드 열기'.encode() in gui,
                'Dashboard launcher missing')
        require(Path('crates/windows/src/pc_agent.py').read_bytes() in gui,
                'PC management does not match source')
        for name, path in EXTRA.items():
            if name.startswith('dashboard/'):
                require(digest(path).encode() in gui, 'Mismatched dashboard component: ' + name)
    with zipfile.ZipFile(OUTPUT, 'w', compression=zipfile.ZIP_DEFLATED, compresslevel=6) as out:
        for entry in base.infolist():
            if entry.filename in replacements:
                out.write(replacements[entry.filename], arcname=entry.filename, compress_type=entry.compress_type)
            else:
                with base.open(entry) as source, out.open(copy.copy(entry), 'w') as target:
                    shutil.copyfileobj(source, target, length=1024 * 1024)
        for name, path in EXTRA.items():
            require(name not in base.namelist(), 'Conflicting payload')
            out.write(path, arcname=name)
    with zipfile.ZipFile(OUTPUT) as release:
        require(release.namelist() == base.namelist() + list(EXTRA) and release.testzip() is None, 'Corrupt release')
        for name, path in (replacements | EXTRA).items():
            require(release.read(name) == path.read_bytes(), 'Changed payload mismatch')
    OUTPUT.with_suffix('.zip.sha256').write_text(digest(OUTPUT) + '  ' + OUTPUT.name + '\n', encoding='ascii')
    print('Verified Windows archive and all updated files.')


if __name__ == '__main__':
    args = argparse.ArgumentParser()
    args.add_argument('phase', choices=['prepare', 'finish'])
    args.add_argument('base', type=Path)
    args.add_argument('--dashboard', action='store_true')
    opts = args.parse_args()
    if opts.dashboard:
        STAGE = Path('target/managed-pc')
        OUTPUT = STAGE / 'Caveman-v2-OpenCodex-Windows.zip'
        DOCS += ('README.md', 'docs/V2-PERSONAL.md')
        for name in ('OpenCodexDashboard.exe', 'Microsoft.Web.WebView2.Core.dll',
                     'Microsoft.Web.WebView2.WinForms.dll', 'WebView2Loader.dll'):
            EXTRA['dashboard/' + name] = Path('target/dashboard') / name
        for name in ('LICENSE.txt', 'NOTICE.txt'):
            EXTRA['licenses/WebView2/' + name] = Path('target/dashboard-sdk') / name
    require(digest(opts.base) == BASE_SHA, 'Original v2 Personal release required')
    STAGE.mkdir(parents=True, exist_ok=True)
    require(STAGE.resolve() == Path.cwd() / STAGE, 'Unexpected output location')
    with zipfile.ZipFile(opts.base) as source:
        (prepare if opts.phase == 'prepare' else finish)(source)
