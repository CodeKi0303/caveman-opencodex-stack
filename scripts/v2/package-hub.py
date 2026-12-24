"""Build a full Hub ZIP or just the upgrade for an Alpha.14 folder."""
import argparse
from hashlib import sha256
from pathlib import Path
import runpy
import re
import shutil
import tarfile
from zipfile import ZipFile, ZipInfo, ZIP_DEFLATED, ZIP_STORED

ROOT = Path(__file__).resolve().parents[2]
tools = runpy.run_path(str(Path(__file__).with_name("package-quick-setup.py")))
linux = runpy.run_path(str(Path(__file__).with_name("package-hub-linux.py")))
digest, hashes = (tools[k] for k in ("digest", "hashes"))
require, safe_name = tools["require"], tools["safe_name"]
PREVIOUS = "c7a73bfeb6d9586082c991fdf38153d8bbf1c4036a91a9a05ffc8832f0e0bd8f"
TAG = "2.0.0-alpha.15"
PREFIX = "CaveCodex-Hub-Alpha15"
NAME = "CaveCodex Hub.exe"
GUIDE = "docs/CAVECODEX-HUB.ko.md"


def include_file(archive, name, source):
    info = ZipInfo(name)
    info.create_system = 0
    info.external_attr = 0x20
    # The full bundle mostly contains archives. Store it without a second
    # compression pass so reassembling on a different zlib gives the same SHA.
    if isinstance(source, bytes):
        info.compress_type = ZIP_STORED if name.endswith((".tar", ".tar.gz", ".tgz")) else ZIP_DEFLATED
        archive.writestr(info, source)
    else:
        with source.open("rb") as src, archive.open(info, "w") as dest:
            shutil.copyfileobj(src, dest, 1024**2)


def build(inputs):
    if not inputs.pod_patch:
        require(inputs.base and digest(inputs.base) == PREVIOUS, "Use the published Alpha.14 Windows ZIP")
    out = inputs.output.resolve(strict=True)
    folder = out / (PREFIX + "-Windows")
    full = out / "caveman-windows-x86_64.zip"
    patch = out / "caveman-windows-alpha14-patch.zip"
    sums = out / (PREFIX + "-SHA256SUMS.txt")
    for item in (folder, full, patch, sums):
        require(not item.exists() and not item.is_symlink(), "Use a new destination")
    source = ROOT / "crates/windows"
    gui = (inputs.bin / "ControlRoom.exe").read_bytes()
    bridge = (inputs.bin / "Bridge.exe").read_bytes()
    executables = [gui, bridge]
    mark = (source / "assets/hub.ico").read_bytes()
    for exe in executables:
        require(exe.startswith(b"MZ") and "CaveCodex Hub".encode("utf-16le") in exe, "Missing branding")
        require(TAG.encode("utf-16le") in exe, "Binary version mismatch")
        require(not any(b in exe.lower() for b in
                        (b":\\users\\", b":/users/", b"winlab-v2\\target", b"approved-owner-link-on-existing-pod",
                         b"fixture-only-test-state", b"caveman_test_cli_bundle")), "Use a remapped release build")
    require(b"CaveCodex.Hub.NativePane.1" in gui, "Missing native Windows interface")
    require(b"apply-ca" in gui and b"remove-ca" in gui and "CA 인증서 첨부".encode() in gui,
            "Missing certificate controls")
    for exe in executables:
        require(all(flag not in exe for flag in (b"window.caveman", b"caveman://localhost/",
                                                 b"CreateCoreWebView2EnvironmentWithOptions", b"ICoreWebView2")),
                "Browser engine in a native executable")
    for resource in ("src/pc_agent.py", "src/bootstrap.sh", "assets/hub-64.png"):
        require((source / resource).read_bytes() in gui, "Rebuild ControlRoom after editing " + resource)
    pins = dict(re.findall(r'const (\w*SHA256): &str = "([a-f0-9]{64})";',
                           (source / "src/bootstrap.rs").read_text(encoding="utf8")))
    require(digest(inputs.linux) == pins["SHA256"], "Rebuild with package-hub-linux.py --pin")
    with tarfile.open(inputs.linux) as tar:
        for name, key in (("bin/cavectl", "CAVECTL_SHA256"), ("bin/caveman-client", "ISSUER_SHA256")):
            payload = tar.extractfile(name).read()
            require(sha256(payload).hexdigest() == pins[key], name)
            if name == "bin/caveman-client":
                linux["verify_client"](payload)
            else:
                require(pins[key] == linux["CONTROLLER"], "Unexpected controller change")
    for pin in (tools["IMAGE_SHA"], *pins.values(), *tools["CLI"].values()):
        require(pin.encode() in gui, "Missing package pin")
    require(b"--latest" in gui and b"--check" in gui and "npm 최신".encode() in gui,
            "Missing online Pod update controls")
    guide = (ROOT / GUIDE).read_bytes().replace(b"\r\n", b"\n")
    require(TAG.encode() in guide, "Verify the Windows guide")
    files = {NAME: gui, "ControlRoom.exe": gui, "Bridge.exe": bridge,
             "CaveCodex Hub.ico": mark, GUIDE: guide, "START-HERE.ko.md": guide,
             tools["LINUX"]: inputs.linux.read_bytes()}
    for doc in ("README.md", "CHANGELOG.md", "THIRD_PARTY.md", "docs/CODEX-POOL-OAUTH.ko.md",
                "docs/QUICK-SETUP.ko.md", "docs/V2-WINDOWS.md", "docs/V2-LINUX.md",
                "docs/PERSONAL.md", "docs/V2-PERSONAL.md", "docs/V2-TRANSPORT.md",
                "docs/V2-RELEASE.md", "docs/POD-CONNECTIVITY.ko.md", "docs/KEEP-CONNECTIONS.ko.md",
                "docs/POD-UPDATES.ko.md"):
        files[doc] = (ROOT / doc).read_bytes().replace(b"\r\n", b"\n")
    if inputs.pod_patch:
        with ZipFile(patch, "x") as overlay:
            for name, data in sorted(files.items()):
                include_file(overlay, name, data)
        with ZipFile(patch) as overlay:
            require(hashes(overlay) == {n: sha256(b).hexdigest() for n, b in files.items()},
                    "Patch mismatch")
        print(patch.name, digest(patch))
        return
    with ZipFile(inputs.base) as base:
        prior = hashes(base)
        require(prior["server.oci.tar"] == tools["IMAGE_SHA"] and
                prior[tools["LINUX"]] == linux["PREVIOUS"], "Unexpected server files")
        require(all(prior[k] == v for k, v in tools["CLI"].items()), "Unexpected platform archives")
        expected = prior | {n: sha256(b).hexdigest() for n, b in files.items()}
        folder.mkdir()
        with ZipFile(full, "x") as archive, ZipFile(patch, "x") as overlay:
            for name in sorted(expected):
                safe_name(name)
                path = folder / name
                require(path.resolve().is_relative_to(folder), name)
                path.parent.mkdir(parents=True, exist_ok=True)
                with path.open("xb") as dest:
                    if name in files:
                        dest.write(files[name])
                    else:
                        with base.open(name) as original:
                            shutil.copyfileobj(original, dest, 1024**2)
                require(digest(path) == expected[name], name)
                include_file(archive, name, path)
                if name in files:
                    include_file(overlay, name, files[name])
    with ZipFile(full) as archive, ZipFile(patch) as overlay:
        checks = hashes(overlay)
        require(hashes(archive) == expected == prior | checks and checks.keys() == files.keys(),
                "Patch and full ZIP content mismatch")
        dashboards = {k: v for k, v in prior.items() if k.startswith("dashboard/")}
        require(len(dashboards) == 4 and not set(dashboards).intersection(checks),
                "Dashboard files must remain unchanged")
        require(all(digest(folder / k) == v for k, v in dashboards.items()), "Dashboard mismatch")
        for other in inputs.verify_base:
            with ZipFile(other) as older:
                require(hashes(older) | checks == expected, "Patch mismatch: " + other.name)
    with sums.open("x", encoding="utf8", newline="\n") as f:
        for file in (full, patch, folder / NAME, folder / "ControlRoom.exe",
                     folder / "Bridge.exe", folder / "CaveCodex Hub.ico"):
            print(digest(file), file.relative_to(out).as_posix(), sep="  ", file=f)
    print("Verified", len(expected), "full files and", len(files), "patch files")
    print("Windows ZIP", full.stat().st_size, "patch", patch.stat().st_size)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--pod-patch", action="store_true", help="Ship changed files for Alpha.14")
    parser.add_argument("--base", type=Path)
    for option in ("bin", "linux", "output"):
        parser.add_argument("--" + option, type=Path, required=True)
    parser.add_argument("--verify-base", action="append", default=[], type=Path)
    build(parser.parse_args())
