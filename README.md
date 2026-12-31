# Postmortem

A local, single-user chess archive. Milestone 1 implements import and SQLite storage.
Replay, analysis, reports and training are future milestones.

## Import

Use a recent stable Rust toolchain with a native C/C++ build environment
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

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

Tests use local PGN and reduced JSON/NDJSON response fixtures. They never
contact either service. There is no TypeScript project in this milestone.

Licensed under GPL-3.0-or-later. See [LICENSE](LICENSE).
