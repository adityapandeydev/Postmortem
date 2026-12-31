use crate::storage::Import;
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use std::{
    io::{BufRead, BufReader},
    time::Duration,
};

trait Fetch {
    fn get(&self, url: &str, accept: &str) -> Result<Box<dyn BufRead>>;
}

impl Fetch for ureq::Agent {
    fn get(&self, url: &str, accept: &str) -> Result<Box<dyn BufRead>> {
        for attempt in 0..=3 {
            let response = self
                .get(url)
                .header("Accept", accept)
                .call()
                .with_context(|| format!("requesting {url}"))?;
            if response.status().as_u16() == 429 && attempt < 3 {
                let delay = response
                    .headers()
                    .get("retry-after")
                    .and_then(|s| s.to_str().ok()?.parse::<u64>().ok())
                    .unwrap_or(0)
                    .max(60 << attempt);
                eprintln!("Rate limited. Retrying in {delay}s.");
                drop(response);
                std::thread::sleep(Duration::from_secs(delay));
                continue;
            }
            ensure!(
                response.status().is_success(),
                "{url}: HTTP {}",
                response.status()
            );
            return Ok(Box::new(BufReader::new(response.into_body().into_reader())));
        }
        bail!("rate limit retries exhausted")
    }
}

pub fn sync(job: &mut Import) -> Result<()> {
    let client = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .user_agent("Postmortem/0.1 (personal chess archive importer)")
        .timeout_connect(Some(Duration::from_secs(30)))
        .timeout_per_read(Some(Duration::from_secs(120)))
        .build()
        .new_agent();
    let accounts = job.accounts;
    ensure!(
        !accounts.chess_com.is_empty() || !accounts.lichess.is_empty(),
        "Set chess_com or lichess in postmortem.json, or run postmortem import <file.pgn>"
    );
    let mut errors = Vec::new();
    if !accounts.chess_com.is_empty()
        && let Err(e) = chess_com(job, &client, &accounts.chess_com)
    {
        errors.push(format!("Chess.com: {e:#}"));
    }
    if !accounts.lichess.is_empty()
        && let Err(e) = lichess(job, &client, &accounts.lichess)
    {
        errors.push(format!("Lichess: {e:#}"));
    }
    ensure!(errors.is_empty(), "{}", errors.join("\n"));
    Ok(())
}

fn json(client: &impl Fetch, url: &str) -> Result<Value> {
    Ok(serde_json::from_reader(
        client.get(url, "application/json")?,
    )?)
}

fn chess_com(job: &mut Import, client: &impl Fetch, name: &str) -> Result<()> {
    let base = format!("https://api.chess.com/pub/player/{name}/games");
    let list = json(client, &format!("{base}/archives"))?;
    let current: String = job
        .db
        .query_row("SELECT strftime('%Y/%m','now')", [], |r| r.get(0))?;
    let current_url = format!("{base}/{current}");
    let mut urls = list["archives"]
        .as_array()
        .context("missing archives")?
        .iter()
        .map(|entry| entry.as_str().context("invalid archive"))
        .collect::<Result<Vec<_>>>()?;
    if !urls.contains(&current_url.as_str()) {
        urls.push(&current_url);
    }
    for url in urls {
        let month = url
            .strip_prefix(&format!("{base}/"))
            .context("unexpected archive URL")?;
        ensure!(
            month.len() == 7
                && month.as_bytes()[4] == b'/'
                && month.bytes().filter(u8::is_ascii_digit).count() == 6,
            "invalid month"
        );
        if month != current && job.checkpoint(url)? != 0 {
            continue;
        }
        let archive = json(client, url)?;
        let bad = job.counts.bad;
        for game in archive["games"].as_array().context("missing games")? {
            if game["rules"].as_str().is_some_and(|v| v != "chess") {
                job.counts.variants += 1;
                continue;
            }
            if let Some(raw) = game["pgn"].as_str() {
                job.ingest("chess.com", raw, game)?
            } else {
                job.reject("missing Chess.com PGN")
            }
        }
        // Only seal a month after a successful fetch following rollover.
        if month < current.as_str() && job.counts.bad == bad {
            job.mark(url, 1)?
        }
    }
    Ok(())
}

fn lichess(job: &mut Import, client: &impl Fetch, name: &str) -> Result<()> {
    let key = format!("lichess:{name}");
    let since = job.checkpoint(&key)?;
    let url = format!(
        "https://lichess.org/api/games/user/{name}?clocks=true&opening=true&pgnInJson=true&ongoing=true&since={since}"
    );
    let stream = client.get(&url, "application/x-ndjson")?;
    let mut next = since;
    let mut pending = i64::MAX;
    let bad = job.counts.bad;
    for line in stream.lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let game: Value = match serde_json::from_str(&line) {
            Ok(g) => g,
            Err(e) => {
                job.reject(e);
                continue;
            }
        };
        let Some(created) = game["createdAt"].as_i64() else {
            job.reject("missing Lichess timestamp");
            continue;
        };
        next = next.max(created.saturating_add(1));
        if !matches!(
            game["variant"].as_str(),
            Some("standard" | "fromPosition") | None
        ) {
            job.counts.variants += 1;
            continue;
        }
        if matches!(game["status"].as_str(), Some("started" | "created")) {
            pending = pending.min(created);
            continue;
        }
        if let Some(raw) = game["pgn"].as_str() {
            job.ingest("lichess", raw, &game)?
        } else {
            job.reject("missing Lichess PGN")
        }
    }
    // The service filters by start time. Keep unfinished games in the next window.
    if job.counts.bad == bad {
        job.mark(&key, next.min(pending))?
    }
    Ok(())
}

#[cfg(test)]
mod tests;
