CREATE TABLE training_games (
    game_id INTEGER PRIMARY KEY REFERENCES games(id) ON DELETE CASCADE
);
CREATE TABLE puzzles (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    game_id INTEGER NOT NULL REFERENCES training_games(game_id) ON DELETE CASCADE,
    ply INTEGER NOT NULL,
    fen TEXT NOT NULL,
    answers TEXT NOT NULL,
    line TEXT NOT NULL,
    played TEXT NOT NULL,
    UNIQUE(game_id,ply)
);
CREATE INDEX puzzle_position ON puzzles(fen);
CREATE TABLE reviews (
    fen TEXT PRIMARY KEY,
    attempts INTEGER NOT NULL,
    streak INTEGER NOT NULL,
    due INTEGER NOT NULL
);

CREATE TRIGGER invalidate_puzzles AFTER INSERT ON analyses
BEGIN
    DELETE FROM training_games WHERE game_id=NEW.game_id;
END;
CREATE TRIGGER invalidate_player AFTER UPDATE OF my_color ON games
WHEN OLD.my_color IS NOT NEW.my_color
BEGIN
    DELETE FROM training_games WHERE game_id=NEW.id;
END;
PRAGMA user_version=4;
