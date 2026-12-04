-- fond vault format v1 (ADR-024 D-04, D-05, D-09; ADR-025 §6). Spec: docs/vault-format-v1.md.
--
-- Three kinds of table:
--   * authored     — the op log, the outbox, and the entity state the ops produced. Never
--                    written by a projection rebuild.
--   * device-local — meta, the HLC, thumbnails. Never synced.
--   * projection   — proj_*: rebuilt from authored rows at any time.
--
-- Entities reference each other by ID without foreign keys: under sync a reference can
-- arrive before its target (ADR-025 §6.3), and the projection hides it until then.

-- ───────────────────────────────────────────────────────────
-- Device-local
-- ───────────────────────────────────────────────────────────

CREATE TABLE vault_meta (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
) WITHOUT ROWID;

INSERT INTO vault_meta (key, value) VALUES ('format', 'fond-vault'), ('format_version', '1');

CREATE TABLE hlc_state (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    w  INTEGER NOT NULL CHECK (w >= 0),
    c  INTEGER NOT NULL CHECK (c BETWEEN 0 AND 65535)
);

INSERT INTO hlc_state (id, w, c) VALUES (1, 0, 0);

-- ───────────────────────────────────────────────────────────
-- Authored: op log and outbox
-- ───────────────────────────────────────────────────────────

-- One row per local vault transaction that wrote ops, in commit order. Sealing (stream,
-- seq, link, sealed bytes) is added by #187.
CREATE TABLE outbox (
    txn        INTEGER PRIMARY KEY AUTOINCREMENT,
    created_ms INTEGER NOT NULL,
    op_count   INTEGER NOT NULL CHECK (op_count > 0),
    draft_len  INTEGER NOT NULL CHECK (draft_len > 0)
);

-- Every op, local or (later) remote. `draft` is the ADR-025 §6.2 op body as canonical
-- JSON, except that an asset field holds the local reference {"id","len"}; #187 writes the
-- complete reference into the sealed batch. Drafts are immutable.
CREATE TABLE ops (
    id     TEXT    PRIMARY KEY,
    txn    INTEGER REFERENCES outbox(txn),
    idx    INTEGER NOT NULL CHECK (idx >= 0),
    entity TEXT    NOT NULL,
    eid    TEXT    NOT NULL,
    op     TEXT    NOT NULL CHECK (op IN ('put', 'rev', 'del')),
    hlc_w  INTEGER NOT NULL,
    hlc_c  INTEGER NOT NULL,
    draft  BLOB    NOT NULL,
    UNIQUE (txn, idx)
);

CREATE INDEX idx_ops_entity ON ops(entity, eid);

-- ───────────────────────────────────────────────────────────
-- Authored: recipes
-- ───────────────────────────────────────────────────────────

-- No `deleted` column: visibility comes from the revision graph (ADR-025 §6.6).
CREATE TABLE recipes (
    id         TEXT PRIMARY KEY,
    scope      TEXT NOT NULL DEFAULT 'household' CHECK (scope = 'household'),
    owner      TEXT CHECK (owner IS NULL),
    slug       TEXT NOT NULL CHECK (length(slug) > 0),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

-- `text` holds the recipe's exact Cooklang bytes (valid UTF-8).
CREATE TABLE recipe_revisions (
    id         TEXT    PRIMARY KEY,
    recipe     TEXT    NOT NULL REFERENCES recipes(id),
    text       BLOB    NOT NULL,
    hlc_w      INTEGER NOT NULL,
    hlc_c      INTEGER NOT NULL,
    created_at TEXT    NOT NULL
);

CREATE INDEX idx_recipe_revisions_recipe ON recipe_revisions(recipe);

CREATE TABLE recipe_revision_parents (
    rev    TEXT NOT NULL REFERENCES recipe_revisions(id),
    parent TEXT NOT NULL REFERENCES recipe_revisions(id),
    PRIMARY KEY (rev, parent)
) WITHOUT ROWID;

CREATE INDEX idx_recipe_revision_parents_parent ON recipe_revision_parents(parent);

CREATE TABLE recipe_deletes (
    id     TEXT    PRIMARY KEY,
    recipe TEXT    NOT NULL REFERENCES recipes(id),
    hlc_w  INTEGER NOT NULL,
    hlc_c  INTEGER NOT NULL
);

CREATE INDEX idx_recipe_deletes_recipe ON recipe_deletes(recipe);

CREATE TABLE recipe_delete_covers (
    del TEXT NOT NULL REFERENCES recipe_deletes(id),
    rev TEXT NOT NULL REFERENCES recipe_revisions(id),
    PRIMARY KEY (del, rev)
) WITHOUT ROWID;

-- ───────────────────────────────────────────────────────────
-- Authored: photos
-- ───────────────────────────────────────────────────────────

-- Asset metadata; one row per uploaded image version (fresh UUIDv7, never reused).
CREATE TABLE photo_assets (
    id         TEXT    PRIMARY KEY,
    len        INTEGER NOT NULL CHECK (len > 0),
    plain_hash TEXT    NOT NULL,
    created_at TEXT    NOT NULL
);

-- Asset bytes, kept apart from recipe and photo rows so queries never page through blob
-- overflow pages. Absent while a download is pending.
CREATE TABLE photo_asset_bytes (
    asset TEXT PRIMARY KEY REFERENCES photo_assets(id),
    bytes BLOB NOT NULL
);

CREATE TABLE photos (
    id         TEXT    PRIMARY KEY,
    scope      TEXT    NOT NULL DEFAULT 'household' CHECK (scope = 'household'),
    owner      TEXT    CHECK (owner IS NULL),
    recipe     TEXT    NOT NULL,
    asset      TEXT    NOT NULL REFERENCES photo_assets(id),
    pos        INTEGER NOT NULL CHECK (pos BETWEEN 0 AND 999),
    deleted    INTEGER NOT NULL CHECK (deleted IN (0, 1)),
    deleted_at TEXT,
    created_at TEXT    NOT NULL,
    updated_at TEXT    NOT NULL
);

CREATE INDEX idx_photos_recipe ON photos(recipe);

-- Device-local, regenerable thumbnails (the caller generates them in memory).
CREATE TABLE photo_thumbnails (
    asset  TEXT    PRIMARY KEY REFERENCES photo_assets(id),
    bytes  BLOB    NOT NULL,
    width  INTEGER NOT NULL CHECK (width > 0),
    height INTEGER NOT NULL CHECK (height > 0)
);

-- ───────────────────────────────────────────────────────────
-- Authored: import provenance (synced source IDs)
-- ───────────────────────────────────────────────────────────

CREATE TABLE sources (
    id         TEXT    PRIMARY KEY,
    scope      TEXT    NOT NULL DEFAULT 'household' CHECK (scope = 'household'),
    owner      TEXT    CHECK (owner IS NULL),
    recipe     TEXT    NOT NULL,
    namespace  TEXT    NOT NULL CHECK (namespace IN ('paprika', 'url', 'cook', 'capture')),
    key        TEXT    NOT NULL,
    imported   TEXT    NOT NULL,
    label      TEXT,
    deleted    INTEGER NOT NULL CHECK (deleted IN (0, 1)),
    created_at TEXT    NOT NULL,
    updated_at TEXT    NOT NULL
);

CREATE INDEX idx_sources_recipe ON sources(recipe);

-- ───────────────────────────────────────────────────────────
-- Authored: people and per-user records
-- ───────────────────────────────────────────────────────────

CREATE TABLE users (
    id         TEXT    PRIMARY KEY,
    scope      TEXT    NOT NULL DEFAULT 'household' CHECK (scope = 'household'),
    owner      TEXT    CHECK (owner IS NULL),
    name       TEXT    NOT NULL,
    deleted    INTEGER NOT NULL CHECK (deleted IN (0, 1)),
    created_at TEXT    NOT NULL,
    updated_at TEXT    NOT NULL
);

CREATE TABLE notes (
    id         TEXT    PRIMARY KEY,
    scope      TEXT    NOT NULL DEFAULT 'personal' CHECK (scope = 'personal'),
    owner      TEXT    NOT NULL,
    recipe     TEXT    NOT NULL,
    body       TEXT    NOT NULL,
    deleted    INTEGER NOT NULL CHECK (deleted IN (0, 1)),
    created_at TEXT    NOT NULL,
    updated_at TEXT    NOT NULL
);

CREATE INDEX idx_notes_recipe ON notes(recipe, owner);

CREATE TABLE ratings (
    id         TEXT    PRIMARY KEY,
    scope      TEXT    NOT NULL DEFAULT 'personal' CHECK (scope = 'personal'),
    owner      TEXT    NOT NULL,
    recipe     TEXT    NOT NULL,
    score      INTEGER NOT NULL CHECK (score BETWEEN 1 AND 5),
    deleted    INTEGER NOT NULL CHECK (deleted IN (0, 1)),
    created_at TEXT    NOT NULL,
    updated_at TEXT    NOT NULL
);

CREATE INDEX idx_ratings_recipe ON ratings(recipe, owner);

CREATE TABLE cook_logs (
    id          TEXT    PRIMARY KEY,
    scope       TEXT    NOT NULL DEFAULT 'personal' CHECK (scope = 'personal'),
    owner       TEXT    NOT NULL,
    recipe      TEXT    NOT NULL,
    started     TEXT    NOT NULL,
    finished    TEXT    NOT NULL,
    steps_done  INTEGER CHECK (steps_done BETWEEN 0 AND 9999),
    steps_total INTEGER CHECK (steps_total BETWEEN 0 AND 9999),
    notes       TEXT,
    deleted     INTEGER NOT NULL CHECK (deleted IN (0, 1)),
    created_at  TEXT    NOT NULL,
    updated_at  TEXT    NOT NULL
);

CREATE INDEX idx_cook_logs_recipe ON cook_logs(recipe, owner);

CREATE TABLE diets (
    id         TEXT    PRIMARY KEY,
    scope      TEXT    NOT NULL DEFAULT 'personal' CHECK (scope = 'personal'),
    owner      TEXT    NOT NULL,
    kind       TEXT    NOT NULL CHECK (kind IN ('allergen', 'pref')),
    value      TEXT    NOT NULL,
    deleted    INTEGER NOT NULL CHECK (deleted IN (0, 1)),
    created_at TEXT    NOT NULL,
    updated_at TEXT    NOT NULL
);

-- ───────────────────────────────────────────────────────────
-- Authored: household kitchen
-- ───────────────────────────────────────────────────────────

CREATE TABLE pantry_items (
    id         TEXT    PRIMARY KEY,
    scope      TEXT    NOT NULL DEFAULT 'household' CHECK (scope = 'household'),
    owner      TEXT    CHECK (owner IS NULL),
    name       TEXT    NOT NULL,
    present    INTEGER NOT NULL CHECK (present IN (0, 1)),
    qty        TEXT,
    unit       TEXT,
    par        TEXT,
    expiry     TEXT,
    deleted    INTEGER NOT NULL CHECK (deleted IN (0, 1)),
    created_at TEXT    NOT NULL,
    updated_at TEXT    NOT NULL
);

CREATE TABLE grocery_lists (
    id         TEXT    PRIMARY KEY,
    scope      TEXT    NOT NULL DEFAULT 'household' CHECK (scope = 'household'),
    owner      TEXT    CHECK (owner IS NULL),
    name       TEXT    NOT NULL,
    deleted    INTEGER NOT NULL CHECK (deleted IN (0, 1)),
    created_at TEXT    NOT NULL,
    updated_at TEXT    NOT NULL
);

CREATE TABLE grocery_items (
    id         TEXT    PRIMARY KEY,
    scope      TEXT    NOT NULL DEFAULT 'household' CHECK (scope = 'household'),
    owner      TEXT    CHECK (owner IS NULL),
    list       TEXT    NOT NULL,
    name       TEXT    NOT NULL,
    checked    INTEGER NOT NULL CHECK (checked IN (0, 1)),
    qty        TEXT,
    unit       TEXT,
    aisle      TEXT,
    recipe     TEXT,
    deleted    INTEGER NOT NULL CHECK (deleted IN (0, 1)),
    created_at TEXT    NOT NULL,
    updated_at TEXT    NOT NULL
);

CREATE INDEX idx_grocery_items_list ON grocery_items(list);

CREATE TABLE meal_plans (
    id         TEXT    PRIMARY KEY,
    scope      TEXT    NOT NULL DEFAULT 'household' CHECK (scope = 'household'),
    owner      TEXT    CHECK (owner IS NULL),
    name       TEXT    NOT NULL,
    start      TEXT,
    deleted    INTEGER NOT NULL CHECK (deleted IN (0, 1)),
    created_at TEXT    NOT NULL,
    updated_at TEXT    NOT NULL
);

CREATE TABLE meal_entries (
    id         TEXT    PRIMARY KEY,
    scope      TEXT    NOT NULL DEFAULT 'household' CHECK (scope = 'household'),
    owner      TEXT    CHECK (owner IS NULL),
    plan       TEXT    NOT NULL,
    date       TEXT    NOT NULL,
    meal       TEXT    NOT NULL,
    recipe     TEXT    NOT NULL,
    deleted    INTEGER NOT NULL CHECK (deleted IN (0, 1)),
    created_at TEXT    NOT NULL,
    updated_at TEXT    NOT NULL
);

CREATE INDEX idx_meal_entries_plan ON meal_entries(plan);
CREATE INDEX idx_meal_entries_recipe ON meal_entries(recipe);

-- ───────────────────────────────────────────────────────────
-- Projection (rebuildable from authored rows; only visible recipes)
-- ───────────────────────────────────────────────────────────

CREATE TABLE proj_recipes (
    pid                INTEGER PRIMARY KEY,
    recipe             TEXT    NOT NULL UNIQUE,
    slug               TEXT    NOT NULL,
    title              TEXT    NOT NULL,
    description        TEXT    NOT NULL DEFAULT '',
    servings           TEXT    NOT NULL DEFAULT '',
    recipe_yield       TEXT    NOT NULL DEFAULT '',
    prep_time          TEXT    NOT NULL DEFAULT '',
    cook_time          TEXT    NOT NULL DEFAULT '',
    total_time         TEXT    NOT NULL DEFAULT '',
    total_time_minutes INTEGER,
    source             TEXT    NOT NULL DEFAULT '',
    source_url         TEXT    NOT NULL DEFAULT '',
    displayed_rev      TEXT    NOT NULL,
    heads              INTEGER NOT NULL,
    in_conflict        INTEGER NOT NULL,
    parse_error        INTEGER NOT NULL DEFAULT 0
);

CREATE INDEX idx_proj_recipes_slug ON proj_recipes(slug);

CREATE TABLE proj_ingredients (
    pid        INTEGER NOT NULL REFERENCES proj_recipes(pid) ON DELETE CASCADE,
    sort_order INTEGER NOT NULL,
    name       TEXT    NOT NULL,
    quantity   TEXT    NOT NULL DEFAULT '',
    unit       TEXT    NOT NULL DEFAULT '',
    note       TEXT    NOT NULL DEFAULT '',
    optional   INTEGER NOT NULL DEFAULT 0
);

CREATE INDEX idx_proj_ingredients_pid ON proj_ingredients(pid);

CREATE TABLE proj_steps (
    pid        INTEGER NOT NULL REFERENCES proj_recipes(pid) ON DELETE CASCADE,
    sort_order INTEGER NOT NULL,
    section    TEXT    NOT NULL DEFAULT '',
    body       TEXT    NOT NULL
);

CREATE INDEX idx_proj_steps_pid ON proj_steps(pid);

CREATE TABLE proj_cookware (
    pid      INTEGER NOT NULL REFERENCES proj_recipes(pid) ON DELETE CASCADE,
    name     TEXT    NOT NULL,
    quantity TEXT    NOT NULL DEFAULT ''
);

CREATE INDEX idx_proj_cookware_pid ON proj_cookware(pid);

CREATE TABLE proj_tags (
    name TEXT    NOT NULL,
    pid  INTEGER NOT NULL REFERENCES proj_recipes(pid) ON DELETE CASCADE,
    PRIMARY KEY (name, pid)
);

CREATE INDEX idx_proj_tags_pid ON proj_tags(pid);

CREATE VIRTUAL TABLE proj_fts USING fts5(
    title,
    ingredients_text,
    steps_text,
    tags_text
);
