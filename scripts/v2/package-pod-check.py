"""Prepare or finish the outbound and real-probe release from the previous Remote PC ZIP."""
from pathlib import Path
import argparse,importlib.util,zipfile,tarfile,io,shutil,json,hashlib

def import_pack(script):
    spec=importlib.util.spec_from_file_location(script, Path(__file__).with_name(script+'.py'))
    pack=importlib.util.module_from_spec(spec)
    spec.loader.exec_module(pack)
    return pack

image=import_pack('package-personal')
pack=import_pack('package-delete')
pack.STAGE=image.OUT=Path('target/pod-check')
pack.OUTPUT=pack.STAGE/'Caveman-v2-Pod-Check-Windows.zip'
pack.DOCS+=('README.md','docs/V2-PERSONAL.md')
image.TAG="localhost/caveman-stack:v2-pod-check"
image.TIMESTAMP="2026-12-14T04:30:00Z"
base=Path('../Caveman-v2-Remote-PC-Windows.zip')
original="a563a8c1524cde3659ef9ad4e638fc9a68d04027e7abc41a5a4fbb3baa6468ba"
before="c419589770ec62cabaf11f8f311cb8e8d24fe7388a4d4ebc846adbc7f34dacef"
prior="956a957054b9f5d6fe39e58f36bbbcc493b7dc3165ac2045fc18eb3bdb1c56fd"
parser=argparse.ArgumentParser()
parser.add_argument("phase",choices=["prepare","finish"])
args=parser.parse_args()
pack.require(pack.digest(base)==original,"Unexpected base")
pack.STAGE.mkdir(exist_ok=True,parents=True)
pack.require(pack.STAGE.resolve()==Path.cwd()/pack.STAGE,"Unexpected stage")
oci=pack.STAGE/image.IMAGE
with zipfile.ZipFile(base) as archive:
    if args.phase=="prepare":
        current=image.pack_image(Path('../Caveman-v2-Remote-PC-Windows/server.oci.tar'),before,prior,"v2-pod-check")
        image.constants("image.rs",[
            (r'(const ARCHIVE_SHA256: &str = ")[a-f0-9]{64}',pack.digest(oci)),
            (r'(const ARCHIVE_SIZE: u64 = )[0-9_]+',f'{oci.stat().st_size:_}'),
            (r'(?m)^(expected=)[a-f0-9]{64}',current)])
        pack.prepare(archive)
        print("Verified server image with cold-start check layer")
    else:
        gui=Path("target/release/ControlRoom.exe").read_bytes()
        pack.require(pack.digest(oci).encode() in gui and b'v2-pod-check' in gui,'Server image pin missing')
        for filename in archive.namelist():
            if filename.startswith("dashboard/"):
                pack.require(hashlib.sha256(archive.read(filename)).hexdigest().encode() in gui,'Dashboard mismatch')
        pack.require("원격 PC".encode() in gui and b"codex/remote-pcs" in gui and
                     Path("crates/windows/src/pc_agent.py").read_bytes() in gui, "Remote PC UI missing")
        pack.require('실제 Codex 요청'.encode() in gui and b'allow-outbound' in gui, 'Missing diagnosis UI')
        pack.require(b'codex-probe.json' in (image.BUILD/'caveman-gateway').read_bytes(), 'Missing test authentication')
        pack.finish(archive)
