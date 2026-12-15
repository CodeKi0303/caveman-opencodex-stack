"""Build the offline personal-model release on Windows from the pinned v2 bundle.
Run from the workspace root after compiling the two Linux MUSL programs.
Use 'prepare' before the Windows build, 'finish' afterwards.
"""
import argparse, gzip, hashlib, io, json, os, re, shutil, sys, tarfile, zipfile
from pathlib import Path

BASE = Path("../Caveman-v2-Device-Windows.zip")
OUT = Path("../Caveman-v2-Personal")
ARCHIVE = Path("../Caveman-v2-Personal-Windows.zip")
BUILD = Path("target/x86_64-unknown-linux-musl/release")
LINUX = "caveman-linux-x86_64.tar.gz"
IMAGE = "server.oci.tar"
TAG = "localhost/caveman-stack:v2-personal"
DOC = "docs/V2-PERSONAL.md"
TIMESTAMP = "2026-12-13T15:45:00Z"

def sha(data):
    return hashlib.sha256(data).hexdigest()

def digest(path):
    with Path(path).open("rb") as fp:
        return hashlib.file_digest(fp, "sha256").hexdigest()

def require(condition, message="Package verification failed"):
    if not condition:
        raise RuntimeError(message)

def blob(item):
    return "blobs/" + item["digest"].replace(":","/")

def write_entry(tar, name, data, mode=0o644):
    node = tarfile.TarInfo(name)
    node.size = len(data)
    node.mode = mode
    tar.addfile(node, io.BytesIO(data))

def json_bytes(data):
    return json.dumps(data, separators=(",",":"), sort_keys=True, ensure_ascii=False).encode()

def pack_image(source=None, expected_sha="6b44569dc57c35f4b3bc91b56d94d1f492f4eba96cc8725ff4dcc8946455de3e", expected_id="f7977275c58293772e418c89fd06b82abb778e615a98351f064c605919141e03", version="v2-personal", extra_files=()):
    source = source or IMAGE
    require(digest(source) == expected_sha)
    program = (BUILD/"caveman-gateway").read_bytes()
    require(program[:4] == b"\x7fELF")
    buffer = io.BytesIO()
    with tarfile.open(fileobj=buffer, mode="w", format=tarfile.USTAR_FORMAT) as layer:
        write_entry(layer,"app/caveman-gateway",program,0o755)
        for name,contents,mode in extra_files:
            require(name in {"app/caveman-supervisor","app/package.json","app/package-lock.json"})
            write_entry(layer,name,contents,mode)
    plain = buffer.getvalue()
    packed = gzip.compress(plain, compresslevel=9, mtime=0)
    stage = OUT/(IMAGE+".part")
    with tarfile.open(source) as src,tarfile.open(stage,"w",format=tarfile.USTAR_FORMAT) as dst:
        idx = json.load(src.extractfile("index.json"))
        ref = idx["manifests"][0]
        manifest = json.load(src.extractfile(blob(ref)))
        conf = json.load(src.extractfile(blob(manifest["config"])))
        require(len(idx["manifests"])==1 and conf["os"]=="linux" and conf["architecture"]=="amd64")
        require(manifest["config"]["digest"]=="sha256:"+expected_id)
        keep = {blob(x) for x in manifest["layers"]} | {"oci-layout"}
        for item in src:
            if item.name in keep:
                require(item.isfile())
                dst.addfile(item,src.extractfile(item))
        def add(item, data):
            item.update(size=len(data),digest="sha256:"+sha(data))
            write_entry(dst,blob(item),data)
        descriptor = {"mediaType":"application/vnd.oci.image.layer.v1.tar+gzip"}
        add(descriptor,packed)
        manifest["layers"].append(descriptor)
        conf["rootfs"]["diff_ids"].append("sha256:"+sha(plain))
        conf["created"]=TIMESTAMP
        if extra_files:
            conf.setdefault("config",{}).setdefault("Labels",{})["org.opencontainers.image.version"]=version
        conf["history"].append({"created":TIMESTAMP,"created_by":"COPY server runtime and package manifests /app/" if extra_files else "COPY caveman-gateway /app/caveman-gateway"})
        add(manifest["config"],json_bytes(conf))
        manifest["annotations"]["org.opencontainers.image.created"] = TIMESTAMP
        manifest["annotations"]["org.opencontainers.image.version"] = version
        add(ref,json_bytes(manifest))
        ref["annotations"]["org.opencontainers.image.ref.name"]=TAG
        write_entry(dst,"index.json",json_bytes(idx))
    with tarfile.open(stage) as verify:
        for obj in [ref,manifest["config"],*manifest["layers"]]:
            stream = verify.extractfile(blob(obj))
            require(verify.getmember(blob(obj)).size == obj["size"])
            require(hashlib.file_digest(stream,"sha256").hexdigest() == obj["digest"].split(":")[1])
        with tarfile.open(fileobj=verify.extractfile(blob(descriptor)), mode="r:gz") as layer:
            require(layer.extractfile("app/caveman-gateway").read()==program)
            for name,contents,mode in extra_files:
                require(layer.getmember(name).mode == mode and layer.extractfile(name).read()==contents)
    stage.replace(OUT/IMAGE)
    return manifest["config"]["digest"].split(":")[1]

def pack_linux():
    require(digest(LINUX)=="6641c5b2408cfc3792bc50f305ed3889db65f1a366bc5bad06d50b0ad667eb24")
    stage=OUT/(LINUX+".part")
    client=(BUILD/"caveman-client").read_bytes()
    tool=(BUILD/"cavectl").read_bytes()
    require(client.startswith(b"\x7fELF") and tool.startswith(b"\x7fELF"))
    with tarfile.open(LINUX) as src, stage.open("wb") as fh, gzip.GzipFile(filename="",mode="wb",mtime=0,fileobj=fh) as gz, tarfile.open(fileobj=gz,mode="w|") as dst:
        for m in src:
            require(m.isfile())
            data=src.extractfile(m).read()
            if m.name=="bin/caveman-client":
                data=client
            elif m.name=="bin/cavectl":
                data=tool
            elif m.name in ("README.md","docs/V2-WINDOWS.md","scripts/v2/install-linux.sh"):
                data=Path(m.name).read_bytes()
                if m.name.endswith(".sh"):
                    data=data.replace(b"\r\n",b"\n")
            write_entry(dst,m.name,data,m.mode)
        write_entry(dst,DOC,Path(DOC).read_bytes())
    with tarfile.open(stage) as verify:
        require(verify.extractfile("bin/caveman-client").read()==client)
        require(verify.getmember("bin/caveman-client").mode & 0o111)
        require(verify.extractfile("bin/cavectl").read()==tool)
    stage.replace(OUT/LINUX)
    return sha(client)

def constants(file, values):
    src = Path("crates/windows/src") / file
    updated=src.read_text(encoding="utf-8")
    for pattern,value in values:
        updated,n=re.subn(pattern,lambda m:m[1]+str(value),updated)
        require(n==1, "Invalid constant pattern")
    src.write_text(updated,encoding="utf-8",newline="\n")

def prepare():
    OUT.mkdir(exist_ok=True)
    require(not OUT.is_symlink() and not OUT.is_junction())
    image_id=pack_image()
    client=pack_linux()
    constants("image.rs",[
        (r'(const ARCHIVE_SHA256: &str = ")[a-f0-9]{64}',digest(OUT/IMAGE)),
        (r'(const ARCHIVE_SIZE: u64 = )[0-9_]+',f'{(OUT/IMAGE).stat().st_size:_}'),
        (r'(?m)^(expected=)[a-f0-9]{64}',image_id)])
    constants("bootstrap.rs",[
        (r'(const CAVECTL_SHA256: &str = ")[a-f0-9]{64}',digest(BUILD/"cavectl")),
        (r'(const SHA256: &str = ")[a-f0-9]{64}',digest(OUT/LINUX)),
        (r'(const ISSUER_SHA256: &str = ")[a-f0-9]{64}',client)])
    print("image_id="+image_id)
    for path in [IMAGE,LINUX]:
        print(path+" sha256="+digest(OUT/path))

def finish():
    require(digest(BASE)=="981058f6fcaa116cf3187329342d6c80538fa0b2946d9badab8024709ed0bbba")
    stage=ARCHIVE.with_suffix(".zip.part")
    with zipfile.ZipFile(BASE) as original,zipfile.ZipFile(stage,"w",compression=zipfile.ZIP_DEFLATED,compresslevel=6) as out:
        names=original.namelist()+[DOC]
        for name in names:
            require(not Path(name).is_absolute() and ".." not in Path(name).parts)
            path=OUT/name
            require(path.resolve().is_relative_to(OUT.resolve()) and not path.is_symlink())
            path.parent.mkdir(parents=True,exist_ok=True)
            if name in [IMAGE,LINUX]:
                src=Path("crates/windows/src")/("image.rs" if name==IMAGE else "bootstrap.rs")
                require(digest(path) in src.read_text(encoding="utf-8"))
            elif name in ["Bridge.exe","ControlRoom.exe","caveman-client.exe"]:
                shutil.copyfile(Path("target/release")/name,path)
            elif name in [DOC,"README.md","docs/V2-WINDOWS.md"]:
                shutil.copyfile(name,path)
            else:
                path.write_bytes(original.read(name))
            out.write(path,arcname=name,compress_type=zipfile.ZIP_STORED if name in [IMAGE,LINUX] else zipfile.ZIP_DEFLATED)
    with zipfile.ZipFile(stage) as read:
        require(set(read.namelist())==set(names) and read.testzip() is None)
        for name in names:
            with read.open(name) as f:
                require(hashlib.file_digest(f,"sha256").hexdigest()==digest(OUT/name))
    stage.replace(ARCHIVE)
    print("entries="+str(len(names))+" sha256="+digest(ARCHIVE))

if __name__=="__main__":
    command=argparse.ArgumentParser()
    command.add_argument("phase",choices=["prepare","finish"])
    (prepare if command.parse_args().phase=="prepare" else finish)()
