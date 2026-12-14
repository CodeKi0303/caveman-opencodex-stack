"""Prepare or finish the user-scoped Remote PC release from the signed-off OpenCodex ZIP."""
from pathlib import Path
import argparse,importlib.util,zipfile,tarfile,io,shutil,json,hashlib

def import_pack(script):
    spec=importlib.util.spec_from_file_location(script, Path(__file__).with_name(script+'.py'))
    pack=importlib.util.module_from_spec(spec)
    spec.loader.exec_module(pack)
    return pack

image=import_pack('package-personal')
pack=import_pack('package-delete')
pack.STAGE=image.OUT=Path('target/user-pc')
pack.OUTPUT=pack.STAGE/'Caveman-v2-Remote-PC-Windows.zip'
pack.DOCS+=('README.md','docs/V2-PERSONAL.md')
image.TAG="localhost/caveman-stack:v2-user-pc"
image.TIMESTAMP="2026-12-14T03:50:00Z"
base=Path('../Caveman-v2-OpenCodex-Windows.zip')
original="24bcb8e6fe3d3f290814c7a8cacd8e68c04a29fffe98d020087f0fd33244adec"
before="82a0bafea12f215c69a4c28d57f5ede900617b94d0db87394cf506047c4fa125"
prior="3a68a98f48a4f4eab0fd8841565689b5a9c235adfab27b1a2eb4194ac5d0a96a"
parser=argparse.ArgumentParser()
parser.add_argument("phase",choices=["prepare","finish"])
args=parser.parse_args()
pack.require(pack.digest(base)==original,"Unexpected base")
pack.STAGE.mkdir(exist_ok=True,parents=True)
pack.require(pack.STAGE.resolve()==Path.cwd()/pack.STAGE,"Unexpected stage")
oci=pack.STAGE/image.IMAGE
with zipfile.ZipFile(base) as archive:
    if args.phase=="prepare":
        current=image.pack_image(Path('../Caveman-v2-OpenCodex-Windows/server.oci.tar'),before,prior,"v2-user-pc")
        image.constants("image.rs",[
            (r'(const ARCHIVE_SHA256: &str = ")[a-f0-9]{64}',pack.digest(oci)),
            (r'(const ARCHIVE_SIZE: u64 = )[0-9_]+',f'{oci.stat().st_size:_}'),
            (r'(?m)^(expected=)[a-f0-9]{64}',current)])
        pack.prepare(archive)
        print("Verified server image with user enrollment layer")
    else:
        gui=Path("target/release/ControlRoom.exe").read_bytes()
        pack.require(pack.digest(oci).encode() in gui and b'v2-user-pc' in gui,'Server image pin missing')
        for filename in archive.namelist():
            if filename.startswith("dashboard/"):
                pack.require(hashlib.sha256(archive.read(filename)).hexdigest().encode() in gui,'Dashboard mismatch')
        pack.require("원격 PC".encode() in gui and b"codex/remote-pcs" in gui and
                     Path("crates/windows/src/pc_agent.py").read_bytes() in gui, "Remote PC UI missing")
        pack.finish(archive)
