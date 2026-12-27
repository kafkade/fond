# Quickstart: validating the licence change (User Story 1)

Run from the repository root. The exact config and CI step are in [contracts/licence-check.md](contracts/licence-check.md);
what each file should say is in [data-model.md](data-model.md).

## 1. Packages

```sh
cargo metadata --format-version 1 --no-deps | jq -r '.packages[] | "\(.name) \(.license)"'
gh api repos/kafkade/fond/license --jq '.license.spdx_id'   # after merge
cmp LICENSE ../kafkade-core/LICENSE
```

Expected: 11 lines, each `AGPL-3.0-only`; `AGPL-3.0` after merge; `cmp` prints nothing.

## 2. The licence check

```sh
cargo deny --manifest-path crates/fond-ffi/Cargo.toml --locked check licenses
```

Expected: `licenses ok`, with no warnings. Then remove the `sqlcipher-src` exception from `deny.toml` and run it again:
it fails, naming `sqlcipher-src`, `blessing` and `WTFPL`. Restore the exception.

The MPL-2.0 crates in the shipped graph, checked for the notice that would make them incompatible:

```sh
bash -euo pipefail <<'SH'
cargo fetch --locked >/dev/null
crates=$(cargo deny --manifest-path crates/fond-ffi/Cargo.toml --locked list -l license -f json \
  | jq -r '.licenses[] | select(.[0] == "MPL-2.0") | .[1][] | split(" ") | "\(.[0])-\(.[1])"')
mpl=$(mktemp)
curl -fsSL https://www.mozilla.org/media/MPL/2.0/index.txt -o "$mpl"
python3 - "$mpl" $crates <<'PY'
import os, re, sys, glob
# Words only, lower case: comment markers, quote marks, wrapping and http/https don't matter.
def words(t):
    return re.sub(r'\bhttps\b', 'http', re.sub(r'[^a-z0-9]+', ' ', t.lower())).strip()
stock = words(open(sys.argv[1]).read())
phrase = 'incompatible with secondary licenses'
if stock.count(phrase) != 6:
    print('unexpected MPL-2.0 text'); sys.exit(2)
home = os.environ.get('CARGO_HOME', os.path.expanduser('~/.cargo'))
found = 0
for c in sys.argv[2:]:
    dirs = glob.glob(f'{home}/registry/src/*/{c}')
    if not dirs:
        print('missing source:', c); sys.exit(2)
    def unreadable(err):
        print('read error:', err.filename); sys.exit(2)
    for root, _, files in os.walk(dirs[0], onerror=unreadable):
        for name in files:
            path = os.path.join(root, name)
            try:
                raw = open(path, 'rb').read()
            except OSError:
                print('read error:', path); sys.exit(2)
            if b'\0' in raw[:8192]:
                continue
            text = words(raw.decode('utf-8', 'replace'))
            # The licence text itself quotes the notice in its Exhibit B; remove one full copy.
            if phrase in text and phrase in text.replace(stock, ' ', 1):
                print(path); found = 1
print('MPL-2.0 crates checked:', len(sys.argv) - 2)
sys.exit(found)
PY
SH
```

It lists the MPL-2.0 crates from the same graph and `deny.toml` as the check, all five targets, and reads every text file
of each as words only, so comment markers, quote marks, line wrapping and `http`/`https` don't matter. A file that is, or
contains, the official MPL-2.0 text has one copy of that text removed first, because the licence quotes the notice in its
Exhibit B. Any file that still names the notice is printed and the exit is 1; a missing or unreadable source, or an
unexpected MPL text, exits 2. Expected: `MPL-2.0 crates checked: 11` and exit 0 (on 2026-12-26: `cssparser`,
`cssparser-macros`, `dtoa-short`, `option-ext`, `selectors`, and six `uniffi` crates).

Tested on 2026-12-26 with made-up crates: the stock licence 0, the stock licence rewrapped 0, an older copy linking
`http://` 0; a notice split across `//` comment lines 1, across `//!` doc comment lines 1, in a Markdown quote 1; a notice
appended to the licence 1, to the rewrapped licence 1, split across comment lines and appended 1; the licence with its
Exhibit B heading replaced by a bare notice 1; a missing source 2; an unreadable file 2; an
unreadable directory 2.

## 3. Current statements

```sh
git grep -nIw MIT -- README.md CONTRIBUTING.md AGENTS.md THIRD_PARTY.md ROADMAP.md 'crates/*/README.md' \
  brand/brand-guidelines.md docs/due-diligence/substitution-dataset.md docs/book
git diff main -- CHANGELOG.md
```

Expected from the search, and nothing else: the README's note that releases before the change stay MIT; in the
roadmap, Section 11, A13, D16 and principle 6, each with a note that kafkade-core's decision replaced it on 2026-12-25,
and the scaffolding deliverable "LICENSE (MIT)" as history; `THIRD_PARTY.md`'s entries for Spec Kit and the agentkit preset (their MIT terms). The changelog's new entry says earlier releases stay MIT and is dated with the merge date.
Elsewhere, `MIT` legitimately remains in `deny.toml` (allowed dependency licences), `.specify/presets/kafkade/preset.yml`
(agentkit's licence, generated from agentkit), the share feature's test (`--license MIT` as user input), records of the
past (FR-009) and this spec.

## 4. Recipes

```sh
for f in apple/SampleData/recipes/*.cook; do cmp "$f" crates/fond-domain/tests/fixtures/$(basename "$f"); done
git grep -n '^source:' -- '*.cook' crates/fond-store/tests
cargo test -p fond-domain -p fond-store
```

Expected: no differences between the two copies. The seven rewritten `.cook` recipes and the inline Mapo Tofu in
`crates/fond-store/tests/` say `source: Inspired by …`; Classic Chicken Adobo keeps "Traditional Filipino Recipe"; the
recipes made up for tests have none. Tests pass, with only the source literal they assert updated.

## 5. Nothing else changed

```sh
cargo fmt --all --check && cargo clippy -- -D warnings && cargo test
npx markdownlint-cli2 "**/*.md"
```

Then the `Fond` scheme on macOS and an iOS Simulator no other project is using (sample recipes changed), and the pull
request's `CI` check. Expected: all pass, with the same test counts as `main`.

## 6. User Story 2: the runner (after User Story 1 merged)

Run from the repository root; SQLCipher commands first run `source apple/scripts/sqlcipher-env.sh`. The rules being
checked are in [contracts/open-and-migrate.md](contracts/open-and-migrate.md) and the
[data model](data-model.md#migration-sets-user-story-2).

1. Dependencies and sources:

   ```sh
   cargo tree --workspace --all-features -i refinery          # error: no such package
   cargo tree --workspace --all-features -i rusqlite           # rusqlite v0.44.x only
   cargo tree -p fond-ffi --features sqlcipher -i 'sqlcipher-src@421.0.0+sqlcipher-4.21.0-sqlite-3.54.1-libtomcrypt-1.18.2'
   cargo deny --manifest-path crates/fond-ffi/Cargo.toml --locked check licenses sources
   ```

   Expect `licenses ok, sources ok`, with kafkade-core the only GitHub source, at the `v0.1.0` tag.

2. The migration files didn't change, and their fingerprints hold:

   ```sh
   git diff --stat main -- crates/fond-store/migrations crates/fond-store/vault-migrations   # nothing
   cargo test -p fond-store --test migration_sets
   ```

   Then add one space to `crates/fond-store/migrations/V001__initial_schema.sql`, run the test again, and expect a
   failure naming step 1 of `fond-cli`; undo it. Repeat with `vault-migrations/V001__vault_format_v1.sql` and `fond-vault`.

3. Carrying over and refusing, plain SQLite and SQLCipher:

   ```sh
   cargo test -p fond-store
   cargo test -p fond-store -p fond-ffi --features fond-store/sqlcipher,fond-ffi/sqlcipher
   ```

   Expect the existing suites to pass with the same counts as before, plus the new tests: each legacy fixture carried over
   once with its rows and without its old history; a CLI home with mark 0 carried over; each kind's file refused by the
   other, unchanged; histories past the last step, gapped, or with another set's names refused unchanged; an old empty
   mark cleared and migrated; a newer vault reported as `UnsupportedVaultFormat`; a vault opener and a CLI opener racing
   on one new file, one winning; four openers on one legacy file, all succeeding; a carry-over that fails after the drop
   leaving the file as it was; an empty history left by an older build ignored.

   Since 2026-12-26 the carry-over is removed ([plan Revisions](plan.md#revisions)): expect instead a file shaped as a
   `refinery` build left it (old mark or none, its history), an empty file with an old mark, and an older build's
   unfinished start, each refused unchanged by both kinds, plain and keyed; the race and newer-file tests are unchanged.

4. The whole workspace, as CI runs it:

   ```sh
   cargo fmt --all --check && cargo clippy -- -D warnings && cargo test
   cargo clippy -p fond-store -p fond-ffi --features sqlcipher --all-targets -- -D warnings
   npx markdownlint-cli2 "**/*.md"
   ```

5. The app: rebuild the framework (`apple/build-xcframework.sh`), `xcodegen generate`, then the `Fond` scheme's tests on
   macOS and on an iOS Simulator no other project uses. Expect the same counts as `main`, including
   `AppStorageEngineTests` (SQLCipher 4.21 on CommonCrypto). Then open the app on a vault made by the build before the
   change (a development device, or a simulator that has run `main`): it opens, its recipes are there, and nothing asks
   for anything.

6. Documents: `git grep -nIi refinery -- AGENTS.md README.md ROADMAP.md docs/vault-format-v1.md docs/book crates/fond-store/README.md`
   finds only history (the roadmap's notes) and nothing current.
