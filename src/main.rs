mod analysis;
mod config;
mod engine;
mod online;
mod pgn;
mod report;
mod server;
mod storage;
mod tactics;
mod training;
use anyhow::{Context, Result, bail};
use storage::Import;

fn main() -> anyhow::Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.first().is_some_and(|a| a == "analyse") {
        let limit = match &args[1..] {
            [] => usize::MAX,
            [flag, n] if flag == "--limit" => n.to_string_lossy().parse::<usize>()?,
            _ => bail!("usage: postmortem analyse [--limit N]"),
        };
        return analysis::run(limit);
    }
    if args.len() == 1 && args[0] == "serve" {
        return server::serve();
    }
    if args.first().is_none_or(|v| v != "import") || args.len() > 2 {
        bail!("usage: postmortem import [file.pgn] | analyse [--limit N] | serve")
    }
    let accounts = config::Accounts::load()?;
    let mut db = rusqlite::Connection::open("postmortem.sqlite3")?;
    storage::migrate(&mut db)?;
    let mut job = Import {
        db: &db,
        accounts: &accounts,
        counts: Default::default(),
    };
    let result: Result<()> = if let Some(path) = args.get(1) {
        let file = std::fs::File::open(path).with_context(|| format!("opening {path:?}"))?;
        job.file(std::io::BufReader::new(file))
    } else {
        online::sync(&mut job)
    };
    let c = job.counts;
    println!(
        "{} added, {} duplicates, {} variants skipped, {} invalid",
        c.added, c.duplicates, c.variants, c.bad
    );
    result
}
