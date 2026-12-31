# Postmortem

A local, single-user chess archive and replay viewer with native Stockfish
analysis. Weakness reports and training are future milestones.

## Analyse

Download [Stockfish](https://stockfishchess.org/download/) for your CPU.
Put the executable on PATH as `stockfish` or set `stockfish_path` in
`postmortem.json` alongside your usernames. The configured path takes
priority. Forward slashes also work in Windows paths. Stockfish runs locally
and is separate from the app binary.

```json
{
  "stockfish_path": "C:/Tools/Stockfish/stockfish.exe",
  "workers": 2,
  "nodes": 20000,
  "review_nodes": 100000,
  "thresholds": [5, 10, 15]
}
```

From your archive directory, try `postmortem analyse --limit 5` to process
the five newest **pending** games. Repeating the command picks up the next
batch. Run `postmortem analyse` for all remaining games. For a source build,
use `cargo run --locked -- analyse --limit 5`. Start or refresh the viewer
after analysis. Look for **Analysed** in Archive.

- One or two workers by default, each with one search thread and a 16 MiB
  hash table. ETA uses elapsed time per completed game. Ctrl+C requests a
  stop after active searches. Each position commits immediately. A game
  appears as analysed only after both passes finish. Interrupted games
  reuse their cached positions on the next run.
- The cache keys include FEN, engine name/version, node budget and MultiPV.
  Each fixed-node search starts with cleared hash state. Position-only
  evaluation retains the halfmove clock but cannot infer prior repetitions.
  Search errors or a 45-second timeout trigger up to two restart attempts.
  Reduce node counts if a slow machine repeatedly times out.
- Every main-line position including the start is scored for White. The
  mover's loss is the fall in their winning chances, in percentage points.
  Mate is 100% for the winner. The default inclusive thresholds are 5 for
  inaccuracy, 10 for mistake and 15 for blunder. Candidates get deeper
  searches on both sides of the move with up to three principal variations.
  Only losses that still qualify and differ from the best move are marked.
  Changes to thresholds reuse scores. Changing engine version or budgets
  also queues games again. Existing results remain visible until replaced.

The graph shows White's winning chances. Click to jump to a position.
Squares, diamonds and triangles correspond to ?!, ? and ?? in the move list.
The arrow shows the best continuation for the **current** side to move.
Click its move name to hide it. **Instead** returns to the position before
the flagged move. Hover the suggested move for the line. **Evaluate position**
scores a trial variation, a temporary PGN position or an unanalysed position
on demand without adding a game to the archive.

## Replay

Run `cargo run --locked -- serve` or `postmortem serve`. The browser opens a
local Axum server on a free port on 127.0.0.1. The terminal prints the URL.
Press Ctrl+C there to stop it. The compiled binary embeds the Vite build,
including the board pieces. No separate frontend server is required.

The latest archived game opens with your side at the bottom when known.
Use **Archive** to search by player, opening or date. Without games, you can
play from the starting position. Use **Open PGN** to paste or choose a UTF-8
file, or drop one onto the workspace. Temporary replay accepts up to 32 MiB
per request and lets you choose among multiple games. It never writes games
to the database. Rust validates the main line. The browser reads annotations
and variations with chessops and renders the position with Chessground.

Click a move or use Left, Right, Home and End. Right and End follow the first
continuation of the current line. Select another branch in the move list.
Playback runs from 0.5× to 4×. Drag pieces or tap two squares to try a legal
move. Trial moves last until you switch games or reload. A dash means the
clock is unknown. The starting time comes from simple time controls, and
later times come from recorded clocks. Trial moves have no recorded clocks.

## Import

For source builds, install Node.js 24 with npm and a recent stable Rust toolchain with a native C/C++ build environment
(MSVC Build Tools and Windows SDK on Windows) and CMake. SQLite is bundled.
Run from the directory where you want your archive to live.

```powershell
cargo build --locked
cargo run --locked -- import "C:\Games\archive.pgn"
```

For a quick check, run `cargo run -- import tests/fixtures/mixed.pgn` twice.
Expect two added games on the first run and two duplicates on the second.
One illegal move and one variant are intentional. This writes to the same archive
as other imports. To try it separately, run the compiled executable from an empty
directory and pass the absolute PGN path.

For account sync or matching your games in files, create **postmortem.json**
in the working directory. Enter public usernames only. Blank or omitted entries
and the literal `<USERNAME>` are skipped.

```json
{
  "chess_com": "",
  "lichess": ""
}
```

Run `cargo run --locked -- import` or `postmortem import` with the binary on PATH.
Only account sync contacts the two public chess services. There is no sign-in
or telemetry. File import works offline. Configuration and **postmortem.sqlite3**
stay in the working directory. Close the program before copying the database.

## Import rules

- File import reads UTF-8 PGN. Conventional lines starting with `[Event ` delimit
  recovery units so damaged records can be skipped. Other multi-game files use
  the PGN parser's boundaries. A badly damaged headerless record can obscure
  the following game. The parser tolerates some unknown text. Only the main
  line is checked for legal moves. Comments and variations remain in the PGN,
  excluding surrounding whitespace and any byte order mark.
- Standard chess includes legal custom positions. Variants are counted separately.
  Missing metadata and clocks stay null. The opening comes from the supplied
  name or Chess.com opening URL. No opening database is inferred from moves.
- Account matches ignore case. File import checks both configured names. If
  neither side or both sides match, my_color stays null for replay only.
  Reimport a file after adding a username to fill in missing ownership.
- A provider game ID takes precedence. For files without one, selected headers,
  starting position and main-line moves form the key. Indistinguishable records
  collapse. Edited headers or exports missing a previously supplied ID can
  produce separate entries. The first saved PGN is retained.
- Chess.com requests are serial. The current UTC month is fetched every time,
  including when absent from the index. Past months are sealed after a clean
  fetch following rollover. Lichess streams NDJSON with embedded PGN and clocks.
  The next request starts one millisecond after the newest start time, capped
  at the earliest known unfinished game to avoid missing its eventual result.
  That case can re-fetch newer games. Duplicate keys keep them out of the archive.
- HTTP 429 retries wait at least 60, 120 and 240 seconds, honoring longer numeric
  Retry-After values. Failed downloads or invalid records leave that batch's
  checkpoint unchanged. Each valid game commits independently, so rerunning is safe.

## Development

`main.rs` dispatches the CLI. `config.rs` reads accounts. `online.rs` handles
both providers. `pgn.rs` combines pgn-reader with shakmaty. `storage.rs` applies
numbered migrations via SQLite user_version and writes games, moves (one-based
ply, SAN and milliseconds remaining), and per-account checkpoints.

`build.rs` runs npm ci on the first build and builds the UI when its inputs
change. After changing locked dependencies, run `npm --prefix ui ci`.
`server.rs` serves the embedded files, archive reads and temporary replay.

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo test -- --include-ignored
npm --prefix ui run check
node --test ui/tests/replay.test.mjs
```

Tests use local PGN and reduced JSON/NDJSON response fixtures. They never
contact either service. The optional `--include-ignored` run exercises the
configured Stockfish executable, including crash recovery and a short
import-to-replay check.

The board uses the Cburnett pieces distributed with
[@lichess-org/chessground](https://github.com/lichess-org/chessground).

Licensed under GPL-3.0-or-later. See [LICENSE](LICENSE).
