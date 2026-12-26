#!/usr/bin/env bash
#
# Build the Swift bindings and Fond.xcframework from the `fond-ffi` crate.
#
# Produces, under apple/FondKit/:
#   - Sources/FondKit/fond_ffi.swift   (generated Swift bindings)
#   - xcframework/Fond.xcframework      (static libs + headers for all slices)
#
# Both are git-ignored build artifacts. Run this once before opening the
# FondApp Xcode project (it depends on the local FondKit package).
#
# The Rust core links SQLCipher with Apple's CommonCrypto provider (feature
# `sqlcipher`), never OpenSSL and never the system libsqlite3. Consumers must
# link the Security and CoreFoundation frameworks (FondKit's Package.swift does).
# Every slice is checked with scripts/check-sqlcipher-linkage.sh.
#
# The licence check (deny.toml at the repository root) audits the same graph this script builds by
# default: the crate, its features, and every target. A change to either must keep them matching,
# and its pull request says so.
#
# Usage:
#   apple/build-xcframework.sh                  # sqlcipher, arm64 + x86_64
#   ARCHS=arm64 apple/build-xcframework.sh      # arm64 slices only (CI)
#   FEATURES="" apple/build-xcframework.sh      # plain SQLite (no linkage check)
#   IOS_MIN=26.0 MACOS_MIN=26.0 apple/build-xcframework.sh   # the defaults
#
# Requirements: Rust toolchain, Xcode (xcodebuild/lipo/nm), and the Apple Rust
# targets (the script adds them for you).

set -euo pipefail

# ── Locations ─────────────────────────────────────────────────────
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
TARGET_DIR="${CARGO_TARGET_DIR:-${REPO_ROOT}/target}"
CRATE="fond-ffi"
LIB_NAME="libfond_ffi.a"
PROFILE="release"
FEATURES="${FEATURES-sqlcipher}"
ARCHS="${ARCHS:-arm64 x86_64}"
# Rust and the C compiler (SQLCipher) must agree on the deployment target, or
# the link fails (`___chkstk_darwin`) or warns about newer objects. These match
# FondKit's Package.swift and the app target (ADR-024 D-03).
export IPHONEOS_DEPLOYMENT_TARGET="${IOS_MIN:-26.0}"
export MACOSX_DEPLOYMENT_TARGET="${MACOS_MIN:-26.0}"

KIT_DIR="${SCRIPT_DIR}/FondKit"
SWIFT_OUT="${KIT_DIR}/Sources/FondKit"
XCF_DIR="${KIT_DIR}/xcframework"
XCFRAMEWORK="${XCF_DIR}/Fond.xcframework"

BUILD_TMP="${SCRIPT_DIR}/.build-tmp"
HEADERS_DIR="${BUILD_TMP}/headers"

# Never let an OPENSSL_* or pkg-config override switch SQLCipher off CommonCrypto.
# shellcheck source=SCRIPTDIR/scripts/sqlcipher-env.sh
source "${SCRIPT_DIR}/scripts/sqlcipher-env.sh"

# ── Target sets ───────────────────────────────────────────────────
# One xcframework slice per platform: iOS device (arm64), iOS Simulator, macOS.
# Simulator and macOS slices are universal when ARCHS includes x86_64.
has_arch() { [[ " ${ARCHS} " == *" $1 "* ]]; }
IOS_DEVICE_TARGETS=(aarch64-apple-ios)
IOS_SIM_TARGETS=()
MACOS_TARGETS=()
if has_arch arm64; then
  IOS_SIM_TARGETS+=(aarch64-apple-ios-sim)
  MACOS_TARGETS+=(aarch64-apple-darwin)
fi
if has_arch x86_64; then
  IOS_SIM_TARGETS+=(x86_64-apple-ios)
  MACOS_TARGETS+=(x86_64-apple-darwin)
fi
if [[ ${#IOS_SIM_TARGETS[@]} -eq 0 ]]; then
  echo "✗ ARCHS='${ARCHS}' selects no simulator or macOS architecture" >&2
  exit 1
fi
ALL_TARGETS=("${IOS_DEVICE_TARGETS[@]}" "${IOS_SIM_TARGETS[@]}" "${MACOS_TARGETS[@]}")

echo "▸ Adding Rust Apple targets…"
rustup target add "${ALL_TARGETS[@]}" >/dev/null

cargo_features=()
if [[ -n "${FEATURES}" ]]; then
  cargo_features=(--features "${FEATURES}")
fi

echo "▸ Building ${CRATE} (${PROFILE}, features: ${FEATURES:-none}) for: ${ALL_TARGETS[*]}"
for t in "${ALL_TARGETS[@]}"; do
  echo "  • $t"
  # `${a[@]+...}` keeps an empty array safe under `set -u` in macOS Bash 3.2.
  ( cd "${REPO_ROOT}" && cargo build -p "${CRATE}" --lib --${PROFILE} --target "$t" ${cargo_features[@]+"${cargo_features[@]}"} )
done

lib_path() { echo "${TARGET_DIR}/$1/${PROFILE}/${LIB_NAME}"; }
arch_of() { case "$1" in aarch64-*) echo arm64 ;; x86_64-*) echo x86_64 ;; esac; }

# ── Generate Swift bindings ───────────────────────────────────────
echo "▸ Generating Swift bindings…"
GEN_FROM="$(lib_path aarch64-apple-darwin)"
[[ -f "${GEN_FROM}" ]] || GEN_FROM="$(lib_path "${ALL_TARGETS[0]}")"
rm -rf "${BUILD_TMP}"
mkdir -p "${BUILD_TMP}" "${HEADERS_DIR}" "${SWIFT_OUT}" "${XCF_DIR}"

( cd "${REPO_ROOT}" && cargo run -q -p "${CRATE}" --features bindgen --bin uniffi-bindgen -- \
    generate --library "${GEN_FROM}" --language swift --out-dir "${BUILD_TMP}" )

# Headers + a module map named `module.modulemap` (xcframework convention).
cp "${BUILD_TMP}/fond_ffiFFI.h" "${HEADERS_DIR}/"
cp "${BUILD_TMP}/fond_ffiFFI.modulemap" "${HEADERS_DIR}/module.modulemap"
# The .swift file is what the FondKit target compiles.
cp "${BUILD_TMP}/fond_ffi.swift" "${SWIFT_OUT}/fond_ffi.swift"

# ── Combine per-platform slices with lipo, then verify each ───────
# A single xcframework slice cannot contain two libs for the same platform,
# so simulator/macos arches are merged into one universal static lib.
merge_and_check() {
  # $1 = output path, rest = source targets (all required)
  local out="$1"; shift
  local srcs=() archs=()
  for t in "$@"; do
    srcs+=("$(lib_path "$t")")
    archs+=("$(arch_of "$t")")
  done
  mkdir -p "$(dirname "$out")"
  if [[ "${#srcs[@]}" -eq 1 ]]; then
    cp "${srcs[0]}" "$out"
  else
    lipo -create "${srcs[@]}" -output "$out"
  fi

  local want got
  want="$(printf '%s\n' "${archs[@]}" | sort | xargs)"
  got="$(lipo -archs "$out" | tr ' ' '\n' | sort | xargs)"
  if [[ "${want}" != "${got}" ]]; then
    echo "✗ $out has architectures '${got}', expected '${want}'" >&2
    exit 1
  fi
  if [[ -n "${FEATURES}" ]]; then
    "${SCRIPT_DIR}/scripts/check-sqlcipher-linkage.sh" "$out"
  fi
}

XCF_ARGS=()
merge_and_check "${BUILD_TMP}/ios/${LIB_NAME}" "${IOS_DEVICE_TARGETS[@]}"
XCF_ARGS+=(-library "${BUILD_TMP}/ios/${LIB_NAME}" -headers "${HEADERS_DIR}")
merge_and_check "${BUILD_TMP}/ios-sim/${LIB_NAME}" "${IOS_SIM_TARGETS[@]}"
XCF_ARGS+=(-library "${BUILD_TMP}/ios-sim/${LIB_NAME}" -headers "${HEADERS_DIR}")
merge_and_check "${BUILD_TMP}/macos/${LIB_NAME}" "${MACOS_TARGETS[@]}"
XCF_ARGS+=(-library "${BUILD_TMP}/macos/${LIB_NAME}" -headers "${HEADERS_DIR}")

# ── Assemble the xcframework ───────────────────────────────────────
echo "▸ Assembling Fond.xcframework…"
rm -rf "${XCFRAMEWORK}"
xcodebuild -create-xcframework "${XCF_ARGS[@]}" -output "${XCFRAMEWORK}"

rm -rf "${BUILD_TMP}"

echo
echo "✓ Done."
echo "  Swift bindings: ${SWIFT_OUT}/fond_ffi.swift"
echo "  Framework:      ${XCFRAMEWORK}"
echo
echo "Next: cd apple/FondApp && xcodegen generate && open FondApp.xcodeproj"
