use crate::{
    analysis,
    engine::{self, Line},
};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::Deserialize;
use serde_json::{Value, json};
use shakmaty::{CastlingMode, Chess, Position, fen::Fen, san::SanPlus, uci::UciMove};

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "lowercase")]
pub enum Action {
    Next,
    Answer { id: i64, attempts: i64, uci: String },
}

#[derive(Deserialize)]
struct Point {
    review: Option<Review>,
}
#[derive(Deserialize)]
struct Review {
    severity: String,
    before: Vec<Line>,
}

// Require the engine to show the boundary between good and inferior moves.
// If the third move is still close, an unseen fourth may be just as good.
fn solutions(pos: &Chess, review: &Review, played: &str) -> Option<Vec<String>> {
    let lines = &review.before;
    let legal = pos.legal_moves().len();
    if !matches!(review.severity.as_str(), "Mistake" | "Blunder")
        || legal < 2
        || lines.len() != legal.min(3)
    {
        return None;
    }
    let chance = |l: &Line| {
        if pos.turn().is_white() {
            l.white
        } else {
            100. - l.white
        }
    };
    let best = chance(&lines[0]);
    if best < 35. {
        return None;
    }
    let mut answers = Vec::new();
    let mut seen = Vec::new();
    let mut previous = best;
    for line in lines {
        let score = chance(line);
        if score > previous {
            return None;
        }
        previous = score;
        let m = line
            .pv
            .first()?
            .parse::<UciMove>()
            .ok()?
            .to_move(pos)
            .ok()?;
        let uci = UciMove::from_move(m, CastlingMode::Standard).to_string();
        if seen.contains(&uci) {
            return None;
        }
        seen.push(uci.clone());
        if best - score <= 3. {
            if uci == played {
                return None;
            }
            answers.push(uci);
        } else if best - score < 8. {
            return None;
        }
    }
    (answers.len() < lines.len()).then_some(answers)
}

fn prepare(db: &mut Connection) -> Result<()> {
    let ids = db
        .prepare(
            "SELECT a.game_id FROM analyses a JOIN games g ON g.id=a.game_id
         LEFT JOIN training_games t ON t.game_id=a.game_id
         WHERE g.my_color IS NOT NULL AND t.game_id IS NULL",
        )?
        .query_map([], |r| r.get::<_, i64>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for id in ids {
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if tx.execute("INSERT OR IGNORE INTO training_games VALUES(?)", [id])? == 0 {
            continue;
        }
        let (color, raw): (String, String) = tx.query_row(
            "SELECT my_color,positions FROM games JOIN analyses ON id=game_id WHERE id=?",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let points: Vec<Point> = serde_json::from_str(&raw)?;
        let boards = analysis::positions(&tx, id)?;
        ensure!(boards.len() == points.len(), "Stale analysis for game {id}");
        for (ply, point) in points.iter().enumerate().skip(1) {
            let Some(review) = &point.review else {
                continue;
            };
            let pos = &boards[ply - 1];
            if pos.turn().to_string() != color {
                continue;
            }
            let played: String = tx.query_row(
                "SELECT san FROM moves WHERE game_id=? AND ply=?",
                params![id, ply as i64],
                |r| r.get(0),
            )?;
            let original = played.parse::<SanPlus>()?.san.to_move(pos)?;
            let uci = UciMove::from_move(original, CastlingMode::Standard).to_string();
            if let Some(answers) = solutions(pos, review, &uci) {
                tx.execute(
                    "INSERT INTO puzzles(game_id,ply,fen,answers,line,played) VALUES(?,?,?,?,?,?)",
                    params![
                        id,
                        ply as i64,
                        engine::fen(pos),
                        serde_json::to_string(&answers)?,
                        review.before[0].san,
                        played
                    ],
                )?;
            }
        }
        tx.commit()?;
    }
    Ok(())
}

fn next(db: &mut Connection, now: i64) -> Result<Value> {
    prepare(db)?;
    let (total, due, upcoming): (i64, i64, Option<i64>) = db.query_row(
        "SELECT count(DISTINCT p.fen),count(DISTINCT p.fen) FILTER(WHERE coalesce(r.due,0)<=?1),
         min(r.due) FILTER(WHERE r.due>?1) FROM puzzles p LEFT JOIN reviews r USING(fen)",
        [now],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    let puzzle=db.query_row(
        "SELECT p.id,p.fen,coalesce(r.attempts,0) FROM puzzles p LEFT JOIN reviews r USING(fen)
         WHERE coalesce(r.due,0)<=? ORDER BY r.due IS NULL,r.due,p.game_id DESC,p.ply LIMIT 1",
        [now],|r|Ok(json!({"id":r.get::<_,i64>(0)?,"fen":r.get::<_,String>(1)?,"attempts":r.get::<_,i64>(2)?}))).optional()?;
    Ok(json!({"total":total,"due":due,"upcoming":upcoming,"puzzle":puzzle}))
}

fn interval(streak: i64) -> i64 {
    match streak {
        0 => 600,
        n => 86400 * (1i64 << (n - 1).min(5)),
    }
}

fn answer(db: &mut Connection, now: i64, id: i64, attempts: i64, uci: String) -> Result<Value> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let (fen, answers, line, played, game, ply): (String, String, String, String, i64, i64) = tx
        .query_row(
            "SELECT fen,answers,line,played,game_id,ply FROM puzzles WHERE id=?",
            [id],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            },
        )
        .optional()?
        .context("This puzzle changed. Load the next puzzle.")?;
    let (count, streak, due) = tx
        .query_row(
            "SELECT attempts,streak,due FROM reviews WHERE fen=?",
            [&fen],
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            },
        )
        .optional()?
        .unwrap_or_default();
    ensure!(
        count == attempts && due <= now,
        "Already reviewed. Load the next puzzle."
    );
    let pos: Chess = fen.parse::<Fen>()?.into_position(CastlingMode::Standard)?;
    let m = uci.parse::<UciMove>()?.to_move(&pos)?;
    let submitted = UciMove::from_move(m, CastlingMode::Standard).to_string();
    let accepted: Vec<String> = serde_json::from_str(&answers)?;
    let solved = accepted.contains(&submitted);
    let streak = if solved { streak + 1 } else { 0 };
    let due = now + interval(streak);
    let attempt = SanPlus::from_move(pos, m).to_string();
    tx.execute(
        "INSERT OR REPLACE INTO reviews(fen,attempts,streak,due) VALUES(?,?,?,?)",
        params![fen, count + 1, streak, due],
    )?;
    tx.commit()?;
    Ok(
        json!({"solved":solved,"attempt":attempt,"best":accepted[0],"line":line,"played":played,
        "game":game,"ply":ply,"due":due,"streak":streak}),
    )
}

pub fn handle(db: &mut Connection, action: Action) -> Result<Value> {
    let now = db.query_row("SELECT unixepoch()", [], |r| r.get(0))?;
    match action {
        Action::Next => next(db, now),
        Action::Answer { id, attempts, uci } => answer(db, now, id, attempts, uci),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{config::Accounts, storage};

    fn review() -> Value {
        json!({"severity":"Mistake","before":[
            {"white":60,"pv":["e2e4"],"san":"e4 e5"},
            {"white":57,"pv":["d2d4"],"san":"d4"},
            {"white":52,"pv":["c2c4"],"san":"c4"}
        ]})
    }

    #[test]
    fn require_clear_separation_and_confirmed_error() -> Result<()> {
        let pos = Chess::default();
        let mut r: Review = serde_json::from_value(review())?;
        let select = |r: &Review| solutions(&pos, r, "f2f3");
        assert_eq!(select(&r).unwrap(), ["e2e4", "d2d4"]);
        assert!(solutions(&pos, &r, "d2d4").is_none());
        r.before[2].white = 55.;
        assert!(select(&r).is_none());
        r.before[2].white = 57.;
        assert!(select(&r).is_none());
        r.before[2].white = 50.;
        r.severity = "Inaccuracy".into();
        assert!(select(&r).is_none());
        r.severity = "Blunder".into();
        r.before.pop();
        assert!(select(&r).is_none());
        Ok(())
    }

    #[test]
    fn black_scores_and_promotions() -> Result<()> {
        let pos: Chess = "7k/8/8/8/8/8/p7/7K b - - 0 1"
            .parse::<Fen>()?
            .into_position(CastlingMode::Standard)?;
        let mut r: Review = serde_json::from_value(review())?;
        for (line, (uci, white)) in
            r.before
                .iter_mut()
                .zip([("a2a1q", 0.), ("a2a1r", 2.), ("a2a1b", 50.)])
        {
            line.pv = vec![uci.into()];
            line.white = white;
        }
        assert_eq!(solutions(&pos, &r, "h8g8").unwrap(), ["a2a1q", "a2a1r"]);
        Ok(())
    }

    #[test]
    fn archive_to_review_and_reschedule() -> Result<()> {
        let mut db = Connection::open_in_memory()?;
        storage::migrate(&mut db)?;
        storage::Import {
            db: &db,
            accounts: &Accounts {
                chess_com: "player".into(),
                ..Default::default()
            },
            counts: Default::default(),
        }
        .file(&b"[White \"Player\"]\n[Black \"Other\"]\n\n1. f3 *"[..])?;
        let positions = json!([{},{"review":review()}]).to_string();
        let sql = "INSERT OR REPLACE INTO analyses VALUES(1,'engine','{}',?)";
        db.execute(sql, [&positions])?;
        let queue = next(&mut db, 100)?;
        assert_eq!(queue["due"], 1);
        let id = queue["puzzle"]["id"].as_i64().unwrap();
        assert!(queue["puzzle"].get("answers").is_none());
        assert!(answer(&mut db, 100, id, 0, "e2e5".into()).is_err());
        let missed = answer(&mut db, 100, id, 0, "f2f3".into())?;
        assert_eq!(missed["solved"], false);
        assert_eq!(missed["played"], "f3");
        assert_eq!(missed["line"], "e4 e5");
        assert_eq!(next(&mut db, 699)?["upcoming"], 700);
        assert!(answer(&mut db, 699, id, 1, "e2e4".into()).is_err());
        assert!(answer(&mut db, 700, id, 0, "e2e4".into()).is_err());
        let alt = answer(&mut db, 700, id, 1, "d2d4".into())?;
        assert_eq!(alt["solved"], true);
        assert_eq!(alt["due"], 87100);
        db.execute(sql, [&positions])?;
        assert_eq!(next(&mut db, 701)?["due"], 0);
        let rebuilt = next(&mut db, 87100)?["puzzle"]["id"].as_i64().unwrap();
        assert_ne!(id, rebuilt);
        assert_eq!(
            answer(&mut db, 87100, rebuilt, 2, "e2e4".into())?["due"],
            259900
        );
        assert_eq!(
            answer(&mut db, 259900, rebuilt, 3, "f2f3".into())?["due"],
            260500
        );
        assert_eq!(interval(20), 32 * 86400);
        db.execute("UPDATE games SET my_color='black'", [])?;
        assert_eq!(next(&mut db, 260500)?["total"], 0);
        Ok(())
    }
}
