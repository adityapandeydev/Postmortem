use crate::{
    engine::{Evaluator, Line, Stockfish, fen},
    storage,
};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use shakmaty::{CastlingMode, Chess, Color, Position, fen::Fen, san::SanPlus, uci::UciMove};
use std::{
    fs,
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
    thread,
    time::Instant,
};

static STOP: AtomicBool = AtomicBool::new(false);
const DATABASE: &str = "postmortem.sqlite3";

#[derive(Deserialize)]
#[serde(default)]
struct Settings {
    stockfish_path: String,
    workers: usize,
    nodes: u64,
    review_nodes: u64,
    thresholds: [f64; 3],
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            stockfish_path: "stockfish".into(),
            workers: thread::available_parallelism().map_or(1, |n| (n.get() / 2).clamp(1, 2)),
            nodes: 20000,
            review_nodes: 100000,
            thresholds: [5., 10., 15.],
        }
    }
}
impl Settings {
    fn load() -> Result<Self> {
        let mut s: Self = match fs::read_to_string("postmortem.json") {
            Ok(raw) => serde_json::from_str(&raw).context("Invalid postmortem.json")?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(e) => return Err(e.into()),
        };
        if s.stockfish_path.trim().is_empty() {
            s.stockfish_path = "stockfish".into()
        }
        let [a, b, c] = s.thresholds;
        ensure!(
            a > 0. && a < b && b < c && c <= 100.,
            "thresholds must be three increasing percentages in (0,100]"
        );
        ensure!(
            (1..=64).contains(&s.workers),
            "workers must be between 1 and 64"
        );
        ensure!(
            s.nodes >= 100 && s.review_nodes > s.nodes && s.review_nodes <= i64::MAX as u64,
            "Use nodes >= 100 and review_nodes > nodes"
        );
        Ok(s)
    }
    fn key(&self) -> String {
        json!({
            "nodes":self.nodes,
            "review_nodes":self.review_nodes,
            "thresholds":self.thresholds,
            "revision":1
        })
        .to_string()
    }
    fn classify(&self, loss: f64) -> Option<&'static str> {
        self.thresholds
            .iter()
            .rposition(|&limit| loss >= limit)
            .map(|i| ["Inaccuracy", "Mistake", "Blunder"][i])
    }
}

fn lost(before: f64, after: f64, mover: Color) -> f64 {
    match mover {
        Color::White => before - after,
        Color::Black => after - before,
    }
}

fn cached(
    db: &Connection,
    engine: &mut impl Evaluator,
    pos: &Chess,
    nodes: u64,
    pv: usize,
) -> Result<Vec<Line>> {
    let key = fen(pos);
    let existing: Option<String> = db
        .query_row(
            "SELECT lines FROM evaluations WHERE fen=? AND engine=? AND nodes=? AND multipv=?",
            params![key, engine.version(), nodes as i64, pv as i64],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(raw) = existing {
        return Ok(serde_json::from_str(&raw)?);
    }
    let lines = engine.evaluate(pos, nodes, pv)?;
    ensure!(!lines.is_empty(), "No engine evaluation");
    db.execute(
        "INSERT OR IGNORE INTO evaluations VALUES(?,?,?,?,?)",
        params![
            key,
            engine.version(),
            nodes as i64,
            pv as i64,
            serde_json::to_string(&lines)?
        ],
    )?;
    Ok(lines)
}

#[derive(Serialize)]
struct Point {
    score: Line,
    review: Option<Review>,
}
#[derive(Serialize)]
struct Review {
    severity: &'static str,
    loss: f64,
    before: Vec<Line>,
    after: Vec<Line>,
}

pub(crate) fn positions(db: &Connection, id: i64) -> Result<Vec<Chess>> {
    let start: Option<String> =
        db.query_row("SELECT start_fen FROM games WHERE id=?", [id], |r| r.get(0))?;
    let mut pos: Chess = match start {
        Some(f) => f.parse::<Fen>()?.into_position(CastlingMode::Standard)?,
        None => Chess::default(),
    };
    let mut boards = vec![pos.clone()];
    let mut moves = db.prepare("SELECT san FROM moves WHERE game_id=? ORDER BY ply")?;
    for row in moves.query_map([id], |r| r.get::<_, String>(0))? {
        let m = row?.parse::<SanPlus>()?.san.to_move(&pos)?;
        pos.play_unchecked(m);
        boards.push(pos.clone());
    }
    Ok(boards)
}

fn analyse_game(
    db: &Connection,
    engine: &mut impl Evaluator,
    s: &Settings,
    id: i64,
) -> Result<Option<(usize, usize)>> {
    let boards = positions(db, id)?;
    let mut points = Vec::with_capacity(boards.len());
    for pos in &boards {
        if STOP.load(Ordering::Relaxed) {
            return Ok(None);
        }
        let score = cached(db, engine, pos, s.nodes, 1)?.remove(0);
        points.push(Point {
            score,
            review: None,
        });
    }
    let mut flagged = 0;
    let mut confirmed = 0;
    for i in 1..boards.len() {
        if STOP.load(Ordering::Relaxed) {
            return Ok(None);
        }
        let pos = &boards[i - 1];
        let mover = pos.turn();
        if s.classify(lost(
            points[i - 1].score.white,
            points[i].score.white,
            mover,
        ))
        .is_none()
        {
            continue;
        }
        flagged += 1;
        let before = cached(db, engine, pos, s.review_nodes, 3)?;
        if STOP.load(Ordering::Relaxed) {
            return Ok(None);
        }
        let after = cached(db, engine, &boards[i], s.review_nodes, 3)?;
        let loss = lost(before[0].white, after[0].white, mover);
        if let Some(severity) = s.classify(loss) {
            // A best move cannot be a mistake, even if two searches disagree.
            if let Some(best) = before[0].pv.first() {
                let m = best.parse::<UciMove>()?.to_move(pos)?;
                if pos.clone().play(m)? == boards[i] {
                    continue;
                }
            }
            points[i].review = Some(Review {
                severity,
                loss,
                before,
                after,
            });
            confirmed += 1;
        }
    }
    db.execute(
        "INSERT OR REPLACE INTO analyses(game_id,engine,settings,positions) VALUES(?,?,?,?)",
        params![
            id,
            engine.version(),
            s.key(),
            serde_json::to_string(&points)?
        ],
    )?;
    Ok(Some((flagged, confirmed)))
}

pub fn evaluate_position(raw: &str) -> Result<Value> {
    let pos: Chess = raw.parse::<Fen>()?.into_position(CastlingMode::Standard)?;
    let s = Settings::load()?;
    let mut engine = Stockfish::connect(&s.stockfish_path)?;
    let lines = cached(
        &Connection::open(DATABASE)?,
        &mut engine,
        &pos,
        s.review_nodes,
        3,
    )?;
    Ok(json!({"score":lines[0],"engine":engine.version()}))
}

fn pending(db: &Connection, engine: &str, s: &Settings, limit: usize) -> Result<Vec<i64>> {
    let mut q = db.prepare(
        "SELECT g.id FROM games g LEFT JOIN analyses a ON g.id=a.game_id
         WHERE a.game_id IS NULL OR a.engine<>? OR a.settings<>?
         ORDER BY g.played_on DESC,g.utc_time DESC,g.id DESC LIMIT ?",
    )?;
    Ok(q.query_map(
        params![engine, s.key(), i64::try_from(limit).unwrap_or(-1)],
        |r| r.get(0),
    )?
    .collect::<rusqlite::Result<_>>()?)
}

pub fn run(limit: usize) -> Result<()> {
    let s = Settings::load()?;
    let mut db = Connection::open(DATABASE)?;
    storage::migrate(&mut db)?;
    ctrlc::set_handler(|| {
        STOP.store(true, Ordering::Relaxed);
        eprintln!("Stopping after active searches finish…");
    })?;
    let probe = Stockfish::connect(&s.stockfish_path)?;
    let ids = pending(&db, probe.version(), &s, limit)?;
    let workers = s.workers.min(ids.len());
    println!(
        "{} · {} pending games · {workers} workers · {} / {} nodes",
        probe.version(),
        ids.len(),
        s.nodes,
        s.review_nodes
    );
    drop(probe);
    let next = AtomicUsize::new(0);
    let done = AtomicUsize::new(0);
    let start = Instant::now();
    let worker = || -> Result<()> {
        let db = Connection::open(DATABASE)?;
        let mut engine = Stockfish::connect(&s.stockfish_path)?;
        while !STOP.load(Ordering::Relaxed) {
            let Some(&id) = ids.get(next.fetch_add(1, Ordering::Relaxed)) else {
                break;
            };
            let Some((flagged, confirmed)) =
                analyse_game(&db, &mut engine, &s, id).with_context(|| format!("Game {id}"))?
            else {
                break;
            };
            let count = done.fetch_add(1, Ordering::Relaxed) + 1;
            let eta = start.elapsed().as_secs_f64() * (ids.len() - count) as f64 / count as f64;
            println!(
                "{count}/{} · game {id} · {confirmed}/{flagged} flags confirmed · ETA {eta:.0}s",
                ids.len()
            );
        }
        Ok(())
    };
    thread::scope(|scope| -> Result<()> {
        let handles: Vec<_> = (0..workers).map(|_| scope.spawn(worker)).collect();
        for h in handles {
            h.join()
                .map_err(|_| anyhow::anyhow!("Analysis worker panicked"))??
        }
        Ok(())
    })?;
    if STOP.load(Ordering::Relaxed) {
        println!("Stopped. Run analyse again to resume from cached positions.")
    }
    Ok(())
}

#[cfg(test)]
pub(crate) fn configured_path() -> Result<String> {
    Ok(Settings::load()?.stockfish_path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{config::Accounts, storage::Import};

    fn fixture() -> Result<Connection> {
        let mut db = Connection::open_in_memory()?;
        storage::migrate(&mut db)?;
        let mut import = Import {
            db: &db,
            accounts: &Accounts {
                chess_com: "A".into(),
                ..Accounts::default()
            },
            counts: Default::default(),
        };
        import.file(&b"[White \"A\"]\n[Black \"B\"]\n\n1. f3 e5 2. g4 Qh4# 0-1"[..])?;
        assert_eq!(import.counts.added, 1);
        Ok(db)
    }

    #[derive(Default)]
    struct Fake {
        calls: usize,
        fail_at: Option<usize>,
    }
    impl Evaluator for Fake {
        fn version(&self) -> &str {
            "test engine"
        }
        fn evaluate(&mut self, pos: &Chess, _nodes: u64, pv: usize) -> Result<Vec<Line>> {
            self.calls += 1;
            ensure!(self.fail_at != Some(self.calls), "simulated interruption");
            let is_first = pos.fullmoves().get() == 1;
            // The shallow pass dislikes f3. Only g4 survives deeper review.
            let white = match (is_first, pos.turn(), pv) {
                (true, Color::Black, 1) => 38.,
                (false, Color::Black, _) => 0.,
                _ if pos.is_checkmate() => 0.,
                _ => 50.,
            };
            Ok(vec![Line {
                cp: None,
                mate: None,
                white,
                pv: vec![],
                san: String::new(),
            }])
        }
    }

    #[test]
    fn interrupted_game_resumes_and_drops_unconfirmed_losses() -> Result<()> {
        let db = fixture()?;
        let mut engine = Fake {
            fail_at: Some(4),
            ..Default::default()
        };
        let mut s = Settings::default();
        assert!(analyse_game(&db, &mut engine, &s, 1).is_err());
        assert_eq!(pending(&db, engine.version(), &s, 1)?, vec![1]);
        assert_eq!(
            db.query_row("SELECT count(*) FROM evaluations", [], |r| r
                .get::<_, i64>(0))?,
            3
        );
        engine.calls = 0;
        engine.fail_at = None;
        assert_eq!(analyse_game(&db, &mut engine, &s, 1)?, Some((3, 1)));
        assert_eq!(engine.calls, 6); // Two unfinished positions plus four distinct review positions.
        assert!(pending(&db, engine.version(), &s, 1)?.is_empty());
        assert_eq!(pending(&db, "different engine", &s, 1)?, vec![1]);
        s.thresholds = [6., 12., 18.];
        assert_eq!(pending(&db, engine.version(), &s, 1)?, vec![1]);
        analyse_game(&db, &mut engine, &s, 1)?;
        assert_eq!(engine.calls, 6);
        s.nodes += 1;
        analyse_game(&db, &mut engine, &s, 1)?;
        assert_eq!(engine.calls, 11);
        Ok(())
    }

    #[test]
    #[ignore = "requires native Stockfish"]
    fn native_import_to_replay() -> Result<()> {
        let db = fixture()?;
        let s = Settings {
            nodes: 1000,
            review_nodes: 5000,
            ..Settings::load()?
        };
        let mut engine = Stockfish::connect(&s.stockfish_path)?;
        analyse_game(&db, &mut engine, &s, 1)?;
        let data = crate::server::game(&db, 1)?;
        let points = data["analysis"]["points"].as_array().unwrap();
        assert_eq!(points.len(), 5);
        assert_eq!(points[4]["score"]["white"], 0.);
        assert_eq!(points[3]["review"]["severity"], "Blunder");
        assert_eq!(points[3]["review"]["before"].as_array().unwrap().len(), 3);
        assert_eq!(points[3]["review"]["after"][0]["pv"][0], "d8h4");
        let report = crate::report::build(&db, Default::default())?;
        assert_eq!(report["games"][0]["color"], "white");
        assert!(report["top"].as_array().unwrap().is_empty());
        assert!(
            report["evidence"]
                .as_array()
                .unwrap()
                .iter()
                .any(|entry| entry["mine"] == true
                    && entry["move"]["ply"] == 3
                    && entry["move"]["kind"] == "Allowed mate")
        );
        Ok(())
    }
    #[test]
    fn mover_perspective_and_threshold_edges() {
        let s = Settings::default();
        assert_eq!(s.classify(lost(65., 50., Color::White)), Some("Blunder"));
        assert_eq!(s.classify(lost(65., 50., Color::Black)), None);
        assert_eq!(s.classify(lost(35., 45., Color::Black)), Some("Mistake"));
        assert_eq!(s.classify(lost(35., 45., Color::White)), None);
        assert_eq!(s.classify(5.), Some("Inaccuracy"));
        assert_eq!(s.classify(4.999), None);
        assert_eq!(s.classify(14.999), Some("Mistake"));
        assert_eq!(s.classify(lost(100., 0., Color::White)), Some("Blunder"));
    }
}
