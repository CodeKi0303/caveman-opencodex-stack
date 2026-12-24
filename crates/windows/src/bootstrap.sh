#!/usr/bin/env bash
# Inspect emits only a small machine-readable record. Installer output is kept off the wire.
set -euo pipefail
umask 077
export PATH=/usr/sbin:/usr/bin:/sbin:/bin LC_ALL=C
mode=${1:-inspect}
owner=${2:-}
digest=${3:-}
tool_digest=${4:-}
issuer_digest=${5:-}
legacy_digest=8b1f2b2588898dd83c6ef14dc60244a2db1e91039392126453ab1f5a468da83b
previous_digest=4db0884a044b7ce39cc4bc16f43b383da78b27f53016fb171b875a61bf0b31da
alpha14_issuer=f75ffbd56d9b9fdfd0ce70c1cc2f230bb8607c377c191c2ce761ad805cfffccc
legacy_issuer() {
    [[ $1 != "$issuer_digest" && ( $1 == "$legacy_digest" || $1 == "$previous_digest" || $1 == "$alpha14_issuer" ) ]]
}
old_control=16c9c6b39e5985db7afb3cdaeb424d88df8dae07910673c8b44f00286d4bd9a9
personal_control=088afc912d773ae215c741b3ef547868578de36fd6b7bfff498cb2f4c741b87d
deletion_control=0dc373a2a9f6c3c7722b0ae03a919ea7ee600ef9a2c37b5b186b995e64b81a1c
remote_control=8c0a27bfd7df0b7021e2de609b1a80e7ffc07fa70be8f79f5c1c98f55173bd99
previous_probe_control=9db4bdeb64659f08137ee474041b5abe125217fbc30ea351a128f221932a0637
alpha1_control=789f8b0f182b6d7f9da88301904bc9f63ce13388440289442e774a039b0ac988
alpha2_control=b8871913b35303251e1c3a8452103b9ae10d15923f51103dcb865dfd314ac0c8
alpha3_control=8003aa0341a4c3a33a7a478cf10863bcce54a8a62dcdd8b9d22f97ce87079411
alpha4_control=e56cdb1b7bd6b60f7de7753202fd1d80f1d6b8fce925ad77f32822882aef65e7
personal1_control=a44e7608c7dcc5ceb42c685d37a1c9927305ab6cb39f6741787ee0a97cc5aaf6
alpha6_control=491a5a9ceabc6f7a5eff8e8cd37c56711337a48f7722c40f6421b229af29bb3a
oauth1_control=515f936abde0fbd41ab5175d6aa9c9dea62fdd4cca4221db5b015a33dae220d8
preserve1_control=eb80402e731a8e57b1557e038f1da7787b37814c30715dab0a24b4d826a5e0fb
network1_control=07d4602ac33fd53e8b8b6d2626da1efe3252ab563e92000e77b271921e128763
alpha10_control=07974e5edbe84f42d74ed34b009767d06e50f864b6aa492c7eb303af4ad00229
alpha11_control=de3565efd20e06bc5148b66c6cfe90c3b9a15a7a52d6884ac121251225925b84
pod_update_control=1c7b2232851780ef0579a5f77b2033417ff4fa97c23240c9228aa7aa2750aa63
alpha12_control=f8e21fd5f189b829a229b6a6d298f14a2bc0619f8ea44a86196fffbbf1b43d10
recognized_control() { [[ $1 == "$alpha12_control" || $1 == "$pod_update_control" || $1 == "$alpha11_control" || $1 == "$alpha10_control" || $1 == "$network1_control" || $1 == "$preserve1_control" || $1 == "$oauth1_control" || $1 == "$alpha6_control" || $1 == "$personal1_control" || $1 == "$alpha4_control" || $1 == "$alpha3_control" || $1 == "$alpha1_control" || $1 == "$alpha2_control" || $1 == "$previous_probe_control" || $1 == "$old_control" || $1 == "$personal_control" || $1 == "$deletion_control" || $1 == "$remote_control" || $1 == "${tool_digest,,}" ]]; }
case "$mode" in inspect|install|issuer|controller|maintenance) ;; *) exit 2 ;; esac
fail() { printf 'CAVE2_ERROR|%s\n' "$1"; exit 1; }
caller=$(id -un) || fail invalid_owner
[[ -z $owner || $owner == "$caller" ]] || fail wrong_owner
owner=$caller
[[ $owner =~ ^[a-z_][a-z0-9_-]{0,31}$ ]] || fail invalid_owner
entry=$(getent passwd "$owner") || fail invalid_owner
IFS=: read -r _ _ owner_uid _ _ owner_home _ <<<"$entry"
[[ $owner_uid == "$EUID" ]] || fail invalid_owner
[[ $owner_home = /* && $owner_home == "${HOME:-}" && -d $owner_home && -O $owner_home &&
    $owner_home != *'|'* && $owner_home != *$'\r'* && $owner_home != *$'\n'* ]] || fail home
if (( EUID == 0 )); then
    [[ $owner == root && $owner_home == /root && ${SUDO_USER:-root} == root ]] || fail home
    for path in /root /root/.local /root/.local/bin /etc/containers /etc/containers/systemd; do
        if [[ -e $path || -L $path ]]; then
            [[ -d $path && -O $path && ! -L $path ]] || fail home
            permissions=$(stat -c %a -- "$path") || fail home
            # Some SSH images create root:root ~/.local/bin as 0775 behind
            # a private /root. No other account can traverse that ancestor.
            if (( (8#$permissions & 0022) != 0 )); then
                [[ $path == /root/.local/bin && $(stat -c %g -- "$path") == 0 &&
                   $(stat -c %a /root) == 700 && $permissions == 775 ]] || fail home
            fi
        fi
    done
    unset XDG_RUNTIME_DIR DBUS_SESSION_BUS_ADDRESS DBUS_SYSTEM_BUS_ADDRESS
else
    minimum=$(awk '$1=="UID_MIN" { print $2; exit }' /etc/login.defs)
    (( EUID >= ${minimum:-1000} && EUID < 65534 )) || fail invalid_owner
    export XDG_RUNTIME_DIR="/run/user/$owner_uid"
    export DBUS_SESSION_BUS_ADDRESS="unix:path=$XDG_RUNTIME_DIR/bus"
fi
cd -- "$owner_home" || fail home

# Host checks do not install, start or change services. Inventory is queried
# only after the signed-in account's prerequisites have all passed.
[[ -r /etc/os-release ]] || fail os
. /etc/os-release
case "${ID:-}:${VERSION_ID:-}" in
    ubuntu:24.04|ubuntu:26.04|debian:13|debian:13.[0-9]*) ;;
    *) fail os ;;
esac
[[ $(uname -sm) == 'Linux x86_64' ]] || fail arch
[[ -d /run/systemd/system ]] || fail systemd
required=(ca-certificates podman curl openssl)
if (( EUID == 0 )); then
    required+=(netavark aardvark-dns iptables)
else
    required+=(slirp4netns uidmap fuse-overlayfs dbus-user-session)
fi
missing=()
for pkg in "${required[@]}"; do
    if [[ $(dpkg-query -W -f='${db:Status-Status}' "$pkg" 2>/dev/null || :) != installed ]]; then
        missing+=("$pkg")
    fi
done
quadlet() {
    if (( EUID == 0 )); then
        [[ -x /usr/lib/systemd/system-generators/podman-system-generator ||
           -x /lib/systemd/system-generators/podman-system-generator ]]
    else
        [[ -x /usr/lib/systemd/user-generators/podman-user-generator ||
           -x /usr/libexec/podman/quadlet ]]
    fi
}
mapping() {
    # ok, missing, or conflict. Never enlarge, remove, or reuse another account's range.
    [[ -e $1 ]] || { printf missing; return; }
    awk -F: -v user="$owner" -v uid="$owner_uid" '
        NF==0 || /^#/ { next }
        NF!=3 || $2 !~ /^[0-9]+$/ || $3 !~ /^[0-9]+$/ || $3==0 { bad=1; next }
        { n++; start[n]=$2+0; end[n]=$2+$3-1
          mine[n]=($1==user || $1==uid); if (mine[n] && $3>=65536) enough=1 }
        END { for(i=1;i<=n;i++) if(mine[i]) for(j=1;j<=n;j++)
                if(i!=j && start[i]<=end[j] && start[j]<=end[i]) bad=1
              print bad ? "conflict" : (enough ? "ok" : "missing") }' "$1"
}
linger() { [[ $(loginctl show-user "$owner" -p Linger --value 2>/dev/null) == yes ]]; }
session() {
    [[ -S /run/user/$owner_uid/bus ]] && systemctl is-active --quiet "user@$owner_uid.service"
}
checks() {
    local issues=() tool
    if (( ${#missing[@]} )); then issues+=("${missing[@]}"); fi
    quadlet || issues+=(quadlet)
    if (( EUID != 0 )); then
        [[ $(mapping /etc/subuid) == ok ]] || issues+=(subuid)
        [[ $(mapping /etc/subgid) == ok ]] || issues+=(subgid)
        session || issues+=(session)
        linger || issues+=(linger)
    fi
    local path
    for tool in cavectl caveman-client; do
        path=$owner_home/.local/bin/$tool
        if [[ ! -f $path || ! -x $path || -L $path || ! -O $path ]]; then
            issues+=("$tool")
        elif [[ $tool == caveman-client ]] &&
             legacy_issuer "$(sha256sum <"$path" | cut -d' ' -f1)"; then
            printf 'CAVE2_ISSUER|legacy\n'
        elif [[ $tool == cavectl ]]; then
            local installed
            installed=$(sha256sum <"$path" | cut -d' ' -f1)
            if [[ $owner_uid == 0 ]] && ! recognized_control "$installed"; then
                issues+=(cavectl)
            # Existing Alpha.7–10 personal Pods use this ZIP's verified
            # temporary network tool. Their installed CLI can stay in place.
            elif [[ $installed != "${tool_digest,,}" && ( $owner_uid == 0 || $installed != "$network1_control" && $installed != "$alpha10_control" ) ]]; then
                printf 'CAVE2_CONTROL|legacy\n'
            fi
        fi
    done
    local IFS=,
    printf 'CAVE2_HOST|%s|%s|%s|%s|%s\n' "$owner" "$ID" "$VERSION_ID" "${issues[*]}" "$owner_home"
    local server_ip rows
    IFS=' ' read -r _ _ server_ip _ <<<"${SSH_CONNECTION:-}"
    if [[ ${server_ip:-} =~ ^[0-9.]+$ ]]; then printf 'CAVE2_LAN|%s\n' "$server_ip"; fi
    # Keep this in the same SSH session, so a password login is prompted only
    # once for the check and list. Missing/invalid results never mean zero Pods.
    if (( ${#issues[@]} == 0 )); then
        if rows=$("$owner_home/.local/bin/cavectl" list --json </dev/null 2>/dev/null); then
            printf 'CAVE2_PODS|%s\n' "$rows"
        else
            printf 'CAVE2_LIST_FAILED\n'
        fi
    fi
}
if [[ $mode == inspect ]]; then checks; exit 0; fi

# Only public CA data and a credential-free address may precede an archive.
# Keep proxy values out of the SSH command line and the installed tool environment.
manual_proxy=
ca_wire=
if [[ $mode == maintenance && ${6:-} == network && ${13:-} == apply-ca ]]; then
    IFS= read -r -n 513 manual_proxy || fail command
    (( ${#manual_proxy} <= 512 && (EUID != 0 || ${#manual_proxy} == 0) )) || fail command
    IFS= read -r -n 174765 ca_wire || fail command
    [[ -n $ca_wire && ${#ca_wire} -le 174764 && $ca_wire =~ ^[A-Za-z0-9+/=]+$ ]] || fail command
elif [[ $mode == maintenance && ${6:-} == network && ${13:-} == set-proxy ]]; then
    (( EUID != 0 )) || fail command
    IFS= read -r -n 513 manual_proxy || fail command
    (( ${#manual_proxy} >= 1 && ${#manual_proxy} <= 512 )) || fail command
fi
# Validate the complete upload before changing host packages or services.
[[ $digest =~ ^[0-9a-f]{64}$ ]] || fail checksum
if (( EUID == 0 )); then
    [[ $tool_digest =~ ^[0-9a-fA-F]{64}$ ]] || fail checksum
fi
archive=$(mktemp /tmp/caveman-linux.XXXXXXXX)
trap 'rm -f -- "$archive"' EXIT
cat >"$archive"
[[ $(sha256sum <"$archive" | cut -d' ' -f1) == "$digest" ]] || fail checksum

dir=$(mktemp -d /tmp/caveman-tools.XXXXXXXX) || fail installer
trap 'rm -f -- "$archive"; rm -rf -- "$dir"' EXIT
env -i PATH="$PATH" tar -xzf "$archive" --no-same-owner -C "$dir" >/dev/null 2>&1 || fail installer
release=$dir
if [[ -d $dir/caveman-linux-x86_64 ]]; then release=$dir/caveman-linux-x86_64; fi
[[ $issuer_digest =~ ^[0-9a-f]{64}$ && -f $release/bin/caveman-client && ! -L $release/bin/caveman-client &&
   $(sha256sum <"$release/bin/caveman-client" | cut -d' ' -f1) == "$issuer_digest" ]] || fail checksum
environment=(PATH="$PATH" HOME="$owner_home" USER="$owner" LOGNAME="$owner")
if (( EUID == 0 )); then
    # Require the exact root-capable binary shipped with this version.
    [[ -f $release/bin/cavectl && ! -L $release/bin/cavectl &&
       $(sha256sum <"$release/bin/cavectl" | cut -d' ' -f1) == "${tool_digest,,}" ]] || fail checksum
else
    environment+=(XDG_RUNTIME_DIR="$XDG_RUNTIME_DIR" DBUS_SESSION_BUS_ADDRESS="$DBUS_SESSION_BUS_ADDRESS")
fi
if [[ $mode == maintenance ]]; then
    # An old server install may still treat the daemon's socket as user data.
    # Use the verified release for one operation, including network checks.
    # No package installation or persistent tool replacement is performed.
    shift 5
    if [[ $# == 1 && $1 == list ]]; then
        [[ -x $release/bin/cavectl && ! -L $release/bin/cavectl &&
            $(sha256sum <"$release/bin/cavectl" | cut -d' ' -f1) == "${tool_digest,,}" ]] || fail checksum
        env -i "${environment[@]}" "$release/bin/cavectl" list --json </dev/null
        exit 0
    fi
    [[ ${2:-} =~ ^[a-z][a-z0-9-]{0,30}$ ]] || fail command
    if [[ ${1:-} == update ]]; then
        [[ $2 != *- && (
           ( $# == 5 && ( $3 == --check || $3 == --latest ) &&
             $4 == --fingerprint && $5 =~ ^[a-fA-F0-9]{64}$ ) ||
           ( $# == 6 && $3 == --image && $4 =~ ^[[:alnum:]][[:alnum:]_./:@-]*$ &&
             $5 == --fingerprint && $6 =~ ^[a-fA-F0-9]{64}$ )
        ) ]] || fail command
    elif [[ ${1:-} == rollback ]]; then
        [[ ( $# == 4 && $3 == --fingerprint && $4 =~ ^[a-fA-F0-9]{64}$ ) ||
           ( $# == 5 && $3 == --image-only && $4 == --fingerprint && $5 =~ ^[a-fA-F0-9]{64}$ ) ]] || fail command
    elif [[ ${1:-} == delete ]]; then
        [[ ( $# == 6 || ( $# == 7 && ${7:-} == --remove-image ) ) &&
           $3 == --confirm && $4 == "$2" && $5 == --fingerprint &&
           $6 =~ ^[a-fA-F0-9]{64}$ && $2 != *- ]] || fail command
    elif [[ ${1:-} == network ]]; then
        [[ ( $# == 8 || $# == 9 ) && $2 != *- && $3 =~ ^[a-fA-F0-9]{64}$ &&
           $4 =~ ^[0-9.]{7,15}$ && $5 =~ ^[0-9]{4,5}$ && $6 =~ ^(0|[0-9]{4,5})$ &&
           $7 =~ ^[0-9.]{7,15}$ ]] || fail command
        case "$8" in
            check) [[ $# == 8 ]] || fail command ;;
            apply-ca|remove-ca) [[ $# == 9 && $9 =~ ^[a-f0-9]{64}$ ]] || fail command ;;
            use-proxy|set-proxy|undo-proxy) [[ $# == 9 && $EUID != 0 && $9 =~ ^[a-f0-9]{64}$ ]] || fail command ;;
            allow-gateway|allow-admin|allow-both|revoke) [[ $# == 8 && $EUID == 0 ]] || fail command ;;
            allow-outbound|enable-outbound-auto|disable-outbound-auto|revoke-outbound) [[ $# == 9 && $EUID == 0 && $9 =~ ^[a-f0-9]{64}$ ]] || fail command ;;
            begin-probe|end-probe) [[ $# == 9 && $9 =~ ^[a-f0-9]{64}$ ]] || fail command ;;
            *) fail command ;;
        esac
        environment+=("SSH_CONNECTION=${SSH_CONNECTION:-}")
    else
        [[ $# == 2 && ${1:-} == status ]] || fail command
    fi
    [[ -x $release/bin/cavectl && ! -L $release/bin/cavectl &&
        $(sha256sum <"$release/bin/cavectl" | cut -d' ' -f1) == "${tool_digest,,}" ]] || fail checksum
    if [[ $1 == network && ( $8 == apply-ca || $8 == remove-ca || ( $EUID != 0 && $8 =~ ^(check|use-proxy|set-proxy|undo-proxy)$ ) ) ]]; then
        hint=
        if (( EUID != 0 )); then hint=${https_proxy:-${HTTPS_PROXY:-${all_proxy:-${ALL_PROXY:-}}}}; fi
        if [[ $hint == *'@'* ]]; then hint='@'; fi
        if (( ${#hint} > 1024 )); then hint=' '; fi
        printf '%s\0%s\0%s' "$hint" "$manual_proxy" "$ca_wire" | env -i "${environment[@]}" "$release/bin/cavectl" "$@" --proxy-input --json
    else
        env -i "${environment[@]}" "$release/bin/cavectl" "$@" --json </dev/null
    fi
    exit 0
fi
if [[ $mode == controller ]]; then
    # Approved, receipt-checked upgrade for a new installation.
    control=$owner_home/.local/bin/cavectl
    [[ -f $control && -x $control && ! -L $control && -O $control &&
       $tool_digest =~ ^[a-fA-F0-9]{64}$ && -x $release/bin/cavectl &&
       ! -L $release/bin/cavectl &&
       $(sha256sum <"$release/bin/cavectl" | cut -d' ' -f1) == "${tool_digest,,}" ]] || fail controller
    if [[ $(sha256sum <"$control" | cut -d' ' -f1) != "${tool_digest,,}" ]]; then
        env -i "${environment[@]}" bash "$release/scripts/v2/install-linux.sh" --server --control-only </dev/null >/dev/null 2>&1 || fail controller
    fi
    [[ $(sha256sum <"$control" | cut -d' ' -f1) == "${tool_digest,,}" ]] || fail controller
    checks
    exit 0
fi
if [[ $mode == issuer ]]; then
    # This path may update only the installed issuer and its managed receipt.
    # Never run package, systemd, Pod, login or bridge setup here.
    issuer=$owner_home/.local/bin/caveman-client
    [[ -f $issuer && -x $issuer && ! -L $issuer && -O $issuer ]] || fail issuer
    current=$(sha256sum <"$issuer" | cut -d' ' -f1)
    if legacy_issuer "$current"; then
        env -i "${environment[@]}" bash "$release/scripts/v2/install-linux.sh" --server --issuer-only \
            </dev/null >/dev/null 2>&1 || fail issuer
    fi
    [[ $(sha256sum <"$issuer" | cut -d' ' -f1) == "$issuer_digest" ]] || fail issuer
    checks
    exit 0
fi
if (( ${#missing[@]} )); then
    elevate=()
    if (( EUID != 0 )); then elevate=(sudo -n); fi
    "${elevate[@]}" env DEBIAN_FRONTEND=noninteractive apt-get update -qq </dev/null >/dev/null 2>&1 || fail apt_update
    "${elevate[@]}" env DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
        "${missing[@]}" </dev/null >/dev/null 2>&1 || fail apt_install
fi
quadlet || fail quadlet
if (( EUID != 0 )); then
    [[ $(mapping /etc/subuid) == ok && $(mapping /etc/subgid) == ok ]] || fail subids
    if ! linger; then
        loginctl --no-ask-password enable-linger "$owner" </dev/null >/dev/null 2>&1 || fail linger
    fi
    if [[ ! -S $XDG_RUNTIME_DIR/bus && -S $XDG_RUNTIME_DIR/systemd/private ]]; then
        # The user manager may predate the installation of dbus-user-session.
        systemctl --user daemon-reload </dev/null >/dev/null 2>&1 || fail session
        systemctl --user start dbus.socket </dev/null >/dev/null 2>&1 || fail session
    fi
    for _ in {1..20}; do session && break; sleep 0.25; done
    session || fail session
fi

env -i "${environment[@]}" bash "$release/scripts/v2/install-linux.sh" --server \
    </dev/null >/dev/null 2>&1 || fail installer
missing=()
checks
