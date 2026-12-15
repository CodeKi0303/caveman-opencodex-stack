"""Alpha.6 offline release built from the checked Alpha.5 archives and local binaries.

From the workspace root run image, tools and windows in that order. Rebuild
cavectl after image, then build ControlRoom after tools. See docs/PERSONAL-BUILD.md.
"""
from pathlib import Path
import argparse
import gzip
import hashlib
import importlib.util
import re
import tarfile
import zipfile

VERSION = "v2.0.0-alpha.6"
TAG = "localhost/caveman-stack:" + VERSION
WINDOWS = "caveman-windows-x86_64.zip"
LINUX = "caveman-linux-x86_64.tar.gz"
IMAGE = "server.oci.tar"
BASE = {
    WINDOWS: "4057bf3b1c8e43bb8ac492e596b438762de01f491ab0649e31705f7b67a22f74",
    LINUX: "058c618b660192e9c2f6e233788f5be06449b49175681f59e0cbc24709436c40",
    IMAGE: "f784eb907a34ca4a9d20f8dd3376b67e1bfe41f5ad6c540b92ea74ef62ee05d1",
}
BASE_IMAGE = "0b4cf6247c961f7ffec11f233162d206233000244bf7eb6385dfb78667b349c0"
LINUX_BINS = ("cavectl", "caveman-client")
DOC = "docs/PERSONAL.md"
spec = importlib.util.spec_from_file_location("image", Path(__file__).with_name("package-personal.py"))
image = importlib.util.module_from_spec(spec)
spec.loader.exec_module(image)


def check(ok, message):
    if not ok:
        raise RuntimeError(message)


def replace_pin(path, pattern, replacement):
    text = path.read_text(encoding="utf-8")
    updated, count = re.subn(pattern, lambda m: m[1] + str(replacement), text)
    check(count == 1, "PIN not unique: " + str(path))
    if updated != text:
        path.write_text(updated, encoding="utf-8", newline="\n")


def server(args):
    image.TAG = TAG
    image.BUILD = args.linux
    image.OUT = args.output
    image.TIMESTAMP = "2026-12-15T00:00:00Z"
    supervisor = (args.linux / "caveman-supervisor").read_bytes()
    check(supervisor.startswith(b"\x7fELF"), "Invalid supervisor binary")
    files = [("app/caveman-supervisor", supervisor, 0o755)]
    for name in ["package.json", "package-lock.json"]:
        data = (Path("packaging/server") / name).read_bytes().replace(b"\r\n", b"\n")
        files.append(("app/" + name, data, 0o644))
    digest = image.pack_image(args.base / IMAGE, BASE[IMAGE], BASE_IMAGE, VERSION, files)
    archive = args.output / IMAGE
    code = Path("crates/windows/src/image.rs")
    text = code.read_text(encoding="utf-8")
    check(text.count(TAG) == 2, "Wrong release tag")
    code.write_text(text, encoding="utf-8", newline="\n")
    replace_pin(code, r'(const ARCHIVE_SHA256: &str = ")[a-f0-9]{64}', image.digest(archive))
    replace_pin(code, r'(const ARCHIVE_SIZE: u64 = )[0-9_]+', f"{archive.stat().st_size:_}")
    replace_pin(code, r"(?m)^(expected=)[a-f0-9]{64}", digest)
    code = Path("crates/cavectl/src/lifecycle/images.rs")
    text = code.read_text(encoding="utf-8")
    if TAG not in text:
        anchor = "    ];\n    KNOWN.contains"
        check(text.count(anchor) == 1, "Unknown image table")
        text = text.replace(anchor, f'        (\n            "{TAG}",\n            "{digest}",\n        ),\n'+anchor)
        code.write_text(text, encoding="utf-8", newline="\n")
    replace_pin(code, r'("' + re.escape(TAG) + r'",\s*")[0-9a-f]{64}', digest)
    print("Server image verified. Rebuild cavectl for Linux before packaging tools.")


def docs(name, fallback):
    if name in ("README.md", "scripts/v2/install-linux.sh", "scripts/v2/caveman-bridge.service") or name.startswith("docs/"):
        file = Path(name)
        if file.is_file():
            return file.read_bytes().replace(b"\r\n", b"\n")
    return fallback


def tools(args):
    output = args.output / LINUX
    src = args.base / LINUX
    check(image.digest(src) == BASE[LINUX], "Unrecognized Linux base")
    programs = {"bin/"+name:(args.linux/name).read_bytes() for name in LINUX_BINS}
    check(all(b.startswith(b"\x7fELF") for b in programs.values()), "Expected Linux ELF")
    with tarfile.open(src) as old, output.open("wb") as fh, gzip.GzipFile(filename="", mode="wb", mtime=0, fileobj=fh) as gz, tarfile.open(fileobj=gz, mode="w|") as out:
        for member in old:
            check(member.isfile() and ".." not in member.name and not Path(member.name).is_absolute(), "Unexpected entry")
            data = programs.get(member.name) or docs(member.name, old.extractfile(member).read())
            image.write_entry(out, member.name, data, member.mode)
        image.write_entry(out, DOC, Path(DOC).read_bytes())
        image.write_entry(out, "CHANGELOG.md", Path("CHANGELOG.md").read_bytes())
    with tarfile.open(output) as built:
        for name, data in programs.items():
            check(built.extractfile(name).read() == data and built.getmember(name).mode & 0o111, "Invalid executable")
    image.constants("bootstrap.rs", [
        (r'(const SHA256: &str = ")[a-f0-9]{64}', image.digest(output)),
        (r'(const CAVECTL_SHA256: &str = ")[a-f0-9]{64}', image.digest(args.linux/"cavectl")),
        (r'(const ISSUER_SHA256: &str = ")[a-f0-9]{64}', image.digest(args.linux/"caveman-client")),
    ])
    print("Linux release verified. Rebuild Windows binaries with the new pins.")


def windows(args):
    source = args.base / WINDOWS
    check(image.digest(source) == BASE[WINDOWS], "Unrecognized Windows base")
    gui = (args.windows / "ControlRoom.exe").read_bytes()
    for path in [args.output/IMAGE, args.output/LINUX, *(args.linux/p for p in LINUX_BINS)]:
        check(image.digest(path).encode() in gui, "Missing pin for "+path.name)
    check(TAG.encode() in gui, "Wrong image tag")
    dest = args.output / WINDOWS
    with zipfile.ZipFile(source) as old, zipfile.ZipFile(dest.with_suffix(".part"),"w",zipfile.ZIP_DEFLATED,compresslevel=6) as out:
        for entry in old.infolist():
            name = entry.filename
            if name in (IMAGE, LINUX):
                out.write(args.output / name, name, zipfile.ZIP_STORED)
            elif name in ("Bridge.exe", "ControlRoom.exe", "caveman-client.exe"):
                out.write(args.windows / name, name)
            else:
                b = docs(name, old.read(name))
                if name.startswith("dashboard/"):
                    check(hashlib.sha256(b).hexdigest().encode() in gui, "Dashboard pin mismatch")
                out.writestr(name, b)
        out.write(Path(DOC), DOC)
        out.write(Path(DOC), "START-HERE.ko.md")
        out.write(Path("CHANGELOG.md"), "CHANGELOG.md")
    with zipfile.ZipFile(dest.with_suffix(".part")) as archive:
        check(archive.testzip() is None and len(archive.namelist()) == len(set(archive.namelist())), "Broken ZIP")
        for name in (IMAGE, LINUX):
            with archive.open(name) as f:
                check(hashlib.file_digest(f,"sha256").hexdigest()==image.digest(args.output/name), "Embedded file mismatch")
    dest.with_suffix(".part").replace(dest)
    (args.output/"SHA256SUMS").write_text("".join(
        f"{image.digest(args.output/name)}  {name}\n" for name in (IMAGE,LINUX,WINDOWS)
    ), encoding="utf-8",newline="\n")
    print("Verified full Windows ZIP, dashboard, Linux archive, and offline image")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("phase",choices=["image","tools","windows"])
    parser.add_argument("--base",type=Path,required=True)
    parser.add_argument("--linux",type=Path,required=True)
    parser.add_argument("--output",type=Path,required=True)
    parser.add_argument("--windows",type=Path,default=Path("target/release"))
    args = parser.parse_args()
    args.output.mkdir(parents=True,exist_ok=True)
    check(args.base.resolve() != args.output.resolve(), "Separate output required")
    {"image":server,"tools":tools,"windows":windows}[args.phase](args)
