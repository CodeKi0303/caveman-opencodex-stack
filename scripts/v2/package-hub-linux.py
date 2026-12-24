"""Rebuild the Alpha.14 Linux archive with the Alpha.15 device client.

Use Python 3.11+, the Linux x86-64 musl release build of caveman-client, and
the published caveman-linux-x86_64.tar.gz. Use --pin to refresh bootstrap.rs
before building the Windows executables. The controller and Pod image stay fixed.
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


PREVIOUS = "1f95dae263cc54964dfc4b7c3fe5b804ad76d879f4f3a299b04f91ff908dca19"
CONTROLLER = "e914a8a47e33bbb513dfc58813853fe6a93be1bda05abc4a9b643aacd41ab9c3"


def verify_client(binary):
    require(binary.startswith(b"\x7fELF\x02\x01") and binary[18:20] == b"\x3e\x00"
            and b"2.0.0-alpha.15" in binary and b"sync-settings" in binary
            and b"sync-backups" in binary, "Expected Alpha.15 Linux x86-64 device client")
    require(not any(p in binary.lower() for p in
                    (b":\\users\\", b":/users/", b"winlab-v2\\target", b"retired-stack-")),
            "Use a remapped release build")


def prepare(base, client, output):
    require(digest(base) == PREVIOUS, "Use the published Alpha.14 Linux archive")
    binaries = tools["BINARIES"] | {"bin/cavectl": CONTROLLER}
    binary = client.read_bytes()
    verify_client(binary)
    changes = {"bin/caveman-client": binary}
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
        files[name] = (0o755 if name == "bin/caveman-client" else 0o644, data)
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
    print("Linux client", digest(client))


def pin(archive, client):
    path = ROOT / "crates/windows/src/bootstrap.rs"
    source = path.read_text(encoding="utf-8")
    for key, file in (("SHA256", archive), ("ISSUER_SHA256", client)):
        prefix = f'const {key}: &str = "'
        source, count = re.subn(prefix + '[0-9a-f]{64}";', prefix + digest(file) + '";', source)
        require(count == 1, f"Expected exactly one pin for {key}")
    path.write_text(source, encoding="utf-8", newline="\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for option in ("base", "client", "output"):
        parser.add_argument("--" + option, type=Path, required=True)
    parser.add_argument("--pin", action="store_true", help="Update the Windows source pins")
    args = parser.parse_args()
    prepare(args.base, args.client, args.output)
    if args.pin:
        pin(args.output, args.client)
