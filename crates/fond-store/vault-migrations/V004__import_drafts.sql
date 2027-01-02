-- Import review drafts (spec 007, research R5). Spec: docs/vault-format-v1.md "Import review drafts".
--
-- Device-local: never ops, never in snapshots, open exports, or sync tables, and not entities, so
-- they never make a library populated. Leaving sync keeps them; replacing or deleting this device's
-- library removes them with the vault.

-- One recipe waiting for the owner's review, at most one per import source.
CREATE TABLE import_drafts (
    id              TEXT    PRIMARY KEY,
    namespace       TEXT    NOT NULL CHECK (namespace IN ('paprika', 'url', 'cook', 'capture')),
    key             TEXT    NOT NULL CHECK (length(key) > 0),
    title           TEXT    NOT NULL,
    slug            TEXT    NOT NULL,
    -- The owner included it as a copy of a recipe with the same name.
    allow_same_name INTEGER NOT NULL CHECK (allow_same_name IN (0, 1)),
    -- Cooklang as converted; the owner's edits are saved to the recipe, not here.
    text            TEXT    NOT NULL,
    -- JSON array of strings.
    warnings        TEXT    NOT NULL CHECK (json_valid(warnings) AND json_type(warnings) = 'array'),
    rating          INTEGER CHECK (rating BETWEEN 1 AND 5),
    note            TEXT,
    label           TEXT,
    -- RFC 3339 UTC; the queue is ordered by it, then id.
    created_at      TEXT    NOT NULL,
    UNIQUE (namespace, key)
);

CREATE INDEX idx_import_drafts_created ON import_drafts(created_at, id);

-- A draft's photos, main photo first.
CREATE TABLE import_draft_photos (
    draft TEXT    NOT NULL REFERENCES import_drafts(id) ON DELETE CASCADE,
    pos   INTEGER NOT NULL CHECK (pos BETWEEN 0 AND 7),
    bytes BLOB    NOT NULL CHECK (length(bytes) BETWEEN 1 AND 10485760),
    PRIMARY KEY (draft, pos)
);
