-- The folder of each room under <root>/rooms. Rooms created before this
-- migration keep `room-<id>`; new rooms are named after their title.
ALTER TABLE rooms ADD COLUMN dir TEXT;
UPDATE rooms SET dir = 'room-' || id;
CREATE UNIQUE INDEX rooms_dir ON rooms (dir);
