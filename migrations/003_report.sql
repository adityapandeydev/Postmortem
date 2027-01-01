CREATE TABLE classified (
    game_id INTEGER PRIMARY KEY REFERENCES games(id) ON DELETE CASCADE,
    events TEXT NOT NULL
);

CREATE TRIGGER reset_classification AFTER INSERT ON analyses
BEGIN
    DELETE FROM classified WHERE game_id = NEW.game_id;
END;

PRAGMA user_version=3;
