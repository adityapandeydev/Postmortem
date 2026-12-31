use anyhow::{Result, ensure};
use pgn_reader::{Outcome, RawComment, RawTag, Reader, SanPlus, Visitor};
use shakmaty::{CastlingMode, Chess, Position, fen::Fen};
use std::{
    collections::BTreeMap,
    ops::ControlFlow::{self, Continue},
};

type Tags = BTreeMap<String, String>;
#[derive(Default)]
pub struct Game {
    pub tags: Tags,
    pub moves: Vec<(String, Option<i64>)>,
}
impl Game {
    pub fn get(&self, key: &str) -> Option<&str> {
        self.tags
            .get(key)
            .map(String::as_str)
            .filter(|v| !matches!(*v, "?" | ""))
    }
    pub fn standard(&self) -> bool {
        matches!(
            self.get("Variant")
                .unwrap_or("standard")
                .to_ascii_lowercase()
                .as_str(),
            "standard" | "chess" | "normal" | "from position" | "classical"
        )
    }
    pub fn validate(&self) -> Result<()> {
        let mut board = match self.get("FEN") {
            Some(fen) => fen.parse::<Fen>()?.into_position(CastlingMode::Standard)?,
            None => Chess::default(),
        };
        ensure!(
            !self.moves.is_empty() || self.get("FEN").is_some(),
            "no moves"
        );
        for (san, _) in &self.moves {
            let m = san.parse::<SanPlus>()?.san.to_move(&board)?;
            board.play_unchecked(m);
        }
        Ok(())
    }
}

fn clock(comment: &str) -> Option<i64> {
    let time = comment.split_once("[%clk ")?.1.split_once(']')?.0.trim();
    let mut parts = time.rsplit(':');
    let secs: f64 = parts.next()?.parse().ok()?;
    let mins: u32 = parts.next()?.parse().ok()?;
    let hours: u32 = parts.next().unwrap_or("0").parse().ok()?;
    if parts.next().is_some() || mins >= 60 || !(0.0..60.0).contains(&secs) {
        return None;
    }
    Some((i64::from(hours) * 60 + i64::from(mins)) * 60000 + (secs * 1000.).round() as i64)
}

struct Parser;
impl Visitor for Parser {
    type Tags = Tags;
    type Movetext = Game;
    type Output = Game;
    fn begin_tags(&mut self) -> ControlFlow<Game, Tags> {
        Continue(Tags::new())
    }
    fn tag(&mut self, t: &mut Tags, name: &[u8], value: RawTag<'_>) -> ControlFlow<Game> {
        t.insert(
            String::from_utf8_lossy(name).into_owned(),
            value.decode_utf8_lossy().into_owned(),
        );
        Continue(())
    }
    fn begin_movetext(&mut self, tags: Tags) -> ControlFlow<Game, Game> {
        Continue(Game {
            tags,
            ..Game::default()
        })
    }
    fn san(&mut self, g: &mut Game, san: SanPlus) -> ControlFlow<Game> {
        g.moves.push((san.to_string(), None));
        Continue(())
    }
    fn comment(&mut self, g: &mut Game, c: RawComment<'_>) -> ControlFlow<Game> {
        if let Some((_, ms)) = g.moves.last_mut()
            && let Some(value) = clock(&String::from_utf8_lossy(c.as_bytes()))
        {
            *ms = Some(value);
        }
        Continue(())
    }
    fn outcome(&mut self, g: &mut Game, result: Outcome) -> ControlFlow<Game> {
        g.tags
            .entry("Result".into())
            .or_insert_with(|| result.to_string());
        Continue(())
    }
    fn end_game(&mut self, g: Game) -> Game {
        g
    }
}

// Account for read-ahead so comments, variations and original whitespace survive.
pub fn visit(input: &str, mut accept: impl FnMut(Game, &str) -> Result<()>) -> Result<()> {
    let mut reader = Reader::new(input.as_bytes());
    let mut start = 0;
    while let Some(game) = reader.read_game(&mut Parser)? {
        let end = input.len() - reader.get_ref().len() - reader.buffer().len();
        ensure!(end > start, "PGN parser made no progress");
        accept(game, input[start..end].trim())?;
        start = end;
    }
    Ok(())
}

#[test]
fn clocks() {
    assert_eq!(clock("abc [%clk 1:00:03.25]"), Some(3603250));
    assert_eq!(clock("[%clk 00:00]"), Some(0));
    assert_eq!(clock("[%clk 0:61:03]"), None);
    assert_eq!(clock("[%clk ?]"), None);
}
