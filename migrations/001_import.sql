CREATE TABLE games (
 id INTEGER PRIMARY KEY,
 identity TEXT NOT NULL UNIQUE,
 source TEXT NOT NULL,
 pgn TEXT NOT NULL,
 white TEXT, black TEXT, white_elo INTEGER, black_elo INTEGER,
 my_color TEXT CHECK(my_color IN ('white','black')),
 result TEXT, termination TEXT, time_control TEXT,
 played_on TEXT, utc_time TEXT, opening TEXT, eco TEXT, start_fen TEXT
);
CREATE TABLE moves (
 game_id INTEGER NOT NULL REFERENCES games(id) ON DELETE CASCADE,
 ply INTEGER NOT NULL, san TEXT NOT NULL, clock_ms INTEGER,
 PRIMARY KEY(game_id,ply)
) WITHOUT ROWID;
CREATE TABLE checkpoints (
 key TEXT PRIMARY KEY,
 value INTEGER NOT NULL
);
PRAGMA user_version=1;
