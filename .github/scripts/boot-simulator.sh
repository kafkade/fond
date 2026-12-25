#!/usr/bin/env bash
# Starts booting the simulator named $1 in the background and prints its UDID. A new simulator
# takes minutes to boot (over 6 of the job's 23 in run 49973873573), which the Rust build can
# use. Wait for it later with `xcrun simctl bootstatus <udid> -b`.
set -euo pipefail

name=$1
log="${RUNNER_TEMP:-/tmp}/simulator-boot.log"
sdk=$(xcrun --sdk iphonesimulator --show-sdk-version)
udid=$(xcrun simctl list devices available -j | python3 -c '
import json, sys
name, sdk = sys.argv[1], [int(p) for p in sys.argv[2].split(".")]
runtimes = json.load(sys.stdin)["devices"]
version = lambda r: [int(p) for p in r.rsplit("iOS-", 1)[1].split("-")]
ios = [r for r in runtimes if ".SimRuntime.iOS-" in r and version(r) <= sdk]
for runtime in sorted(ios, key=version, reverse=True):
    # Several with the name (a reused Mac): a booted one, else the lowest UDID, so the choice
    # is the same each run.
    named = sorted((d for d in runtimes[runtime] if d["name"] == name),
                   key=lambda d: (d["state"] != "Booted", d["udid"]))
    if named:
        print(named[0]["udid"])
        sys.exit()
sys.exit(f"No {name} simulator for iOS SDK {sys.argv[2]}; runtimes: {sorted(runtimes)}")
' "$name" "$sdk")
echo "Booting $name $udid (iOS SDK $sdk)" >&2
nohup xcrun simctl bootstatus "$udid" -b > "$log" 2>&1 &
echo "$udid"
