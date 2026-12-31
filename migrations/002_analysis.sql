CREATE TABLE evaluations (
    fen TEXT NOT NULL, engine TEXT NOT NULL, nodes INTEGER NOT NULL,
    multipv INTEGER NOT NULL, lines TEXT NOT NULL,
    PRIMARY KEY(fen,engine,nodes,multipv)
) WITHOUT ROWID;

CREATE TABLE analyses (
    game_id INTEGER PRIMARY KEY REFERENCES games(id) ON DELETE CASCADE,
    engine TEXT NOT NULL, settings TEXT NOT NULL, positions TEXT NOT NULL
);
PRAGMA user_version=2;
