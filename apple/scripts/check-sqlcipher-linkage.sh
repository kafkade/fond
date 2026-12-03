#!/usr/bin/env bash
#
# Verify that a fond static library (thin or universal) carries SQLCipher with
# the CommonCrypto provider and no OpenSSL.
#
# For every architecture in the archive it requires:
#   - SQLite and SQLCipher defined inside the archive (_sqlite3_open_v2,
#     _sqlcipher_cc_setup), so nothing resolves to the system libsqlite3;
#   - references to CommonCrypto and Security (_CCCryptorCreate, _CCHmacInit,
#     _SecRandomCopyBytes);
#   - no OpenSSL symbols at all (_EVP_*, _OPENSSL_*, _RAND_bytes).
#
# Usage: check-sqlcipher-linkage.sh path/to/libfond_ffi.a

set -euo pipefail

lib="${1:?usage: $0 path/to/lib.a}"
[[ -f "${lib}" ]] || { echo "✗ ${lib}: no such file" >&2; exit 1; }

archs="$(lipo -archs "${lib}")"
if [[ -z "${archs}" ]]; then
  echo "✗ ${lib}: lipo reports no architectures" >&2
  exit 1
fi

errfile="$(mktemp)"
trap 'rm -f "${errfile}"' EXIT

fail=0
for arch in ${archs}; do
  # nm exits non-zero on Rust codegen-unit members (`*.rcgu.o`) that it
  # cannot index: empty units ("no symbols") and embedded LLVM bitcode newer
  # than Xcode's reader. It still prints every other member. Accept only those
  # diagnostics; any problem with another member (SQLCipher's sqlite3.o, a C
  # dependency) fails the check.
  if syms="$(nm -arch "${arch}" -g "${lib}" 2>"${errfile}")"; then
    :
  elif grep -Ev '^$|\.rcgu\.o: no symbols$|^.*nm: error: .*\.rcgu\.o\): ' "${errfile}" >&2; then
    echo "✗ ${lib} [${arch}]: nm failed" >&2
    exit 1
  fi
  if [[ -z "${syms}" ]]; then
    echo "✗ ${lib} [${arch}]: nm produced no symbols" >&2
    exit 1
  fi
  defined="$(printf '%s\n' "${syms}" | awk '$2 ~ /^[TDSBC]$/ {print $3}')"
  undefined="$(printf '%s\n' "${syms}" | awk '$1 == "U" {print $2}')"

  for s in _sqlite3_open_v2 _sqlcipher_cc_setup; do
    if ! grep -qx -- "${s}" <<<"${defined}"; then
      echo "✗ ${lib} [${arch}]: ${s} is not defined in the archive" >&2
      fail=1
    fi
  done
  for s in _CCCryptorCreate _CCHmacInit _SecRandomCopyBytes; do
    if ! grep -qx -- "${s}" <<<"${undefined}"; then
      echo "✗ ${lib} [${arch}]: no reference to ${s} (CommonCrypto provider missing)" >&2
      fail=1
    fi
  done
  if grep -Eq '(^| )_(EVP_|OPENSSL_|RAND_bytes)' <<<"${syms}"; then
    echo "✗ ${lib} [${arch}]: OpenSSL symbols present" >&2
    fail=1
  fi
  [[ ${fail} -ne 0 ]] || echo "  ✓ ${arch}: SQLCipher on CommonCrypto, no OpenSSL ($(basename "$(dirname "${lib}")"))"
done
exit "${fail}"
