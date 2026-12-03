#!/usr/bin/env bash
#
# Measure photo blobs in the SQLCipher vault (#171, ADR-024 D-04).
#
# Runs crates/fond-store/examples/photo_blob_probe.rs once per
# backend x size x mode, each in a fresh process, and prints JSON lines.
#
# Usage:
#   apple/scripts/photo-blob-probe.sh mac        # native macOS
#   apple/scripts/photo-blob-probe.sh sim        # temporary iOS 26 Simulator
#   SIZES="1 5" COUNT=10 apple/scripts/photo-blob-probe.sh mac
#
# The simulator shares the Mac's CPU and memory: its numbers compare backends
# and modes, they are not iPhone limits. Device numbers need a signed build (#218).

set -euo pipefail

where="${1:?usage: $0 mac|sim}"
SIZES="${SIZES:-1 5 10}"
COUNT="${COUNT:-20}"
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd)"
TARGET_DIR="${CARGO_TARGET_DIR:-${REPO_ROOT}/target}"

# shellcheck source=SCRIPTDIR/sqlcipher-env.sh
source "${SCRIPT_DIR}/sqlcipher-env.sh"
export IPHONEOS_DEPLOYMENT_TARGET="${IOS_MIN:-26.0}"
export MACOSX_DEPLOYMENT_TARGET="${MACOS_MIN:-26.0}"

udid=""
work="$(mktemp -d "${TMPDIR:-/tmp}/fond-photo-probe.XXXXXX")"
cleanup() {
  rm -rf "${work}"
  if [[ -n "${udid}" ]]; then
    xcrun simctl shutdown "${udid}" >/dev/null 2>&1 || true
    xcrun simctl delete "${udid}" >/dev/null 2>&1 || true
  fi
}
trap cleanup EXIT

build=(cargo build -q --release -p fond-store --features sqlcipher --example photo_blob_probe)
case "${where}" in
  mac)
    ( cd "${REPO_ROOT}" && "${build[@]}" )
    bin="${TARGET_DIR}/release/examples/photo_blob_probe"
    run() { "${bin}" "$@"; }
    ;;
  sim)
    ( cd "${REPO_ROOT}" && "${build[@]}" --target aarch64-apple-ios-sim )
    bin="${TARGET_DIR}/aarch64-apple-ios-sim/release/examples/photo_blob_probe"
    read -r runtime devtype < <(xcrun simctl list runtimes -j | python3 -c '
import json, sys
rts = [r for r in json.load(sys.stdin)["runtimes"]
       if r["identifier"].startswith("com.apple.CoreSimulator.SimRuntime.iOS-26") and r["isAvailable"]]
if rts:
    rt = sorted(rts, key=lambda r: [int(x) for x in r["version"].split(".")])[-1]
    phones = [t["identifier"] for t in rt.get("supportedDeviceTypes", []) if t["name"].startswith("iPhone")]
    pro = [p for p in phones if p.endswith("iPhone-17-Pro")]
    print(rt["identifier"], (pro or phones or [""])[-1])')
    [[ -n "${runtime:-}" && -n "${devtype:-}" ]] || { echo "✗ no iOS 26 simulator runtime with an iPhone device type" >&2; exit 1; }
    udid="$(xcrun simctl create "fond-photo-probe-$$" "${devtype}" "${runtime}")"
    xcrun simctl boot "${udid}"
    echo "# simulator ${runtime} ${devtype}" >&2
    run() { xcrun simctl spawn "${udid}" "${bin}" "$@"; }
    ;;
  *) echo "usage: $0 mac|sim" >&2; exit 2 ;;
esac

for size in ${SIZES}; do
  for backend in keyed plain; do
    for mode in write baseline read-whole read-stream; do
      run "${work}" "${backend}" "${mode}" "${size}" "${COUNT}"
    done
    rm -f "${work}/${backend}-${size}.db"*
  done
done
