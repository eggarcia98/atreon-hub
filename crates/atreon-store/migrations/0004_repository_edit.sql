ALTER TABLE repositories ADD COLUMN preferred_base TEXT;

-- A workspace serializes edits. Until commit the catalog still holds the
-- old ID and URL needed to reverse an interrupted move.
CREATE TABLE repository_edit (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    old_id TEXT NOT NULL,
    new_id TEXT NOT NULL,
    change_origin INTEGER NOT NULL CHECK (change_origin IN (0, 1))
) STRICT;
