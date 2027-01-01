# Postmortem

I built Postmortem as a local chess archive and analysis tool for one player.
It imports standard chess games from Chess.com, Lichess and PGN files, runs
Stockfish on both sides of each game, and shows the results on a replay board.
The report compares recurring errors with those of the opponents in the same games.
Training turns selected mistakes from my games into puzzles on the replay board.

The application is a single Rust executable with an embedded React and
TypeScript interface. SQLite holds the archive. Stockfish runs as a separate
native process. Only account imports need a network connection.

## How a game moves through the system

I keep two representations of each game. The original PGN preserves comments,
nested variations and the starting position. A second table stores one row
per half-move, with the move in standard algebraic notation and the remaining
clock time in milliseconds when available.

The importer uses `pgn-reader` to read the game and `shakmaty` to check the
main line against the rules of chess. A game can start from a custom FEN.
The importer counts unsupported variants separately and skips illegal games.

Chess.com imports read monthly archives in sequence and fetch the current
month again on each run. Lichess imports stream games from the last saved
timestamp, keeping unfinished games in the next request. Each game commits
independently. The importer identifies duplicates by the provider's game ID
when available. For other PGNs it uses selected headers, the starting
position and the main line.

## How I score a move

The first pass evaluates the starting position and every position after a
move. Each Stockfish worker uses one search thread and a fixed budget of
20,000 nodes per position. The Rust process communicates with Stockfish over
the Universal Chess Interface (UCI).

Stockfish reports a score for the side to move. I convert each score to
White's perspective before comparing adjacent positions. For a score of
`cp` centipawns, White's estimated winning chance is
`100 / (1 + exp(-0.00368208 × cp))` percent. A forced mate gives the winning
side 100% and the losing side 0%.

For example, if White's chance rises from 40% to 55% after Black moves,
Black's chance has fallen from 60% to 45%. The loss belongs to Black and
measures 15 percentage points.

The default thresholds are 5 points for an inaccuracy, 10 for a mistake and
15 for a blunder. For each candidate, the second pass searches the positions
before and after the move at 100,000 nodes each, requesting up to three
continuations with MultiPV. The move gets a mark only if the deeper search
still finds a qualifying loss and recommends a different move.

SQLite caches each search by FEN, engine version, node count and MultiPV.
An interrupted run can reuse completed searches, even partway through a
game. Changing the thresholds reuses the same scores. One limitation of
evaluating a position from FEN is that prior repetitions are unavailable.

## Replay

`postmortem serve` starts an Axum server on a free port at `127.0.0.1` and
opens the browser. The board uses Chessground. The browser uses chessops
to follow PGN variations and try legal moves without changing the saved game.

The graph plots White's winning chances. Selecting a point moves the board
to that position. The arrow shows the best move for the side to play.
Selecting **Instead** on a marked move steps back one position and shows
the alternative Stockfish found. **Evaluate position** runs a search on
demand, including on a variation played on the board.

Pasting or dropping a PGN into the viewer opens it temporarily. The
`import` command adds games to the archive.

## How the report counts errors

Open **Report** to filter analysed games by date, time control or the color
you played. Only games with a matched username count. Select a finding to
inspect both players' moves, then select a move to open the position before
it. The next move in replay shows what happened. Reload after a batch of
new analyses to refresh the report.

I rank patterns by the sum of percentage points lost on confirmed errors.
An error can appear in several rows. The denominator for each rate is the
number of games in which you reached that situation, including games where
you made no errors there. The comparison counts the opponents' corresponding
errors in those same games. For openings, color refers to your side of the
pairing. For tactics, every game counts.

The report highlights up to three patterns where your rate exceeds the
opponent rate, with at least ten relevant games and errors in at least
three of them. Smaller samples are tentative. These are descriptive rules,
not statistical significance tests. Trends compare the average loss per
game in the earlier and later halves of at least ten dated games. Changes
under half a percentage point per game are shown as steady.

I use the position before the move for each classification.

- The opening lasts through move ten. An endgame takes precedence when
  both sides together have at most 20 points of non-pawn material, counting
  minor pieces as 3, rooks as 5 and queens as 9. Mixed endings are Other.
- Winning means at least 70% for the mover and losing means at most 30%.
  The conversion row counts errors from winning positions in games the
  player later drew or lost. The win count includes all completed games
  where you reached that threshold on your turn.
- Time pressure uses the clock before the move. For simple controls, time
  spent is the previous clock plus increment minus the new clock. Unknown
  values stay blank and missing starting clocks stay out of clock groups.
- The tactical rules check Stockfish's line against legal positions.
  A hung piece requires an immediate capture without a legal recapture.
  Mate labels require a change in the forced outcome. Forks, pins, skewers
  and discovered attacks require the line to collect material on the next
  turn. A missed free capture requires no immediate legal recapture.
  Ambiguous moves remain unclassified and never lead the report.

SQLite caches the classifications on first use and invalidates them when
analysis replaces a game's results.

## Training

When I open **Train**, the app reads the deeper Stockfish searches for my
confirmed mistakes and blunders. It stores the position before each move,
the move I played, the best continuation and the accepted moves in SQLite.
Grading works offline without starting Stockfish.

I require at least two legal moves and a winning chance of at least 35% for
the best move. I accept moves within 3 percentage points of the best and
require the next move to be at least 8 points behind the best. If all three
engine lines qualify, I skip the position because a fourth move could be
equally good. I also skip positions where my original move qualifies.

Play one move to see the result. **View game** opens the replay immediately
before the mistake. A miss resets the streak and brings the position back
in 10 minutes. A correct answer schedules it for the next day, then doubles
the interval on each success up to 32 days. Due reviews come before new
puzzles. The schedule belongs to the full FEN, so reanalysing a game
refreshes its answers and preserves reviews for unchanged positions.

## Running from source

The build uses stable Rust, Node.js 24 with npm, CMake and a native C/C++
toolchain. On Windows I use MSVC Build Tools and the Windows SDK. Cargo
builds the bundled SQLite library and runs Vite to package the interface.

```sh
cargo build --locked
cargo run --locked -- import games.pgn
cargo run --locked -- analyse --limit 5
cargo run --locked -- serve
```

The program reads `postmortem.json` and creates `postmortem.sqlite3` in
the working directory. File import and replay work without configuration.
For analysis, install [Stockfish](https://stockfishchess.org/download/)
and put it on PATH or set `stockfish_path` to the executable.

```json
{
  "chess_com": "",
  "lichess": "",
  "stockfish_path": "",
  "workers": 2,
  "nodes": 20000,
  "review_nodes": 100000,
  "thresholds": [5, 10, 15]
}
```

Run `postmortem import` without a file to sync the configured public
usernames. Blank entries are skipped. `postmortem analyse --limit 5` takes
the five newest pending games. Omit the limit to process the whole queue.
Press Ctrl+C to stop the server or request a stop after active searches.

## Checks

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
npm --prefix ui run check
node --test ui/tests/replay.test.mjs
```

The import tests use saved responses. With Stockfish installed,
`cargo test -- --include-ignored` also checks engine recovery and the
path from PGN import through analysis to replay and the report.

The project is licensed under GPL-3.0-or-later. The board uses the Cburnett
pieces distributed with [Chessground](https://github.com/lichess-org/chessground).
