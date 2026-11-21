-- kerpic initial schema. See ARCHITECTURE.md §5.
-- Timestamps are Unix milliseconds (UTC). Hashes are raw 32-byte BLAKE3 digests.

CREATE TABLE roots (
    id    INTEGER PRIMARY KEY,
    kind  TEXT NOT NULL CHECK (kind IN ('inbox', 'library', 'trash')),
    path  TEXT NOT NULL UNIQUE          -- absolute path
);

-- A logical photo: the unit that is kept or rejected.
CREATE TABLE assets (
    id             INTEGER PRIMARY KEY,
    taken_at       INTEGER,             -- EXIF capture time, UTC ms (NULL if unknown)
    tz_offset_min  INTEGER,             -- capture-time UTC offset, if known
    width          INTEGER,
    height         INTEGER,
    camera         TEXT,                -- "Make Model"
    lat            REAL,
    lon            REAL,
    phash          INTEGER,             -- 64-bit perceptual hash
    blur_score     REAL,                -- higher = sharper
    created_at     INTEGER NOT NULL
);
CREATE INDEX assets_taken_at ON assets (taken_at);

-- Physical files belonging to an asset (RAW+JPEG pair, sidecar, ...).
CREATE TABLE files (
    id            INTEGER PRIMARY KEY,
    asset_id      INTEGER NOT NULL REFERENCES assets (id) ON DELETE CASCADE,
    root_id       INTEGER NOT NULL REFERENCES roots (id),
    rel_path      TEXT    NOT NULL,     -- relative to the root, '/'-separated
    size          INTEGER NOT NULL,
    mtime_ns      INTEGER NOT NULL,
    content_hash  BLOB    NOT NULL,
    format        TEXT    NOT NULL,     -- see kerpic_media::Format
    role          TEXT    NOT NULL CHECK (role IN ('primary', 'raw', 'video', 'sidecar')),
    state         TEXT    NOT NULL DEFAULT 'present' CHECK (state IN ('present', 'missing')),
    UNIQUE (root_id, rel_path)
);
CREATE INDEX files_asset ON files (asset_id);
CREATE INDEX files_hash  ON files (content_hash);

CREATE TABLE decisions (
    asset_id    INTEGER PRIMARY KEY REFERENCES assets (id) ON DELETE CASCADE,
    state       TEXT    NOT NULL DEFAULT 'undecided' CHECK (state IN ('undecided', 'keep', 'reject')),
    picked      INTEGER NOT NULL DEFAULT 0 CHECK (picked IN (0, 1)),
    rating      INTEGER CHECK (rating BETWEEN 1 AND 5),
    updated_at  INTEGER NOT NULL
);

-- Undo/redo: every decision change, grouped by batch (one UI action = one batch).
CREATE TABLE decision_log (
    id           INTEGER PRIMARY KEY,
    batch_id     INTEGER NOT NULL,
    asset_id     INTEGER NOT NULL REFERENCES assets (id) ON DELETE CASCADE,
    old_state    TEXT    NOT NULL,
    new_state    TEXT    NOT NULL,
    old_picked   INTEGER NOT NULL,
    new_picked   INTEGER NOT NULL,
    old_rating   INTEGER,
    new_rating   INTEGER,
    undone       INTEGER NOT NULL DEFAULT 0 CHECK (undone IN (0, 1)),
    at           INTEGER NOT NULL
);
CREATE INDEX decision_log_batch ON decision_log (batch_id);

CREATE TABLE groups (
    id          INTEGER PRIMARY KEY,
    kind        TEXT    NOT NULL CHECK (kind IN ('duplicate', 'burst', 'similar')),
    created_at  INTEGER NOT NULL
);

CREATE TABLE group_members (
    group_id  INTEGER NOT NULL REFERENCES groups (id) ON DELETE CASCADE,
    asset_id  INTEGER NOT NULL REFERENCES assets (id) ON DELETE CASCADE,
    rank      INTEGER NOT NULL,         -- 0 = suggested best
    PRIMARY KEY (group_id, asset_id)
);
CREATE INDEX group_members_asset ON group_members (asset_id);

-- Apply journal (write-ahead). See ARCHITECTURE.md §7.
CREATE TABLE ops (
    id            INTEGER PRIMARY KEY,
    apply_id      INTEGER NOT NULL,
    file_id       INTEGER REFERENCES files (id) ON DELETE SET NULL,
    kind          TEXT    NOT NULL CHECK (kind IN ('rename', 'copy_verify_delete')),
    src           TEXT    NOT NULL,     -- absolute paths
    dst           TEXT    NOT NULL,
    content_hash  BLOB    NOT NULL,
    status        TEXT    NOT NULL DEFAULT 'planned'
                  CHECK (status IN ('planned', 'done', 'failed', 'rolled_back')),
    error         TEXT,
    planned_at    INTEGER NOT NULL,
    done_at       INTEGER
);
CREATE INDEX ops_apply  ON ops (apply_id);
CREATE INDEX ops_status ON ops (status);
