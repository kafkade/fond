-- Clean-vault join (#188, ADR-025 §5.4, §9). Spec: docs/vault-format-v1.md "Joining".
--
-- Device-local sync state, cleared with the other sync tables when the library is forgotten.

-- The zone's change-feed token (ADR-025 §4 "Discovery").
CREATE TABLE sync_zone (
    id    INTEGER PRIMARY KEY CHECK (id = 1),
    token BLOB    NOT NULL
);

-- Assets referenced by received ops: the reference (content key, record hash, length) and,
-- while waiting to be applied, the sealed record itself (sealed-only staging, N-02). The
-- plaintext exists only in memory while a join is applied.
CREATE TABLE sync_remote_assets (
    asset    TEXT    PRIMARY KEY,
    name     TEXT    NOT NULL,
    cek      BLOB    NOT NULL CHECK (length(cek) = 32),
    hash     BLOB    NOT NULL CHECK (length(hash) = 32),
    len      INTEGER NOT NULL CHECK (len > 0),
    -- pending: not fetched yet; staged: `record` holds the verified sealed record;
    -- absent: not in iCloud when fetched; applied: its image is in the vault.
    state    TEXT    NOT NULL DEFAULT 'pending'
                     CHECK (state IN ('pending', 'staged', 'absent', 'applied')),
    -- A live photo's current image: the join waits for it.
    required INTEGER NOT NULL DEFAULT 0 CHECK (required IN (0, 1)),
    record   BLOB
);

CREATE INDEX idx_sync_remote_assets_name ON sync_remote_assets(name);
