use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::{fs, io::ErrorKind};

#[derive(Default)]
pub struct Accounts {
    pub chess_com: String,
    pub lichess: String,
}
impl Accounts {
    pub fn load() -> Result<Self> {
        let data = match fs::read_to_string("postmortem.json") {
            Ok(s) => s,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e.into()),
        };
        let v: Value = serde_json::from_str(&data).context("invalid postmortem.json")?;
        ensure!(v.is_object(), "expected an object in postmortem.json");
        let name = |key: &str| -> Result<String> {
            let Some(value) = v.get(key) else {
                return Ok(String::new());
            };
            let s = value.as_str().context("usernames must be strings")?.trim();
            if s == "<USERNAME>" {
                return Ok(String::new());
            }
            ensure!(
                s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'),
                "invalid {key} username"
            );
            Ok(s.to_ascii_lowercase())
        };
        Ok(Self {
            chess_com: name("chess_com")?,
            lichess: name("lichess")?,
        })
    }
    pub fn color(
        &self,
        source: &str,
        white: Option<&str>,
        black: Option<&str>,
    ) -> Option<&'static str> {
        let mine = |player: Option<&str>| {
            player.is_some_and(|p| {
                !p.is_empty()
                    && ((source != "lichess" && p.eq_ignore_ascii_case(&self.chess_com))
                        || (source != "chess.com" && p.eq_ignore_ascii_case(&self.lichess)))
            })
        };
        match (mine(white), mine(black)) {
            (true, false) => Some("white"),
            (false, true) => Some("black"),
            _ => None,
        }
    }
}
