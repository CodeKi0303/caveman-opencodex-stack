"""Assemble the Quick Setup Windows x64 folder, full ZIP and online patch.

Use the published Alpha.6 Windows ZIP, the pinned network.1 Linux tools,
a freshly built release ControlRoom.exe and the two official x64 Codex tgz
archives. No existing profile, build directory or checkout is packaged.
"""
import argparse
from hashlib import file_digest, sha256
from pathlib import Path, PurePosixPath
import re
import shutil
import tomllib
import stat
import tarfile
from zipfile import ZIP_DEFLATED, ZIP_STORED, ZipFile, ZipInfo

ROOT = Path(__file__).resolve().parents[2]
LABEL = "Caveman-Alpha7"
VERSION = b"2.0.0-alpha.7"
LINUX = "caveman-linux-x86_64.tar.gz"
EXE = "ControlRoom.exe"
GUIDE = "docs/QUICK-SETUP.ko.md"
BASE_SHA = "f60c6136eabc56858a6606a502eae4dfa4ee5878f04b750734eee30033d16c0e"
IMAGE_SHA = "d62d7c2d19fa24d49c522dc3e2216bd0433756337d34ca75c991fd70ebe70d92"
TOOLS_SHA = "25fefe2e78588cdcb4874b22c39bd63cc7625555a5ad0e95c0c6ed77d91282e9"
BINARIES = {
    "bin/cavectl": "07d4602ac33fd53e8b8b6d2626da1efe3252ab563e92000e77b271921e128763",
    "bin/caveman-client": "f75ffbd56d9b9fdfd0ce70c1cc2f230bb8607c377c191c2ce761ad805cfffccc",
}
CLI = {
    "cli/codex-0.177.4-win32-x64.tgz": "1974a4c0f4d21b92f01a957c4f98b638abf82c98232c66830743048e4dcbffb1",
    "cli/codex-0.177.4-linux-x64.tgz": "59e1a39c26fefa79dc757aaaa0bdcb5416d68b0cb27f0f810b63f653c3709182",
}
DOCS = (
    "CHANGELOG.md", "docs/V2-RELEASE.md", "docs/QUICK-SETUP-VERIFICATION.ko.md",
    "README.md", "THIRD_PARTY.md", "docs/V2-WINDOWS.md", "docs/V2-LINUX.md",
    "docs/V2-PERSONAL.md", "docs/PERSONAL.md", "docs/POD-CONNECTIVITY.ko.md",
    "docs/CODEX-POOL-OAUTH.ko.md", "docs/KEEP-CONNECTIONS.ko.md", GUIDE,
    "licenses/v2/Codex-0.177.4/LICENSE", "licenses/v2/Codex-0.177.4/NOTICE",
)


def require(condition, what):
    if not condition:
        raise ValueError(what)


def digest(path):
    with path.open("rb") as stream:
        return file_digest(stream, "sha256").hexdigest()


def safe_name(name):
    p = PurePosixPath(name)
    require(name and p.as_posix() == name and not p.is_absolute()
            and "\\" not in name and ":" not in name and ".." not in p.parts,
            "Unexpected archive entry")


def hashes(archive):
    entries = {}
    names = set()
    for item in archive.infolist():
        name = item.filename
        safe_name(name)
        require(not item.is_dir() and name.casefold() not in names
                and not stat.S_ISLNK(item.external_attr >> 16), "Duplicate or linked archive entry")
        names.add(name.casefold())
        with archive.open(item) as stream:
            entries[name] = file_digest(stream, "sha256").hexdigest()
    return entries


def include(archive, name, file):
    # Identical inputs produce byte-for-byte reproducible ZIPs.
    info = ZipInfo(name, date_time=(1980, 1, 1, 0, 0, 0))
    info.create_system = 0
    info.external_attr = 0x20
    info.compress_type = ZIP_STORED if name.endswith((".tar", ".tar.gz", ".tgz")) else ZIP_DEFLATED
    with file.open("rb") as src, archive.open(info, "w") as dest:
        shutil.copyfileobj(src, dest, 1024**2)


def rust_notices(before):
    index = "licenses/v2/RUST.md"
    rows = (ROOT / index).read_bytes()
    lock = tomllib.loads((ROOT / "Cargo.lock").read_text(encoding="utf8"))
    for dep in lock["package"]:
        if dep.get("source", "").startswith("registry+"):
            require(f"https://docs.rs/crate/{dep['name']}/{dep['version']}/source/".encode() in rows,
                    "Missing Rust package notice for " + dep["name"])
    files = {index: rows}
    for pin in set(re.findall(r"rust/([a-f0-9]{64})\.txt", rows.decode("utf8"))):
        name = "licenses/v2/rust/" + pin + ".txt"
        if name in before:
            require(before[name] == pin, "Unexpected stock Rust notice")
        else:
            data = (ROOT / name).read_bytes()
            require(sha256(data).hexdigest() == pin, "Rust notice digest mismatch")
            files[name] = data
    return files


def build(args):
    out = args.output.resolve(strict=True)
    folder = out / (LABEL + "-Windows")
    full = folder.with_suffix(".zip")
    patch = out / (LABEL + "-patch.zip")
    sums = out / (LABEL + "-SHA256SUMS.txt")
    require(all(not x.exists() and not x.is_symlink() for x in (folder, full, patch, sums)),
            "Use a fresh destination")
    if args.release_dir:
        require(not args.release_dir.exists() and not args.release_dir.is_symlink(),
                "Provide a new release asset directory")
    require(digest(args.base) == BASE_SHA and digest(args.linux) == TOOLS_SHA,
            "Check the Alpha.6 base ZIP and network.1 Linux tools")
    gui = args.exe.read_bytes()
    require(gui.startswith(b"MZ") and VERSION in gui and b"enable-outbound-auto" in gui,
            "Unexpected Windows build")
    low = gui.lower()
    require(not any(p in low for p in (b":\\users\\", b":/users/", b"winlab-v2\\target",
                                       b"caveman_test_cli_bundle", b"fixture-only-test-state")),
            "Use a release build with remapped source paths")
    for name in ("control/surface/app.js", "control/surface/app.css", "pc_agent.py", "bootstrap.sh"):
        require((ROOT / "crates/windows/src" / name).read_bytes() in gui, "Rebuild after changes to " + name)
    for pin in (IMAGE_SHA, TOOLS_SHA, *BINARIES.values(), *CLI.values()):
        require(pin.encode() in gui, "Controller is missing a pinned asset")
    with tarfile.open(args.linux) as arc:
        for name, pin in BINARIES.items():
            member = arc.getmember(name)
            require(member.isfile() and member.mode & 0o111
                    and file_digest(arc.extractfile(member), "sha256").hexdigest() == pin, name)
    native = {name: args.cli / Path(name).name for name in CLI}
    for name, file in native.items():
        require(digest(file) == CLI[name], name)
    updates = {name: (ROOT / name).read_bytes().replace(b"\r\n", b"\n") for name in DOCS}
    updates["START-HERE.ko.md"] = updates[GUIDE]
    updates[EXE], updates[LINUX] = gui, args.linux.read_bytes()
    require(VERSION in updates[GUIDE], "Mismatched guide")
    with ZipFile(args.base) as stock:
        before = hashes(stock)
        updates.update(rust_notices(before))
        require(before["server.oci.tar"] == IMAGE_SHA and len(before) == 258, "Unexpected stock image")
        expected = before | {name: sha256(b).hexdigest() for name, b in updates.items()} | CLI
        folder.mkdir()
        with ZipFile(full, "x") as bundle, ZipFile(patch, "x") as overlay:
            for name in sorted(expected):
                safe_name(name)
                f = folder / name
                require(f.resolve().is_relative_to(folder), "Output path escaped")
                f.parent.mkdir(parents=True, exist_ok=True)
                with f.open("xb") as dest:
                    if name in updates:
                        dest.write(updates[name])
                    else:
                        with (native[name].open("rb") if name in native else stock.open(name)) as source:
                            shutil.copyfileobj(source, dest, 1024**2)
                require(digest(f) == expected[name], name)
                include(bundle, name, f)
                if name in updates:
                    include(overlay, name, f)
    with ZipFile(full) as bundle, ZipFile(patch) as overlay:
        actual, small = hashes(bundle), hashes(overlay)
        require(actual == expected == before | small | CLI and small.keys() == updates.keys(),
                "Full and patched ZIP differ")
        require({n for n in actual if n.endswith(".exe") and actual[n] != before.get(n)} == {EXE},
                "Unexpected application update")
        for extra in args.verify_base:
            with ZipFile(extra) as older:
                require(hashes(older) | small | CLI == expected, "Patch mismatch on " + extra.name)
        print(f"Validated {len(actual)} files and {len(small)} patch entries.")
    with sums.open("x", encoding="utf8", newline="\n") as f:
        for file in (full, patch, folder / EXE, folder / LINUX, folder / "server.oci.tar",
                     *(folder / key for key in CLI)):
            print(digest(file), file.relative_to(out).as_posix(), sep="  ", file=f)
            print(file.name, file.stat().st_size)
    if args.release_dir:
        # Publish only public package names. Exclude all loose working files.
        dest = args.release_dir
        dest.mkdir()
        names = {
            "caveman-windows-x86_64.zip": full,
            "caveman-windows-alpha6-patch.zip": patch,
            LINUX: folder / LINUX,
            "server.oci.tar": folder / "server.oci.tar",
        }
        with (dest / "SHA256SUMS").open("x", encoding="ascii", newline="\n") as manifest:
            for name, src in names.items():
                with src.open("rb") as read, (dest / name).open("xb") as write:
                    shutil.copyfileobj(read, write, 1024**2)
                pin = digest(dest / name)
                require(pin == digest(src), "Incomplete release asset " + name)
                print(pin, name, sep="  ", file=manifest)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for option in ("base", "linux", "exe", "cli", "output"):
        parser.add_argument("--" + option, required=True, type=Path)
    parser.add_argument("--verify-base", action="append", default=[], type=Path)
    parser.add_argument("--release-dir", type=Path, help="Create GitHub assets in a new folder")
    build(parser.parse_args())
