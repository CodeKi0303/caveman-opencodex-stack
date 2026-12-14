#!/usr/bin/env bash
# Install the v2 tools in the invoking user's home. No legacy service changes.
set -euo pipefail
umask 077
if (( EUID == 0 )); then
    export PATH=/usr/sbin:/usr/bin:/sbin:/bin
    unset XDG_RUNTIME_DIR DBUS_SESSION_BUS_ADDRESS DBUS_SYSTEM_BUS_ADDRESS
fi

usage() {
    cat <<'USAGE'
Usage: install-linux.sh --server|--client|--both [options]
  --server         Install cavectl and caveman-client for issuance (root uses system Quadlets)
  --client         Install caveman-client only
  --both           Install both roles
  --issuer-only    With --server, update only a previously managed device issuer
  --control-only   With --server, update only a previously managed cavectl
  --check          Run read-only preflight, never install or start anything
  --from-source    Build from this Git checkout using cargo --locked
  --enable-bridge  Install and enable the user bridge after importing a profile
  --enable-linger  Let the server user's systemd services run after logout
USAGE
}
fail() { printf 'Error: %s\n' "$*" >&2; exit 1; }
safe_root_directory() {
    local path=$1 mode
    [[ ! -L $path && -d $path && -O $path ]] || fail "unsafe root directory: $path"
    mode=$(stat -c %a -- "$path")
    if (( (8#$mode & 0022) != 0 )); then
        # Group-write on this one root:root directory is inaccessible
        # through a private /root. Never chmod a pre-existing directory.
        [[ $path == /root/.local/bin && $(stat -c %g -- "$path") == 0 &&
           $(stat -c %a /root) == 700 && $mode == 775 ]] ||
            fail "directory is writable by another user: $path"
    fi
}
role=
check=0
source_build=0
only=
bridge=0
linger=0
for arg in "$@"; do
    case "$arg" in
        --help|-h) usage; exit 0 ;;
        --server|--client|--both)
            [[ -z $role ]] || fail "select one role"
            role=${arg#--} ;;
        --check) check=1 ;;
        --issuer-only) [[ -z $only ]] || fail 'select one tool'; only=caveman-client ;;
        --control-only) [[ -z $only ]] || fail 'select one tool'; only=cavectl ;;
        --from-source) source_build=1 ;;
        --enable-bridge) bridge=1 ;;
        --enable-linger) linger=1 ;;
        *) fail "unknown option $arg" ;;
    esac
done
[[ -n $role ]] || { usage; exit 2; }
if [[ -n $only ]]; then
    [[ $role == server && $bridge == 0 && $linger == 0 && $source_build == 0 ]] ||
        fail 'a single tool update requires a binary --server release with no other changes'
fi
[[ $role != server || $bridge == 0 ]] || fail "--enable-bridge requires --client or --both"
[[ $role != client || $linger == 0 ]] || fail "--enable-linger requires --server or --both"
if (( EUID == 0 )); then
    [[ $role == server ]] || fail 'root may only install the --server role'
    [[ $(id -un) == root && ${HOME:-} == /root && ${SUDO_USER:-root} == root ]] ||
        fail 'use a direct root session with HOME=/root or your own regular login'
    safe_root_directory /root
    for path in /root/.local /root/.local/bin /root/.local/share \
                /root/.local/share/caveman /root/.local/share/caveman/installer \
                /etc/containers /etc/containers/systemd; do
        if [[ -e $path || -L $path ]]; then safe_root_directory "$path"; fi
    done
fi
[[ $(uname -sm) == "Linux x86_64" ]] || fail 'requires Linux x86_64'
# shellcheck disable=SC1091
. /etc/os-release
case "$ID:${VERSION_ID%%.*}" in
    ubuntu:24|ubuntu:26) [[ $VERSION_ID == 24.04 || $VERSION_ID == 26.04 ]] || fail 'use an Ubuntu LTS release' ;;
    debian:13) ;;
    *) fail 'supported distributions are Ubuntu 24.04/26.04 or Debian 13' ;;
esac
[[ $HOME = /* && -d $HOME && -O $HOME ]] || fail 'HOME must belong to the invoking user'

here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
repo=$(cd -- "$here/../.." && pwd -P)
tools=(caveman-client)
[[ $role == client ]] || tools+=(cavectl)
bindir=
for dir in "$here/bin" "$here" "$repo/bin" "$repo"; do
    [[ -f $dir/caveman-client ]] || continue
    [[ $role == client || -f $dir/cavectl ]] || continue
    bindir=$dir
    break
done
[[ -n $bindir ]] || source_build=1
if (( source_build )); then
    [[ -z $only ]] || fail 'tool update requires the packaged binary'
    [[ -f $repo/Cargo.toml && -f $repo/Cargo.lock && -f $repo/crates/client/Cargo.toml ]] ||
        fail 'missing Linux release binaries or complete Git source tree'
    command -v cargo >/dev/null && command -v rustc >/dev/null ||
        fail 'source build requires a current stable Rust toolchain, or use the Linux release'
    rust=$(rustc --version | cut -d' ' -f2)
    dpkg --compare-versions "$rust" ge 1.89 || fail 'Rust 1.89 or newer is required'
    bindir=$repo/target/release
fi
out=$HOME/.local/bin
records=$HOME/.local/share/caveman/installer
if [[ -n $only ]]; then
    for dir in "$HOME/.local" "$out" "$HOME/.local/share" "$HOME/.local/share/caveman" "$records"; do
        [[ -d $dir && -O $dir && ! -L $dir ]] || fail 'unsafe tool directory'
    done
    # Serialize tool updates with a directory lock. No persistent lock file.
    exec 9<"$records"
    flock -n 9 || fail 'another tool update is active'
    dest=$out/$only
    receipt=$records/$only.sha256
    for file in "$dest" "$receipt"; do
        [[ -f $file && -O $file && ! -L $file && $(stat -c %h -- "$file") == 1 ]] ||
            fail 'missing or unsafe tool or receipt'
    done
    [[ $(sha256sum < "$dest" | cut -d' ' -f1) == "$(<"$receipt")" ]] ||
        fail 'refusing to update an unmanaged or modified tool'
    source_tool=$bindir/$only
    [[ -x $source_tool && ! -L $source_tool ]] || fail 'invalid packaged tool'
    probe=issue
    [[ $only != cavectl ]] || probe=install
    "$source_tool" "$probe" --help </dev/null >/dev/null || fail 'tool self-check failed'
    if [[ $only == cavectl ]]; then
        "$source_tool" list --json </dev/null >/dev/null ||
            fail 'controller cannot read the existing Pod registry'
    fi
    if (( ! check )); then
        # Prepare both replacements before publishing either. Keep the original
        # available on the same filesystem until the new receipt is in place.
        next_bin='' next_receipt='' prior=''
        cleanup_tool() {
            if [[ -n $prior && -f $prior && ! -L $prior && -n $next_bin && ! -e $next_bin &&
                  -n $next_receipt && -f $next_receipt ]]; then
                mv -fT -- "$prior" "$dest" || return 1
            fi
            for staged in "$next_bin" "$next_receipt" "$prior"; do
                if [[ -n $staged && -f $staged ]]; then rm -f -- "$staged"; fi
            done
        }
        trap cleanup_tool EXIT
        next_bin=$(mktemp "$out/.tool-bin.XXXXXXXX")
        next_receipt=$(mktemp "$records/.tool-record.XXXXXXXX")
        prior=$(mktemp "$out/.tool-backup.XXXXXXXX")
        install -m 0755 "$source_tool" "$next_bin"
        cp -p -- "$dest" "$prior"
        digest=$(sha256sum < "$source_tool" | cut -d' ' -f1)
        [[ $(sha256sum < "$next_bin" | cut -d' ' -f1) == "$digest" ]] || fail 'tool staging failed'
        printf '%s\n' "$digest" > "$next_receipt"
        [[ $(sha256sum < "$prior" | cut -d' ' -f1) == "$(<"$receipt")" ]] || fail 'tool changed'
        mv -fT -- "$next_bin" "$dest"
        mv -fT -- "$next_receipt" "$receipt"
        [[ $(sha256sum < "$dest" | cut -d' ' -f1) == "$(<"$receipt")" ]] || fail 'tool verification failed'
    fi
    exit 0
fi

packages=(ca-certificates)
if [[ $role != client ]]; then
    packages+=(podman curl openssl)
    if (( EUID == 0 )); then
        packages+=(netavark aardvark-dns iptables)
    else
        packages+=(slirp4netns uidmap fuse-overlayfs dbus-user-session)
    fi
fi
(( ! source_build )) || packages+=(build-essential)
(( ! bridge )) || packages+=(dbus-user-session)
missing=()
for package in "${packages[@]}"; do
    [[ $(dpkg-query -W -f='${db:Status-Status}' "$package" 2>/dev/null || true) == installed ]] || missing+=("$package")
done
if (( ${#missing[@]} )); then
    printf 'Missing packages: %s\n' "${missing[*]}" >&2
    (( ! check )) || exit 1
    [[ -t 0 ]] || fail 'install missing packages interactively first'
    read -r -p 'Install the listed OS packages with apt-get? [y/N] ' answer
    [[ $answer == [yY] ]] || fail 'installation cancelled'
    elevate=()
    if (( EUID != 0 )); then elevate=(sudo -n); fi
    "${elevate[@]}" apt-get update
    "${elevate[@]}" apt-get install --no-install-recommends "${missing[@]}"
fi

if (( EUID == 0 )); then
    [[ -x /usr/lib/systemd/system-generators/podman-system-generator ||
       -x /lib/systemd/system-generators/podman-system-generator ]] ||
        fail 'Podman Quadlet system generator is missing'
    [[ -d /run/systemd/system ]] || fail 'systemd is unavailable'
    systemctl --system show-environment >/dev/null 2>&1 ||
        fail 'systemd system manager is unavailable'
elif [[ $role != client ]]; then
    [[ -x /usr/lib/systemd/user-generators/podman-user-generator ||
       -x /usr/libexec/podman/quadlet ]] || fail 'Podman Quadlet user generator is missing'
    for map in /etc/subuid /etc/subgid; do
        awk -F: -v login="$(id -un)" -v uid="$(id -u)" \
            '($1 == login || $1 == uid) && $3 >= 65536 {ok=1} END {exit !ok}' "$map" ||
            fail "ask the host administrator to assign your rootless account an unused range in $map"
    done
fi
if (( EUID != 0 )) && [[ $role != client || $bridge == 1 ]]; then
    systemctl --user show-environment >/dev/null 2>&1 ||
        fail 'no user systemd session, sign in directly as the intended user or enable systemd in WSL'
fi
if (( check )); then
    printf 'Preflight passed for %s (%s %s). Source build: %s\n' "$role" "$ID" "$VERSION_ID" "$source_build"
    exit 0
fi
if (( source_build )); then
    args=()
    for tool in "${tools[@]}"; do args+=(-p "$tool"); done
    cargo build --release --locked --manifest-path "$repo/Cargo.toml" --target-dir "$repo/target" "${args[@]}"
fi

unitdir=$HOME/.config/systemd/user
if (( EUID == 0 )); then
    (umask 022; mkdir -p /etc/containers/systemd)
    safe_root_directory /etc/containers/systemd
fi
mkdir -p "$out" "$records"
[[ -O $out && -O $records && ! -L $out && ! -L $records ]] || fail 'unsafe install directory'
install_one() {
    local src=$1 dest=$2 mode=$3 hash record previous tmp
    [[ -f $src && ! -L $src ]] || fail "missing or linked input file $src"
    hash=$(sha256sum < "$src" | cut -d' ' -f1)
    record=$records/${dest##*/}.sha256
    [[ ! -L $record && ! -L $dest ]] || fail "refusing symlink at $dest or its receipt"
    [[ ! -e $record || ( -f $record && -O $record ) ]] || fail "unsafe receipt: $record"
    if [[ -e $dest ]]; then
        [[ -f $dest && -O $dest ]] || fail "not a user-owned file: $dest"
        previous=$(sha256sum < "$dest" | cut -d' ' -f1)
        [[ $previous != "$hash" ]] || return 0
        [[ -f $record && $(<"$record") == "$previous" ]] || fail "refusing to replace unmanaged or modified $dest"
    fi
    tmp=$(mktemp "${dest}.XXXXXX")
    install -m "$mode" "$src" "$tmp"
    mv -fT -- "$tmp" "$dest"
    printf '%s\n' "$hash" > "$record"
    printf 'Installed %s\n' "$dest"
}
for tool in "${tools[@]}"; do
    install_one "$bindir/$tool" "$out/$tool" 0755
done
if (( EUID != 0 && linger )); then
    loginctl enable-linger "$(id -un)"
fi
if (( bridge )); then
    "$out/caveman-client" status >/dev/null || fail 'import a connection profile before enabling the bridge'
    mkdir -p "$unitdir"
    [[ -O $unitdir && ! -L $unitdir ]] || fail 'unsafe user unit directory'
    install_one "$here/caveman-bridge.service" "$unitdir/caveman-bridge.service" 0644
    systemctl --user daemon-reload
    systemctl --user enable --now caveman-bridge.service
fi
printf 'Ready in %s. Add it to PATH if necessary.\n' "$out"
