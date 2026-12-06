#!/usr/bin/env python3
"""Scan fond's app container for authored content readable at rest (N-02, #185).

Exercise every journey on the build under test, typing one unique marker
(for example FONDPLAIN7Q2X) into recipe text, notes, cook logs, and timer
labels, and using a photo whose bytes contain it. Then lock fond, and scan:

  iPhone (signed build):  Xcode > Devices and Simulators > fond > Download
                          Container..., then pass the .xcappdata folder.
  Simulator:              $(xcrun simctl get_app_container booted com.kafkade.fond data)
  Mac (signed build):     ~/Library/Containers/com.kafkade.fond

    apple/scripts/scan-container.py PATH [PATH ...] --marker FONDPLAIN7Q2X

The marker is searched for as UTF-8 and UTF-16 (both byte orders) in every
file, and in file and folder names. Symbolic links aren't followed. Exits 1
when anything is found, listing each hit. An open export is plaintext by
design: write it outside the container (or delete it) before scanning.
"""

import argparse
import os
import sys


def needles(marker):
    return [marker.encode("utf-8"), marker.encode("utf-16-le"), marker.encode("utf-16-be")]


def scan(root, marker):
    wanted = needles(marker)
    longest = max(len(n) for n in wanted)
    hits = []
    for folder, dirs, files in os.walk(root, followlinks=False):
        for name in dirs + files:
            if marker in name:
                hits.append(os.path.join(folder, name))
        for name in files:
            path = os.path.join(folder, name)
            if os.path.islink(path) or marker in name:
                continue
            try:
                with open(path, "rb") as f:
                    tail = b""
                    while True:
                        block = f.read(1 << 20)
                        if not block:
                            break
                        window = tail + block
                        if any(n in window for n in wanted):
                            hits.append(path)
                            break
                        tail = window[-(longest - 1):]
            except OSError as e:
                print(f"skipped (unreadable): {path}: {e}", file=sys.stderr)
    return hits


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("paths", nargs="+", help="container folders to scan")
    parser.add_argument("--marker", action="append", required=True, help="marker text (repeatable)")
    args = parser.parse_args()
    found = []
    for path in args.paths:
        if not os.path.isdir(path):
            parser.error(f"not a folder: {path}")
        for marker in args.marker:
            if len(marker) < 8:
                parser.error("use a marker of at least 8 characters that appears nowhere else")
            found += scan(path, marker)
    for hit in sorted(set(found)):
        print(f"PLAINTEXT: {hit}")
    if found:
        return 1
    print("No marker found.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
