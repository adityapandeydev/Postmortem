use crate::{analysis, engine::Line, tactics};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use shakmaty::{Chess, Position, san::SanPlus};
use std::collections::{BTreeMap, BTreeSet};

const MIN_GAMES: usize = 10;
const MIN_HITS: usize = 3;

#[derive(Deserialize)]
struct Reviewed {
    before: Vec<Line>,
    after: Vec<Line>,
    loss: f64,
    severity: String,
}
#[derive(Deserialize)]
struct Point {
    score: Line,
    review: Option<Reviewed>,
}

#[derive(Serialize, Deserialize)]
struct Event {
    ply: usize,
    number: u32,
    color: String,
    san: String,
    phase: String,
    ending: Option<String>,
    state: String,
    kind: String,
    start: Option<i64>,
    left: Option<i64>,
    spent: Option<i64>,
    loss: f64,
    severity: String,
    best: String,
}

#[derive(Default, Serialize, Deserialize)]
struct Facts {
    events: Vec<Event>,
    // Count games reaching a situation even if every move was good.
    exposure: BTreeMap<String, BTreeSet<String>>,
}

fn phase(pos: &Chess) -> (&'static str, Option<&'static str>) {
    let b = pos.board();
    let minors = (b.knights() | b.bishops()).count();
    let rooks = b.rooks().count();
    let queens = b.queens().count();
    if 3 * minors + 5 * rooks + 9 * queens <= 20 {
        let end = match (minors, rooks, queens) {
            (0, 0, 0) => "Pawn",
            (0, _, 0) => "Rook",
            (_, 0, 0) => "Minor piece",
            (0, 0, _) => "Queen",
            _ => "Other",
        };
        ("Endgame", Some(end))
    } else if pos.fullmoves().get() <= 10 {
        ("Opening", None)
    } else {
        ("Middlegame", None)
    }
}

fn state(white: f64, is_white: bool) -> &'static str {
    let chance = if is_white { white } else { 100. - white };
    if chance >= 70. {
        "Winning"
    } else if chance <= 30. {
        "Losing"
    } else {
        "Equal"
    }
}

fn timing(tc: &str) -> Option<(i64, i64)> {
    let (base, bonus) = tc.split_once('+').unwrap_or((tc, "0"));
    let millis = |s: &str| s.parse::<u32>().ok().map(|n| i64::from(n) * 1000);
    Some((millis(base)?, millis(bonus)?))
}
fn pressure(time: Option<i64>) -> Option<&'static str> {
    time.map(|ms| {
        if ms < 30000 {
            "Under 30 seconds"
        } else if ms < 60000 {
            "30–59 seconds"
        } else {
            "At least one minute"
        }
    })
}

fn classify(db: &Connection, id: i64, tc: &str, raw: &str) -> Result<Facts> {
    let points: Vec<Point> = serde_json::from_str(raw)?;
    let boards = analysis::positions(db, id)?;
    ensure!(points.len() == boards.len(), "Game {id} has stale analysis");
    let custom: bool = db.query_row(
        "SELECT start_fen IS NOT NULL FROM games WHERE id=?",
        [id],
        |r| r.get(0),
    )?;
    let control = timing(tc);
    let mut clocks = [control.filter(|_| !custom).map(|c| c.0); 2];
    let mut result = Facts::default();
    let mut stmt = db.prepare("SELECT ply,san,clock_ms FROM moves WHERE game_id=? ORDER BY ply")?;
    let mut rows = stmt.query([id])?;
    while let Some(row) = rows.next()? {
        let ply = row.get::<_, i64>(0)? as usize;
        let pos = &boards[ply - 1];
        let white = pos.turn().is_white();
        let color = pos.turn().to_string();
        let clock = &mut clocks[usize::from(white)];
        let start = *clock;
        let left: Option<i64> = row.get(2)?;
        *clock = left;
        let (phase, end) = phase(pos);
        let exposure = result.exposure.entry(color.clone()).or_default();
        exposure.insert(phase.into());
        if let Some(e) = end {
            exposure.insert(e.into());
        }
        if let Some(t) = pressure(start) {
            exposure.insert(t.into());
        }
        let review = points[ply].review.as_ref();
        let prior = review
            .and_then(|r| r.before.first())
            .or_else(|| points[ply - 1].review.as_ref()?.after.first())
            .unwrap_or(&points[ply - 1].score);
        let state = state(prior.white, white);
        exposure.insert(state.into());
        let Some(r) = review else { continue };
        let reply = r.after.first().context("Missing engine reply")?;
        let san: String = row.get(1)?;
        let played = san.parse::<SanPlus>()?.san.to_move(pos)?;
        let kind = tactics::classify(pos, played, &boards[ply], prior, reply);
        let spent = start
            .zip(left)
            .zip(control)
            .and_then(|((a, b), (_, inc))| a.checked_add(inc)?.checked_sub(b))
            .filter(|v| *v >= 0);
        result.events.push(Event {
            ply,
            number: pos.fullmoves().get(),
            color,
            san,
            phase: phase.into(),
            ending: end.map(str::to_owned),
            state: state.into(),
            kind: kind.into(),
            left,
            spent,
            loss: r.loss,
            severity: r.severity.clone(),
            best: prior
                .san
                .split_whitespace()
                .next()
                .unwrap_or_default()
                .into(),
            start,
        });
    }
    Ok(result)
}

fn facts(db: &Connection, id: i64, tc: &str) -> Result<Facts> {
    if let Some(raw) = db
        .query_row("SELECT events FROM classified WHERE game_id=?", [id], |r| {
            r.get::<_, String>(0)
        })
        .optional()?
    {
        return Ok(serde_json::from_str(&raw)?);
    }
    let raw: String = db.query_row(
        "SELECT positions FROM analyses WHERE game_id=?",
        [id],
        |r| r.get(0),
    )?;
    let facts = classify(db, id, tc, &raw)?;
    // Avoid caching an outdated result if a worker replaced this game mid-read.
    db.execute("INSERT OR IGNORE INTO classified SELECT game_id,? FROM analyses WHERE game_id=? AND positions=?",
        params![serde_json::to_string(&facts)?,id,raw])?;
    Ok(facts)
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Filter {
    from: String,
    to: String,
    color: String,
    control: String,
}

#[derive(Default)]
struct Group {
    games: usize,
    hits: usize,
    mine: Vec<usize>,
    others: Vec<usize>,
    loss: f64,
    dated: Vec<f64>,
}

fn trend(values: &[f64]) -> String {
    if values.len() < MIN_GAMES {
        return "Too few games".into();
    }
    let mean = |slice: &[f64]| slice.iter().sum::<f64>() / slice.len() as f64;
    let (early, recent) = values.split_at(values.len() / 2);
    let diff = mean(recent) - mean(early);
    if diff.abs() < 0.5 {
        "Steady".into()
    } else if diff < 0. {
        format!("Improving by {:.1}", -diff)
    } else {
        format!("Worsening by {diff:.1}")
    }
}

fn failed(color: &str, result: &str) -> bool {
    match result {
        "1/2-1/2" => true,
        "1-0" => color == "black",
        "0-1" => color == "white",
        _ => false,
    }
}

pub fn build(db: &Connection, filter: Filter) -> Result<Value> {
    let mut query = db.prepare(
        "SELECT g.id,white,black,my_color,played_on,time_control,COALESCE(opening,eco),result
         FROM games g JOIN analyses a ON g.id=a.game_id
         WHERE my_color IS NOT NULL AND (?1='' OR played_on>=?1) AND (?2='' OR played_on<=?2)
         AND (?3='' OR my_color=?3) AND (?4='' OR time_control=?4)
         ORDER BY played_on,utc_time,g.id",
    )?;
    let games = query
        .query_map(
            params![filter.from, filter.to, filter.color, filter.control],
            |r| {
                let text = |i: usize| r.get::<_, Option<String>>(i).map(Option::unwrap_or_default);
                Ok((
                    r.get::<_, i64>(0)?,
                    text(1)?,
                    text(2)?,
                    text(3)?,
                    text(4)?,
                    text(5)?,
                    text(6)?,
                    text(7)?,
                ))
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let controls = db
        .prepare(
            "SELECT DISTINCT time_control FROM games JOIN analyses ON game_id=id
         WHERE my_color IS NOT NULL AND time_control IS NOT NULL ORDER BY 1",
        )?
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut groups: BTreeMap<(&str, String), Group> = BTreeMap::new();
    let mut evidence = Vec::new();
    let mut list = Vec::new();
    let mut total = 0;
    let mut opponents = 0;
    let mut winning_games = 0;
    let mut not_won = 0;
    for (index, (id, white, black, color, date, control, opening, result)) in
        games.iter().enumerate()
    {
        let facts = facts(db, *id, control)?;
        let mut keys = BTreeSet::new();
        let mut local = BTreeMap::<_, Vec<_>>::new();
        let mut errors = 0;
        for e in facts.events {
            let mine = e.color == *color;
            if mine {
                errors += 1;
                total += 1
            } else {
                opponents += 1
            }
            let mut categories = vec![
                ("Phase", e.phase.clone()),
                ("Tactic", e.kind.clone()),
                ("State", e.state.clone()),
            ];
            if !opening.is_empty() {
                categories.push(("Opening", format!("{opening} as {color}")))
            }
            if let Some(end) = &e.ending {
                categories.push(("Endgame", end.clone()))
            }
            if let Some(t) = pressure(e.start) {
                categories.push(("Clock", t.into()))
            }
            if e.state == "Winning" && failed(&e.color, result) {
                categories.push(("Conversion", "Winning positions in games not won".into()))
            }
            for key in categories {
                if mine {
                    keys.insert(key.clone());
                }
                local
                    .entry(key)
                    .or_default()
                    .push((evidence.len(), mine, e.loss));
            }
            evidence.push(json!({"game":index,"mine":mine,"move":e}));
        }
        if let Some(context) = facts.exposure.get(color) {
            for name in context {
                let category = match name.as_str() {
                    "Opening" | "Middlegame" | "Endgame" => "Phase",
                    "Winning" | "Losing" | "Equal" => "State",
                    "Pawn" | "Rook" | "Minor piece" | "Queen" | "Other" => "Endgame",
                    _ => "Clock",
                };
                keys.insert((category, name.clone()));
            }
            if context.contains("Winning") && matches!(result.as_str(), "1-0" | "0-1" | "1/2-1/2") {
                winning_games += 1;
                not_won += usize::from(failed(color, result));
                keys.insert(("Conversion", "Winning positions in games not won".into()));
            }
        }
        if !opening.is_empty() {
            keys.insert(("Opening", format!("{opening} as {color}")));
        }
        for kind in [
            "Hung piece",
            "Missed mate",
            "Allowed mate",
            "Missed fork",
            "Missed pin",
            "Missed skewer",
            "Missed discovered attack",
            "Missed free capture",
            "Unclassified",
        ] {
            keys.insert(("Tactic", kind.into()));
        }
        for key in keys {
            let ids = local.remove(&key).unwrap_or_default();
            let g = groups.entry(key).or_default();
            g.games += 1;
            let mut loss = 0.;
            for (i, mine, points) in ids {
                if mine {
                    g.mine.push(i);
                    loss += points;
                } else {
                    g.others.push(i)
                }
            }
            g.hits += usize::from(loss > 0.);
            g.loss += loss;
            if !date.is_empty() && !date.contains('?') {
                g.dated.push(loss)
            }
        }
        list.push(json!({
            "id":id,"white":white,"black":black,"color":color,"date":date,
            "control":control,"opening":opening,"result":result,"errors":errors
        }));
    }
    let mut ranked = Vec::new();
    for ((category, name), g) in groups {
        if g.mine.is_empty() && g.others.is_empty() && category != "Conversion" {
            continue;
        }
        let games = g.games;
        let strong = games >= MIN_GAMES && g.hits >= MIN_HITS;
        let rate = g.mine.len() as f64 / games as f64;
        let comparison = g.others.len() as f64 / games as f64;
        let summary = match category {
            "Phase" => format!("in the {}", name.to_lowercase()),
            "Opening" => format!("in {name}"),
            "Endgame" => format!("in {} endgames", name.to_lowercase()),
            "Clock" => format!("with {} left", name.to_lowercase()),
            "State" => format!("from {} positions", name.to_lowercase()),
            "Conversion" => "from winning positions in games you drew or lost".into(),
            _ => format!("classified as “{name}”"),
        };
        let sentence = format!(
            "You made {} errors {summary} across {games} games, compared with {} by your opponents.",
            g.mine.len(),
            g.others.len()
        );
        ranked.push(
            json!({"category":category,"name":name,"games":games,"hits":g.hits,
            "strong":strong,"loss":g.loss,"rate":rate,"comparison":comparison,
            "mine":g.mine,"others":g.others,"trend":trend(&g.dated),"sentence":sentence}),
        );
    }
    ranked.sort_by(|a, b| {
        b["loss"]
            .as_f64()
            .unwrap()
            .total_cmp(&a["loss"].as_f64().unwrap())
    });
    let top: Vec<_> = ranked
        .iter()
        .enumerate()
        .filter(|(_, v)| {
            v["strong"] == true
                && v["name"] != "Unclassified"
                && v["rate"].as_f64() > v["comparison"].as_f64()
        })
        .map(|(i, _)| i)
        .take(3)
        .collect();
    Ok(json!({
        "groups":ranked,"games":list,"evidence":evidence,"top":top,
        "controls":controls,"total":total,"opponents":opponents,
        "minimum":MIN_GAMES,"hits":MIN_HITS,"winning":winning_games,"notWon":not_won
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage;
    use shakmaty::{CastlingMode, fen::Fen};

    #[test]
    fn material_phase_and_clock_boundaries() {
        assert_eq!(phase(&Chess::default()), ("Opening", None));
        for (rank, expected) in [
            ("8", "Pawn"),
            ("1R6", "Rook"),
            ("1N6", "Minor piece"),
            ("1Q6", "Queen"),
            ("1RN5", "Other"),
        ] {
            let pos: Chess = format!("6k1/p7/8/8/8/8/{rank}/K7 w - - 0 22")
                .parse::<Fen>()
                .unwrap()
                .into_position(CastlingMode::Standard)
                .unwrap();
            assert_eq!(phase(&pos), ("Endgame", Some(expected)));
        }
        assert_eq!(state(30., false), "Winning");
        assert_eq!(state(70., false), "Losing");
        assert_eq!(state(50., true), "Equal");
        assert_eq!(pressure(None), None);
        assert_eq!(pressure(Some(29999)), Some("Under 30 seconds"));
        assert_eq!(pressure(Some(30000)), Some("30–59 seconds"));
        assert_eq!(timing("180+2"), Some((180000, 2000)));
        assert_eq!(timing("1/86400"), None);
    }

    fn sample() -> Result<Connection> {
        let mut db = Connection::open_in_memory()?;
        storage::migrate(&mut db)?;
        let score = json!({"white":75.0,"cp":300,"mate":null,"pv":["e2e4"],"san":"e4"});
        let reply = json!({"white":52.0,"cp":22,"mate":null,"pv":["e7e5"],"san":"e5"});
        let review = json!({"before":[score],"after":[reply],"loss":23.0,"severity":"Blunder"});
        for day in 1..=12 {
            let color = match day {
                11 => Some("black"),
                12 => None,
                _ => Some("white"),
            };
            db.execute("INSERT INTO games(id,identity,source,pgn,white,black,my_color,played_on,time_control,result,opening)
              VALUES (?1,?2,'file','1. f3 e5 *','A','B',?3,?4,?5,'0-1','Barnes')",
              params![day,day.to_string(),color,format!("2026-01-{day:02}"),if day==11{"60"}else{"180+2"}])?;
            db.execute("INSERT INTO moves VALUES (?,1,'f3',177000)", [day])?;
            db.execute("INSERT INTO moves VALUES (?,2,'e5',NULL)", [day])?;
            let points = json!([{"score":score},{"score":reply,"review":if day<=3 || day>=11{Some(&review)}else{None}},{"score":reply}]);
            db.execute(
                "INSERT INTO analyses VALUES (?,'engine','{}',?)",
                params![day, points.to_string()],
            )?;
        }
        Ok(db)
    }

    #[test]
    fn paired_games_filters_trends_and_cache() -> Result<()> {
        let db = sample()?;
        let all = build(&db, Filter::default())?;
        assert_eq!(all["games"].as_array().unwrap().len(), 11);
        assert_eq!(all["total"], 3);
        assert_eq!(all["opponents"], 1);
        assert_eq!(all["winning"], 10);
        assert_eq!(all["notWon"], 10);
        assert_eq!(all["evidence"][0]["move"]["spent"], 5000);
        let white = build(
            &db,
            Filter {
                color: "white".into(),
                ..Default::default()
            },
        )?;
        assert_eq!(white["opponents"], 0);
        assert_eq!(white["top"].as_array().unwrap().len(), 3);
        let row = &white["groups"][0];
        assert_eq!(row["games"], 10);
        assert_eq!(row["hits"], 3);
        assert_eq!(row["rate"], 0.3);
        assert_eq!(row["loss"], 69.);
        assert_eq!(row["trend"], "Improving by 13.8");
        let narrow = build(
            &db,
            Filter {
                from: "2026-01-01".into(),
                to: "2026-01-09".into(),
                control: "180+2".into(),
                ..Default::default()
            },
        )?;
        assert_eq!(narrow["games"].as_array().unwrap().len(), 9);
        assert_eq!(narrow["top"], json!([]));
        assert_eq!(narrow["groups"][0]["strong"], false);
        let quick = build(
            &db,
            Filter {
                control: "60".into(),
                ..Default::default()
            },
        )?;
        assert_eq!(quick["opponents"], 1);
        assert_eq!(quick["total"], 0);
        assert_eq!(quick["games"].as_array().unwrap().len(), 1);
        db.execute(
            "INSERT OR REPLACE INTO analyses SELECT * FROM analyses WHERE game_id=1",
            [],
        )?;
        assert_eq!(
            db.query_row("SELECT count(*) FROM classified WHERE game_id=1", [], |r| r
                .get::<_, i64>(0))?,
            0
        );
        Ok(())
    }
}
