"""Rebuild the Alpha.11 Linux archive using the published Alpha.10 tools as a base.

Use Python 3.11+, the Linux x64 musl release build of cavectl, and the
Alpha.10 caveman-linux-x86_64.tar.gz. Pin both digests in bootstrap.rs before
building the Windows executables. The Pod image and device issuer stay fixed.
"""
import argparse
from hashlib import sha256
from pathlib import Path
import gzip
import io
import runpy
import tarfile

ROOT = Path(__file__).resolve().parents[2]
tools = runpy.run_path(str(Path(__file__).with_name("package-quick-setup.py")))
require, digest, safe_name = (tools[k] for k in ("require", "digest", "safe_name"))


BASE_SHA = "635f1293a6d9bf2864194a967c3dbb9af0a972050825a9be279cf6b6d5a6f758"
BASE_BINARIES = dict(tools["BINARIES"])
BASE_BINARIES["bin/cavectl"] = "07974e5edbe84f42d74ed34b009767d06e50f864b6aa492c7eb303af4ad00229"


def prepare(base, control, output):
    require(digest(base) == BASE_SHA, "Expected the Alpha.10 Linux archive")
    binary = control.read_bytes()
    require(binary.startswith(b"\x7fELF\x02\x01") and binary[18:20] == b"\x3e\x00"
            and b"2.0.0-alpha.11" in binary and b"CA settings changed" in binary,
            "Expected the new Linux x86-64 controller")
    require(not any(p in binary.lower() for p in
                    (b":\\users\\", b":/users/", b"winlab-v2\\target", b"retired-stack-")),
            "Use a remapped release build")
    changes = {"bin/cavectl": binary}
    for doc in ["README.md", "CHANGELOG.md", "docs/V2-LINUX.md", "docs/V2-WINDOWS.md",
                "docs/V2-RELEASE.md", "docs/CAVECODEX-HUB.ko.md", "docs/POD-CONNECTIVITY.ko.md"]:
        changes[doc] = (ROOT / doc).read_bytes().replace(b"\r\n", b"\n")
    files = {}
    with tarfile.open(base) as old:
        for entry in old:
            safe_name(entry.name)
            require(entry.isreg() and entry.name not in files, "Invalid base entry")
            data = old.extractfile(entry).read()
            if entry.name in BASE_BINARIES:
                require(sha256(data).hexdigest() == BASE_BINARIES[entry.name],
                        "Unexpected base binary")
            files[entry.name] = (entry.mode, data)
    require(set(BASE_BINARIES) <= files.keys(), "Incomplete base archive")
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


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for option in ("base", "control", "output"):
        parser.add_argument("--" + option, type=Path, required=True)
    args = parser.parse_args()
    prepare(args.base, args.control, args.output)
