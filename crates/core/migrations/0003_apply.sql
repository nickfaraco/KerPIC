-- Apply journal details. See ARCHITECTURE.md §7.

-- One row per Apply run (and per undo of a run, which is journaled the same way).
CREATE TABLE applies (
    id           INTEGER PRIMARY KEY,
    undoes       INTEGER REFERENCES applies (id),
    created_at   INTEGER NOT NULL,
    finished_at  INTEGER
);

-- Root + relative path of both ends, so `files` can be updated and reverted exactly.
ALTER TABLE ops ADD COLUMN src_root_id  INTEGER REFERENCES roots (id);
ALTER TABLE ops ADD COLUMN src_rel_path TEXT;
ALTER TABLE ops ADD COLUMN dst_root_id  INTEGER REFERENCES roots (id);
ALTER TABLE ops ADD COLUMN dst_rel_path TEXT;
