-- Columns needed by `kerpic scan`. See ARCHITECTURE.md §5.

-- Where `taken_at` came from: file metadata (EXIF / video), the file name, or the mtime.
ALTER TABLE assets ADD COLUMN taken_at_source TEXT
    CHECK (taken_at_source IN ('metadata', 'filename', 'mtime'));
ALTER TABLE assets ADD COLUMN duration_ms  INTEGER;
ALTER TABLE assets ADD COLUMN motion_photo INTEGER NOT NULL DEFAULT 0 CHECK (motion_photo IN (0, 1));
ALTER TABLE assets ADD COLUMN ultra_hdr    INTEGER NOT NULL DEFAULT 0 CHECK (ultra_hdr IN (0, 1));
-- NULL until metadata has been read and the preview rendered; reset when the primary
-- file changes. Lets an interrupted scan resume.
ALTER TABLE assets ADD COLUMN indexed_at   INTEGER;
CREATE INDEX assets_pending ON assets (indexed_at) WHERE indexed_at IS NULL;

-- Last processing error for this file (e.g. a corrupt image), NULL when fine.
ALTER TABLE files ADD COLUMN error TEXT;
