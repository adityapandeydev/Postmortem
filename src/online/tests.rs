use super::*;
use crate::{
    config::Accounts,
    storage::{Counts, migrate},
};
use rusqlite::Connection;
use std::{cell::RefCell, io::Cursor};

#[derive(Default)]
struct Saved {
    requests: RefCell<Vec<String>>,
    current: String,
}

impl Fetch for Saved {
    fn get(&self, url: &str, accept: &str) -> Result<Box<dyn BufRead>> {
        self.requests.borrow_mut().push(url.to_owned());
        let body = if accept == "application/x-ndjson" {
            assert!(url.contains("clocks=true"));
            include_str!("../../tests/fixtures/lichess.ndjson").to_owned()
        } else if url.ends_with("/archives") {
            include_str!("../../tests/fixtures/archives.json").replace("CURRENT", &self.current)
        } else if url.ends_with("/2020/01") {
            include_str!("../../tests/fixtures/month.json").to_owned()
        } else {
            assert!(url.ends_with(&self.current));
            r#"{"games":[]}"#.to_owned()
        };
        Ok(Box::new(Cursor::new(body)))
    }
}

fn database() -> Result<Connection> {
    let mut db = Connection::open_in_memory()?;
    migrate(&mut db)?;
    migrate(&mut db)?;
    Ok(db)
}
fn import(db: &Connection) -> Import<'_> {
    static ACCOUNTS: std::sync::LazyLock<Accounts> = std::sync::LazyLock::new(|| Accounts {
        chess_com: "ada".into(),
        lichess: "eve".into(),
    });
    Import {
        db,
        accounts: &ACCOUNTS,
        counts: Counts::default(),
    }
}

#[test]
fn monthly_archives_and_cross_source_duplicates() -> Result<()> {
    let db = database()?;
    let mut job = import(&db);
    let client = Saved {
        current: db.query_row("SELECT strftime('%Y/%m','now')", [], |r| r.get(0))?,
        ..Default::default()
    };
    chess_com(&mut job, &client, "ada")?;
    chess_com(&mut job, &client, "ada")?;
    let requests = client.requests.borrow();
    assert_eq!(requests.len(), 5);
    assert_eq!(requests[2], requests[4]);
    let raw:String=db.query_row("SELECT pgn FROM games WHERE my_color='white' AND opening='Kings Pawn' AND termination='ADA won on time'",[],|r|r.get(0))?;
    job.ingest("file", &raw, &Value::Null)?;
    assert_eq!(
        job.counts,
        Counts {
            added: 1,
            duplicates: 1,
            variants: 1,
            bad: 0
        }
    );
    Ok(())
}
#[test]
fn export_preserves_pending_boundary_and_centiseconds() -> Result<()> {
    let db = database()?;
    let mut job = import(&db);
    let client = Saved::default();
    lichess(&mut job, &client, "eve")?;
    lichess(&mut job, &client, "eve")?;
    assert!(client.requests.borrow()[1].ends_with("since=1500"));
    assert_eq!(
        job.counts,
        Counts {
            added: 1,
            duplicates: 1,
            variants: 2,
            bad: 0
        }
    );
    let ms:i64=db.query_row("SELECT clock_ms FROM moves JOIN games ON games.id=game_id WHERE ply=2 AND my_color='black' AND termination='resign' AND result='0-1'",[],|r|r.get(0))?;
    assert_eq!(ms, 59010);
    Ok(())
}
#[test]
fn multi_game_file_and_reimport() -> Result<()> {
    let db = database()?;
    let mut job = import(&db);
    let raw = include_str!("../../tests/fixtures/mixed.pgn");
    for _ in 0..2 {
        job.file(raw.as_bytes())?;
    }
    assert_eq!(
        job.counts,
        Counts {
            added: 2,
            duplicates: 2,
            variants: 2,
            bad: 2
        }
    );
    let pgn:String=db.query_row("SELECT pgn FROM games WHERE my_color='white' AND white_elo=1550 AND played_on='2026-05-01' AND time_control='180+2'",[],|r|r.get(0))?;
    assert_eq!(pgn, raw.split("[Event \"Illegal\"]").next().unwrap().trim());
    let ms: i64 = db.query_row("SELECT clock_ms FROM moves WHERE san='e4'", [], |r| {
        r.get(0)
    })?;
    assert_eq!(ms, 179750);
    let count: i64 = db.query_row("SELECT count(*) FROM moves", [], |r| r.get(0))?;
    assert_eq!(count, 4);
    db.query_row("SELECT 1 FROM games JOIN moves ON game_id=games.id WHERE start_fen IS NOT NULL AND my_color IS NULL AND san='b8=Q' AND result='*'",[],|_|Ok(()))?;
    Ok(())
}

#[test]
fn damaged_record_does_not_drop_next_game() -> Result<()> {
    let db = database()?;
    let mut job = import(&db);
    job.file(&b"[Event \"Broken\"]\n\n1. e4 \xff\n\n[Event \"Good\"]\n\n1. d4 *\n"[..])?;
    assert_eq!((job.counts.bad, job.counts.added), (1, 1));
    Ok(())
}

#[test]
fn identical_moves_with_different_dates_are_distinct() -> Result<()> {
    let db = database()?;
    let mut job = import(&db);
    for day in [1, 2, 1] {
        job.file(format!("[Date \"2026.01.0{day}\"]\n\n1. d4 d5 *").as_bytes())?;
    }
    assert_eq!((job.counts.added, job.counts.duplicates), (2, 1));
    Ok(())
}

#[test]
fn invalid_export_does_not_advance_cursor() -> Result<()> {
    struct Partial;
    impl Fetch for Partial {
        fn get(&self, url: &str, _: &str) -> Result<Box<dyn BufRead>> {
            assert!(url.ends_with("since=100"));
            Ok(Box::new(Cursor::new(concat!(
                "bad line\n",
                include_str!("../../tests/fixtures/lichess.ndjson")
            ))))
        }
    }
    let db = database()?;
    let mut job = import(&db);
    job.mark("lichess:eve", 100)?;
    lichess(&mut job, &Partial, "eve")?;
    assert_eq!(job.checkpoint("lichess:eve")?, 100);
    assert_eq!((job.counts.bad, job.counts.added), (1, 1));
    Ok(())
}
