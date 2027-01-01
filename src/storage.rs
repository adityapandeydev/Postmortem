use crate::{
    config::Accounts,
    pgn::{self, Game},
};
use anyhow::{Result, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::Value;

pub fn migrate(db: &mut Connection) -> Result<()> {
    db.execute_batch("PRAGMA foreign_keys=ON; PRAGMA journal_mode=WAL;")?;
    let tx = db.transaction()?;
    let version: i64 = tx.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    ensure!(version <= 4, "database needs a newer Postmortem");
    if version == 0 {
        tx.execute_batch(include_str!("../migrations/001_import.sql"))?
    }
    if version < 2 {
        tx.execute_batch(include_str!("../migrations/002_analysis.sql"))?
    }
    if version < 3 {
        tx.execute_batch(include_str!("../migrations/003_report.sql"))?
    }
    if version < 4 {
        tx.execute_batch(include_str!("../migrations/004_training.sql"))?
    }
    tx.commit()?;
    Ok(())
}

fn identity(g: &Game, api: &Value) -> String {
    for url in [api["url"].as_str(), g.get("Link"), g.get("Site")]
        .into_iter()
        .flatten()
    {
        let path = url
            .split_once("://")
            .map_or(url, |(_, s)| s)
            .trim_start_matches("www.");
        if let Some(segment) = path
            .strip_prefix("lichess.org/")
            .and_then(|s| s.split(['/', '?', '#']).next())
            && matches!(segment.len(), 8 | 12)
            && let Some(id) = segment.get(..8)
            && id.bytes().all(|b| b.is_ascii_alphanumeric())
        {
            return format!("lichess:{id}");
        }
        for prefix in [
            "chess.com/game/",
            "chess.com/live/game/",
            "chess.com/daily/game/",
        ] {
            if let Some(path) = path.strip_prefix(prefix) {
                let kind = if url.contains("/daily/") {
                    "daily"
                } else {
                    "live"
                };
                if let Some(id) = path
                    .split(['/', '?', '#'])
                    .find(|s| s.parse::<u64>().is_ok())
                {
                    return format!("chess.com:{kind}:{id}");
                }
            }
        }
    }
    if let Some(id) = api["id"].as_str() {
        return format!("lichess:{id}");
    }
    let tags = [
        "White",
        "Black",
        "Date",
        "UTCDate",
        "UTCTime",
        "StartTime",
        "Event",
        "Site",
        "Round",
        "TimeControl",
        "FEN",
        "Result",
    ]
    .map(|k| g.get(k));
    let line: Vec<_> = g.moves.iter().map(|m| &m.0).collect();
    serde_json::json!([tags, line]).to_string()
}

#[derive(Default, Debug, PartialEq)]
pub struct Counts {
    pub added: usize,
    pub duplicates: usize,
    pub variants: usize,
    pub bad: usize,
}
pub struct Import<'a> {
    pub db: &'a Connection,
    pub accounts: &'a Accounts,
    pub counts: Counts,
}
impl Import<'_> {
    pub fn checkpoint(&self, key: &str) -> Result<i64> {
        Ok(self
            .db
            .query_row("SELECT value FROM checkpoints WHERE key=?", [key], |r| {
                r.get(0)
            })
            .optional()?
            .unwrap_or(0))
    }
    pub fn mark(&self, key: &str, value: i64) -> Result<()> {
        self.db.execute(
            "INSERT OR REPLACE INTO checkpoints VALUES (?,?)",
            params![key, value],
        )?;
        Ok(())
    }
    pub fn reject(&mut self, reason: impl std::fmt::Display) {
        eprintln!("Skipping game: {reason}");
        self.counts.bad += 1;
    }
    pub fn file(&mut self, mut reader: impl std::io::BufRead) -> Result<()> {
        // Isolate conventional Event-led records before handing them to the
        // parser. An unterminated comment must not swallow the next record.
        let mut record = Vec::new();
        let mut line = Vec::new();
        let mut has_event = false;
        loop {
            line.clear();
            if reader.read_until(b'\n', &mut line)? == 0 {
                break;
            }
            let header = line.trim_ascii_start();
            if header
                .strip_prefix(b"\xef\xbb\xbf")
                .unwrap_or(header)
                .starts_with(b"[Event ")
            {
                if has_event {
                    self.record(&record)?;
                    record.clear();
                }
                has_event = true;
            }
            record.extend_from_slice(&line);
        }
        self.record(&record)
    }
    fn record(&mut self, bytes: &[u8]) -> Result<()> {
        match std::str::from_utf8(bytes) {
            Ok(text) => self.ingest("file", text.trim_start_matches('\u{feff}'), &Value::Null),
            Err(e) => {
                self.reject(e);
                Ok(())
            }
        }
    }
    pub fn ingest(&mut self, source: &str, text: &str, api: &Value) -> Result<()> {
        let mut seen = false;
        let result = pgn::visit(text, |g, raw| {
            seen = true;
            if !g.standard() {
                self.counts.variants += 1;
                return Ok(());
            }
            if let Err(e) = g.validate() {
                self.reject(e);
                return Ok(());
            }
            let key = identity(&g, api);
            let tag = |k: &str| g.get(k);
            let rating = |k: &str| tag(k).and_then(|s| s.parse::<u32>().ok());
            let color = self.accounts.color(source, tag("White"), tag("Black"));
            let opening = tag("Opening")
                .or(api["opening"]["name"].as_str())
                .map(str::to_owned)
                .or_else(|| {
                    tag("ECOUrl")
                        .and_then(|url| url.split_once("/openings/"))
                        .map(|(_, s)| s.replace('-', " "))
                });
            let tx = self.db.unchecked_transaction()?;
            let inserted = tx.execute(
                "INSERT INTO games(identity,source,pgn,white,black,white_elo,black_elo,
                 my_color,result,termination,time_control,played_on,utc_time,opening,eco,start_fen)
                 VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?) ON CONFLICT(identity) DO NOTHING",
                params![
                    key,
                    source,
                    raw,
                    tag("White"),
                    tag("Black"),
                    rating("WhiteElo"),
                    rating("BlackElo"),
                    color,
                    tag("Result").unwrap_or("*"),
                    api["status"].as_str().or(tag("Termination")),
                    tag("TimeControl"),
                    tag("UTCDate").or(tag("Date")).map(|s| s.replace('.', "-")),
                    tag("UTCTime"),
                    opening,
                    tag("ECO"),
                    tag("FEN")
                ],
            )?;
            if inserted == 0 {
                tx.execute(
                    "UPDATE games SET my_color=coalesce(?,my_color) WHERE identity=?",
                    params![color, key],
                )?;
                tx.commit()?;
                self.counts.duplicates += 1;
                return Ok(());
            }
            let id = tx.last_insert_rowid();
            {
                let mut stmt = tx.prepare_cached("INSERT INTO moves VALUES(?,?,?,?)")?;
                for (index, (san, clock)) in g.moves.iter().enumerate() {
                    let ms = api["clocks"][index]
                        .as_i64()
                        .and_then(|n| n.checked_mul(10))
                        .or(*clock);
                    stmt.execute(params![id, index as i64 + 1, san, ms])?;
                }
            }
            tx.commit()?;
            self.counts.added += 1;
            Ok(())
        });
        if let Err(error) = result {
            if error.is::<std::io::Error>() {
                self.reject(error)
            } else {
                return Err(error);
            }
        } else if !seen {
            self.reject("empty PGN")
        }
        Ok(())
    }
}
