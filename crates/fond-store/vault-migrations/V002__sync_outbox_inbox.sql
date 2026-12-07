-- Sync outbox and inbox (#187, ADR-025 §5–§6, §9). Spec: docs/vault-format-v1.md "Sync outbox and inbox".
--
-- Every table here is device-local sync state: never an op, never in a snapshot or an export, and
-- cleared when the owner forgets the synced library. Authored history stays in `outbox` and `ops`.

-- This device's writer stream (§5.3).
CREATE TABLE sync_writer (
    stream           TEXT    PRIMARY KEY,
    -- The next sequence number to seal, and the link of the last sealed batch.
    next_seq         INTEGER NOT NULL CHECK (next_seq >= 1),
    link             BLOB    NOT NULL CHECK (length(link) = 32),
    -- The seed: its last batch and that batch's link (0 and zeros for an empty seed).
    seed_seq         INTEGER NOT NULL CHECK (seed_seq >= 0),
    seed_link        BLOB    NOT NULL CHECK (length(seed_link) = 32),
    -- Local transactions up to this one are carried by the seed, not uploaded themselves.
    folded_through   INTEGER NOT NULL,
    -- The head record iCloud is known to hold, and the one being written.
    head_record      BLOB,
    head_seq         INTEGER NOT NULL DEFAULT 0,
    head_pending     BLOB,
    head_pending_seq INTEGER
);

-- Batches of this device's streams, in sequence order. A seed batch has `drafts` (a JSON array
-- of op drafts with local asset references) and no `txn`; a local batch has the outbox `txn`.
-- `body`, `link`, `name`, and `record` are fixed once sealed: retries send the same bytes.
CREATE TABLE sync_batches (
    stream   TEXT    NOT NULL,
    seq      INTEGER NOT NULL CHECK (seq >= 1),
    txn      INTEGER,
    drafts   BLOB,
    body     BLOB,
    link     BLOB,
    name     TEXT,
    record   BLOB,
    uploaded INTEGER NOT NULL DEFAULT 0 CHECK (uploaded IN (0, 1)),
    PRIMARY KEY (stream, seq),
    CHECK ((txn IS NULL) != (drafts IS NULL))
);

CREATE UNIQUE INDEX idx_sync_batches_txn ON sync_batches(stream, txn) WHERE txn IS NOT NULL;

-- One row per asset sealed for upload (§9): its content key and nonce, so a retry re-seals the
-- same record from the vault's bytes, and the record's hash, checked before every upload.
CREATE TABLE sync_assets (
    asset    TEXT    PRIMARY KEY,
    stream   TEXT    NOT NULL,
    seq      INTEGER NOT NULL,
    cek      BLOB    NOT NULL CHECK (length(cek) = 32),
    nonce    BLOB    NOT NULL CHECK (length(nonce) = 24),
    hash     BLOB    NOT NULL CHECK (length(hash) = 32),
    len      INTEGER NOT NULL CHECK (len > 0),
    name     TEXT    NOT NULL,
    uploaded INTEGER NOT NULL DEFAULT 0 CHECK (uploaded IN (0, 1))
);

CREATE INDEX idx_sync_assets_batch ON sync_assets(stream, seq);

-- Local transactions whose content is in iCloud (in an uploaded batch, or in a completed seed).
CREATE TABLE sync_published (
    txn INTEGER PRIMARY KEY
);

-- The causal frontier of a local transaction (§6.1), captured when it committed. Absent means
-- no other stream had been applied.
CREATE TABLE sync_txn_frontier (
    txn      INTEGER PRIMARY KEY,
    frontier BLOB    NOT NULL
);

-- Other streams' progress: the highest applied seq (written by remote apply, #195).
CREATE TABLE sync_streams (
    stream      TEXT    PRIMARY KEY,
    applied_seq INTEGER NOT NULL DEFAULT 0 CHECK (applied_seq >= 0)
);

-- Inbox: authenticated batches of other streams, kept until applied (#195).
CREATE TABLE sync_inbox (
    stream TEXT    NOT NULL,
    seq    INTEGER NOT NULL CHECK (seq >= 1),
    name   TEXT    NOT NULL,
    record BLOB    NOT NULL,
    body   BLOB    NOT NULL,
    PRIMARY KEY (stream, seq)
) WITHOUT ROWID;

-- Witnessed stream heads (§5.4).
CREATE TABLE sync_heads (
    stream TEXT    NOT NULL,
    seq    INTEGER NOT NULL CHECK (seq >= 1),
    link   BLOB    NOT NULL CHECK (length(link) = 32),
    PRIMARY KEY (stream, seq, link)
) WITHOUT ROWID;

-- Records kept as evidence: written by a newer fond, invalid after authentication, or
-- conflicting with a known record (a fork). Bounded; never uploaded.
CREATE TABLE sync_evidence (
    hash        BLOB    PRIMARY KEY,
    record_type TEXT    NOT NULL,
    name        TEXT    NOT NULL,
    record      BLOB    NOT NULL,
    reason      TEXT    NOT NULL,
    seen_ms     INTEGER NOT NULL
) WITHOUT ROWID;
