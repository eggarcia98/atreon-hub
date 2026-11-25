-- Instance identity. Exactly one row; it binds this database to the
-- instance ID in config.toml so a config cannot be pointed at another
-- instance's database.
CREATE TABLE instance (
    singleton     INTEGER PRIMARY KEY CHECK (singleton = 1),
    instance_id   TEXT    NOT NULL,
    instance_name TEXT    NOT NULL,
    created_at    TEXT    NOT NULL
) STRICT;
