#!/usr/bin/env bash
# Decides which jobs of validate.yml run (docs/ci-jobs.md).
#
# Input: the changed files of a pull request, one per line, on standard input, and
#   EVENT    the workflow's event: pull_request, push, schedule, or workflow_dispatch
#   PASSED   `true` when a nightly or manual run already passed on this commit (schedule only)
#
# Output, each `true` or `false`:
#   rust         formatting, clippy, and the active crates' tests, on Linux
#   devtool      the CLI developer tool and the dormant crates
#   apple        the app's builds and tests, on a Mac
#   apple-rust   also the active crates' clippy and tests on that Mac, with SQLCipher
set -euo pipefail

rust=false devtool=false apple=false apple_rust=false

case "$EVENT" in
  pull_request)
    changed=0
    while IFS= read -r file || [ -n "$file" ]; do
      [ -n "$file" ] || continue
      changed=$((changed + 1))
      case "$file" in
        # Read by no build or test. Keep it that way: anything not listed runs everything.
        specs/* | .specify/* | .claude/* | docs/* | apple/README.md \
          | apple/FondWatch/* | apple/FondWatchWidget/* | apple/Shared/* \
          | .github/ISSUE_TEMPLATE/* | .github/pull_request_template.md \
          | .github/.markdownlint.json | .markdownlint-cli2.jsonc) ;;
        # The CLI and the dormant crates: no active crate uses them (formatting covers them).
        crates/fond/* | crates/fond-web/* | crates/fond-voice/*)
          rust=true devtool=true ;;
        # How the app's framework is built. It can change the dependencies the app ships, so the
        # licence check in the Rust job (deny.toml) runs too.
        apple/build-xcframework.sh | apple/scripts/*)
          rust=true apple=true apple_rust=true ;;
        # The sample recipes: the app bundles them, and fond-store's projection golden test (SQLCipher,
        # so on the Mac) reads them.
        apple/SampleData/*)
          apple=true apple_rust=true ;;
        # The app: Swift and its project. No crate reads these.
        apple/*)
          apple=true ;;
        # Crates, data/, test-vectors/, Cargo.lock, workflows, and anything new.
        */*)
          rust=true devtool=true apple=true apple_rust=true ;;
        *.md) ;;
        *)
          rust=true devtool=true apple=true apple_rust=true ;;
      esac
    done
    # No changed files is a mistake somewhere, not a reason to test nothing.
    if [ "$changed" -eq 0 ]; then rust=true devtool=true apple=true apple_rust=true; fi
    ;;
  # A merge leaves main with exactly the files its pull request tested (the branch rules require
  # it to be up to date), so the Mac isn't needed again. Linux is quick and saves its caches.
  push)
    rust=true devtool=true ;;
  *)
    if [ "${PASSED:-}" != true ]; then rust=true devtool=true apple=true apple_rust=true; fi ;;
esac

echo "rust=$rust"
echo "devtool=$devtool"
echo "apple=$apple"
echo "apple-rust=$apple_rust"
