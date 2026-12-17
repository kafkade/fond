# shellcheck shell=bash
#
# Source this before any cargo command that builds fond with the `sqlcipher`
# feature for an Apple target (XCFramework slices, tests, probes, CI).
#
# libsqlite3-sys 0.40 picks SQLCipher's crypto provider at build time: if
# OPENSSL_DIR, or OPENSSL_LIB_DIR plus OPENSSL_INCLUDE_DIR, are set (plain or
# prefixed with the upper-cased target triple), it links OpenSSL even on Apple.
# Only with none of them set does it compile the CommonCrypto provider.
# LIBSQLITE3_SYS_USE_PKG_CONFIG would skip the bundled build entirely, and
# LIBSQLITE3_FLAGS can change compile flags. This file unsets all of them.
#
# libsqlite3-sys reruns its build script when any of the OpenSSL variables
# change, so sourcing this file after a build that had them set rebuilds
# SQLCipher on CommonCrypto. The linkage check (check-sqlcipher-linkage.sh)
# and the runtime provider assertions still guard the result.

_fond_sqlcipher_vars="OPENSSL_DIR OPENSSL_LIB_DIR OPENSSL_INCLUDE_DIR LIBSQLITE3_SYS_USE_PKG_CONFIG LIBSQLITE3_FLAGS"
for _t in aarch64-apple-ios aarch64-apple-ios-sim x86_64-apple-ios aarch64-apple-darwin x86_64-apple-darwin; do
  _p="$(printf '%s' "${_t}" | tr '[:lower:]-' '[:upper:]_')"
  _fond_sqlcipher_vars="${_fond_sqlcipher_vars} ${_p}_OPENSSL_DIR ${_p}_OPENSSL_LIB_DIR ${_p}_OPENSSL_INCLUDE_DIR"
done

for _v in ${_fond_sqlcipher_vars}; do
  if printenv "${_v}" >/dev/null 2>&1; then
    echo "  (sqlcipher-env: unsetting ${_v} so SQLCipher uses CommonCrypto)" >&2
    unset "${_v}"
  fi
done
unset _fond_sqlcipher_vars _t _p _v
