use crate::{pgn, storage};
use anyhow::Result;
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Path, Request},
    http::{StatusCode, header},
    middleware::{self, Next},
    response::{Html, Response},
    routing::{get, post},
};
use rusqlite::{Connection, OptionalExtension};
use serde_json::{Value, json};

const DATABASE: &str = "postmortem.sqlite3";
type Reply = Result<Json<Value>, (StatusCode, String)>;

fn archive(db: &Connection) -> rusqlite::Result<Value> {
    let mut query = db.prepare(
        "SELECT id,white,black,played_on,result,opening,EXISTS(
           SELECT 1 FROM analyses WHERE game_id=games.id) FROM games
         ORDER BY played_on DESC,utc_time DESC,id DESC",
    )?;
    let rows = query.query_map([], |row| {
        let field = |i: usize| row.get::<_, Option<String>>(i);
        Ok(json!({
            "id": row.get::<_,i64>(0)?, "white": field(1)?, "black": field(2)?,
            "date": field(3)?, "result": field(4)?, "opening": field(5)?,
            "analysed":row.get::<_,bool>(6)?
        }))
    })?;
    Ok(Value::Array(rows.collect::<rusqlite::Result<_>>()?))
}

pub(crate) fn game(db: &Connection, id: i64) -> rusqlite::Result<Value> {
    let (raw, opening, color): (String, Option<String>, Option<String>) = db.query_row(
        "SELECT pgn,opening,my_color FROM games WHERE id=?",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    let mut query = db.prepare("SELECT clock_ms FROM moves WHERE game_id=? ORDER BY ply")?;
    let clocks = query
        .query_map([id], |r| r.get::<_, Option<i64>>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let analysis = db
        .query_row(
            "SELECT engine,positions,settings FROM analyses WHERE game_id=?",
            [id],
            |row| {
                let parse = |i: usize| -> rusqlite::Result<Value> {
                    serde_json::from_str(&row.get::<_, String>(i)?).map_err(|e| {
                        rusqlite::Error::FromSqlConversionFailure(
                            i,
                            rusqlite::types::Type::Text,
                            Box::new(e),
                        )
                    })
                };
                Ok(json!({
                    "engine": row.get::<_,String>(0)?,
                    "points": parse(1)?,
                    "settings": parse(2)?
                }))
            },
        )
        .optional()?;
    Ok(json!({"raw":raw,"opening":opening,"color":color,"clocks":clocks,"analysis":analysis}))
}

async fn report(Json(filter): Json<crate::report::Filter>) -> Reply {
    tokio::task::spawn_blocking(move || {
        let db = Connection::open(DATABASE)?;
        crate::report::build(&db, filter)
    })
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    .map(Json)
    .map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Cannot build report: {e:#}"),
        )
    })
}

async fn training(Json(action): Json<crate::training::Action>) -> Reply {
    tokio::task::spawn_blocking(move || {
        let mut db = Connection::open(DATABASE)?;
        db.execute_batch("PRAGMA foreign_keys=ON")?;
        crate::training::handle(&mut db, action)
    })
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    .map(Json)
    .map_err(|e| (StatusCode::UNPROCESSABLE_ENTITY, format!("{e:#}")))
}

async fn evaluate(fen: String) -> Reply {
    static LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let guard = LOCK.try_lock().map_err(|_| {
        (
            StatusCode::TOO_MANY_REQUESTS,
            "Engine busy. Try again shortly.".to_owned(),
        )
    })?;
    tokio::task::spawn_blocking(move || {
        let _guard = guard;
        crate::analysis::evaluate_position(&fen)
    })
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    .map(Json)
    .map_err(|e| (StatusCode::UNPROCESSABLE_ENTITY, format!("{e:#}")))
}

async fn read(f: impl FnOnce(&Connection) -> rusqlite::Result<Value> + Send + 'static) -> Reply {
    tokio::task::spawn_blocking(move || {
        let result =
            Connection::open_with_flags(DATABASE, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
                .and_then(|db| f(&db));
        result.map(Json).map_err(|e| match e {
            rusqlite::Error::QueryReturnedNoRows => {
                (StatusCode::NOT_FOUND, "Game no longer available".into())
            }
            _ => (
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("Cannot read archive: {e}"),
            ),
        })
    })
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
}

// Temporary PGNs never go through the importer.
fn replay(text: &str) -> Result<Value> {
    let mut games = Vec::new();
    let mut skipped = 0;
    pgn::visit(text.trim_start_matches('\u{feff}'), |g, raw| {
        if g.standard() && g.validate().is_ok() {
            let clocks: Vec<_> = g.moves.iter().map(|m| m.1).collect();
            games.push(json!({
                "raw": raw, "white": g.get("White"), "black": g.get("Black"),
                "date": g.get("Date"), "result": g.get("Result"),
                "opening": g.get("Opening"), "clocks": clocks
            }));
        } else {
            skipped += 1
        }
        Ok(())
    })?;
    anyhow::ensure!(
        !games.is_empty(),
        "No playable standard games found. Check the PGN moves and starting position."
    );
    Ok(json!({"games":games,"skipped":skipped}))
}

async fn open(text: String) -> Reply {
    tokio::task::spawn_blocking(move || replay(&text))
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map(Json)
        .map_err(|e| (StatusCode::UNPROCESSABLE_ENTITY, e.to_string()))
}

pub fn serve() -> Result<()> {
    storage::migrate(&mut Connection::open(DATABASE)?)?;
    tokio::runtime::Runtime::new()?.block_on(listen())
}

async fn listen() -> Result<()> {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
    let host = listener.local_addr()?.to_string();
    let url = format!("http://{host}/");
    let local_only = middleware::from_fn(move |req: Request, next: Next| {
        let allowed = req.headers().get(header::HOST).is_some_and(|h| h == &host)
            && req
                .headers()
                .get(header::ORIGIN)
                .is_none_or(|h| h == format!("http://{host}").as_str());
        async move {
            if !allowed {
                return Err(StatusCode::FORBIDDEN);
            }
            let mut response: Response = next.run(req).await;
            let headers = response.headers_mut();
            headers.insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
            const POLICY: &str = concat!(
                "default-src 'self'; style-src 'self' 'unsafe-inline'; ",
                "img-src 'self' data:; frame-ancestors 'none'"
            );
            headers.insert(header::CONTENT_SECURITY_POLICY, POLICY.parse().unwrap());
            Ok(response)
        }
    });
    let js = async || {
        (
            [(header::CONTENT_TYPE, "text/javascript")],
            include_str!("../ui/dist/viewer.js"),
        )
    };
    let css = async || {
        (
            [(header::CONTENT_TYPE, "text/css")],
            include_str!("../ui/dist/viewer.css"),
        )
    };
    let app = Router::new()
        .route(
            "/",
            get(async || Html(include_str!("../ui/dist/index.html"))),
        )
        .route("/viewer.js", get(js))
        .route("/viewer.css", get(css))
        .route("/README.md", get(async || include_str!("../README.md")))
        .route("/api/games", get(async || read(archive).await))
        .route("/api/report", post(report))
        .route("/api/training", post(training))
        .route(
            "/api/games/{id}",
            get(async |Path(id): Path<i64>| read(move |db| game(db, id)).await),
        )
        .route("/api/replay", post(open))
        .route(
            "/api/evaluate",
            post(evaluate).layer(DefaultBodyLimit::max(256)),
        )
        .layer(DefaultBodyLimit::max(32 * 1024 * 1024))
        .layer(local_only);
    println!("Postmortem at {url}  (Ctrl+C to stop)");
    if let Err(e) = webbrowser::open(&url) {
        eprintln!("Open {url} manually ({e})")
    }
    axum::serve(listener, app).await?;
    Ok(())
}

#[test]
fn temporary_replay_preserves_variations_and_clocks() {
    let result = replay(include_str!("../tests/fixtures/mixed.pgn")).unwrap();
    assert_eq!(result["games"].as_array().unwrap().len(), 2);
    assert_eq!(result["skipped"], 2);
    assert_eq!(result["games"][0]["clocks"][0], 179750);
    assert!(
        result["games"][0]["raw"]
            .as_str()
            .unwrap()
            .contains("(1... Nf6)")
    );
    assert!(replay("1. e5 *").is_err());
}
