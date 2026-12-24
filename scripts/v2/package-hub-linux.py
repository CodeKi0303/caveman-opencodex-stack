"""Rebuild the Hub Linux archive using the published Alpha.10–Alpha.12 tools.

Use Python 3.11+, the Linux x64 musl release build of cavectl, and the
published caveman-linux-x86_64.tar.gz. Use --pin to refresh bootstrap.rs before
building the Windows executables. The Pod image and device issuer stay fixed.
"""
import argparse
from hashlib import sha256
from pathlib import Path
import gzip
import io
import re
import runpy
import tarfile

ROOT = Path(__file__).resolve().parents[2]
tools = runpy.run_path(str(Path(__file__).with_name("package-quick-setup.py")))
require, digest, safe_name = (tools[k] for k in ("require", "digest", "safe_name"))


CONTROLLERS = {
    "f191d00242c70af3298f1a74b3d6078ce897c24185c96aa5c6b7828f1e6db73f":
        "f8e21fd5f189b829a229b6a6d298f14a2bc0619f8ea44a86196fffbbf1b43d10",
    "635f1293a6d9bf2864194a967c3dbb9af0a972050825a9be279cf6b6d5a6f758":
        "07974e5edbe84f42d74ed34b009767d06e50f864b6aa492c7eb303af4ad00229",
    "47e5cd829e3a4df60a23cb65000360e8820027274026351ccdb45395901a3f24":
        "de3565efd20e06bc5148b66c6cfe90c3b9a15a7a52d6884ac121251225925b84",
}


def prepare(base, control, output):
    controller = CONTROLLERS.get(digest(base))
    require(controller, "Expected a published Alpha.10–Alpha.12 Linux archive")
    binaries = tools["BINARIES"] | {"bin/cavectl": controller}
    binary = control.read_bytes()
    require(binary.startswith(b"\x7fELF\x02\x01") and binary[18:20] == b"\x3e\x00"
            and b"2.0.0-alpha.13" in binary and b"CA settings changed" in binary
            and b"npm version check failed" in binary,
            "Expected the new Linux x86-64 controller")
    require(not any(p in binary.lower() for p in
                    (b":\\users\\", b":/users/", b"winlab-v2\\target", b"retired-stack-")),
            "Use a remapped release build")
    changes = {"bin/cavectl": binary}
    for doc in ["README.md", "CHANGELOG.md", "docs/V2-LINUX.md", "docs/V2-WINDOWS.md",
                "docs/V2-RELEASE.md", "docs/PERSONAL.md", "docs/V2-PERSONAL.md", "docs/V2-TRANSPORT.md",
                 "docs/CAVECODEX-HUB.ko.md", "docs/POD-CONNECTIVITY.ko.md",
                "docs/KEEP-CONNECTIONS.ko.md", "docs/POD-UPDATES.ko.md", "docs/QUICK-SETUP.ko.md"]:
        changes[doc] = (ROOT / doc).read_bytes().replace(b"\r\n", b"\n")
    files = {}
    with tarfile.open(base) as old:
        for entry in old:
            safe_name(entry.name)
            require(entry.isreg() and entry.name not in files, "Invalid base entry")
            data = old.extractfile(entry).read()
            if entry.name in binaries:
                require(sha256(data).hexdigest() == binaries[entry.name],
                        "Unexpected base binary")
            files[entry.name] = (entry.mode, data)
    require(set(binaries) <= files.keys(), "Incomplete base archive")
    for name, data in changes.items():
        files[name] = (0o755 if name == "bin/cavectl" else 0o644, data)
    content = io.BytesIO()
    with tarfile.open(mode="w", fileobj=content) as tar:
        for name, (mode, data) in sorted(files.items()):
            row = tarfile.TarInfo(name)
            row.size = len(data)
            row.mode = mode
            tar.addfile(row, io.BytesIO(data))
    with output.open("xb") as target:
        with gzip.GzipFile(filename="", mode="wb", fileobj=target, mtime=0) as stream:
            stream.write(content.getvalue())
    with tarfile.open(output) as tar:
        require({item.name: (item.mode, tar.extractfile(item).read()) for item in tar} == files,
                "Linux package verification failed")
    print("Linux tar", digest(output))
    print("Linux control", digest(control))


def pin(archive, control):
    path = ROOT / "crates/windows/src/bootstrap.rs"
    source = path.read_text(encoding="utf-8")
    for key, file in (("SHA256", archive), ("CAVECTL_SHA256", control)):
        prefix = f'const {key}: &str = "'
        source, count = re.subn(prefix + '[0-9a-f]{64}";', prefix + digest(file) + '";', source)
        require(count == 1, f"Expected exactly one pin for {key}")
    path.write_text(source, encoding="utf-8", newline="\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for option in ("base", "control", "output"):
        parser.add_argument("--" + option, type=Path, required=True)
    parser.add_argument("--pin", action="store_true", help="Update the Windows source pins")
    args = parser.parse_args()
    prepare(args.base, args.control, args.output)
    if args.pin:
        pin(args.output, args.control)
