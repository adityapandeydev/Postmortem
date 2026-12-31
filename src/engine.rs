use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use shakmaty::{Chess, Color, EnPassantMode, Position, fen::Fen, san::SanPlus, uci::UciMove};
use std::{
    io::{BufRead, BufReader, Write},
    process::{Child, ChildStdin, Command, Stdio},
    sync::mpsc::{self, Receiver},
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Line {
    // All scores are normalized to White at the UCI boundary.
    pub cp: Option<i32>,
    pub mate: Option<i32>,
    pub white: f64,
    pub pv: Vec<String>,
    pub san: String,
}

impl Line {
    fn score(kind: &str, value: i32, turn: Color) -> Result<Self> {
        let signed = if turn == Color::White { value } else { -value };
        let (cp, mate, white) = match kind {
            "cp" => (Some(signed), None, chance(signed)),
            "mate" => (
                None,
                Some(signed),
                if signed > 0 || (value == 0 && turn == Color::Black) {
                    100.0
                } else {
                    0.0
                },
            ),
            _ => bail!("Unsupported score {kind}"),
        };
        Ok(Self {
            cp,
            mate,
            white,
            pv: Vec::new(),
            san: String::new(),
        })
    }
}

fn chance(cp: i32) -> f64 {
    100.0 / (1.0 + (-0.00368208 * f64::from(cp)).exp())
}

pub fn fen(pos: &Chess) -> String {
    Fen::from_position(pos, EnPassantMode::Legal).to_string()
}

pub trait Evaluator {
    fn version(&self) -> &str;
    fn evaluate(&mut self, pos: &Chess, nodes: u64, pv: usize) -> Result<Vec<Line>>;
}

struct Process {
    child: Child,
    input: ChildStdin,
    output: Receiver<String>,
    name: String,
}
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

const TIMEOUT: Duration = Duration::from_secs(45);
impl Process {
    fn start(path: &str) -> Result<Self> {
        let mut command = Command::new(path);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000); // CREATE_NO_WINDOW
        }
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let input = child.stdin.take().unwrap();
        let reader = BufReader::new(child.stdout.take().unwrap());
        let (tx, output) = mpsc::channel();
        thread::spawn(move || {
            for line in reader.lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        let mut engine = Self {
            child,
            input,
            output,
            name: String::new(),
        };
        writeln!(engine.input, "uci")?;
        let start = Instant::now();
        loop {
            let line = engine.receive(start)?;
            if let Some(name) = line.strip_prefix("id name ") {
                engine.name = name.trim().to_owned()
            }
            if line == "uciok" {
                break;
            }
        }
        ensure!(!engine.name.is_empty(), "Engine did not report its version");
        writeln!(
            engine.input,
            "setoption name Threads value 1\nsetoption name Hash value 16"
        )?;
        Ok(engine)
    }

    fn receive(&self, start: Instant) -> Result<String> {
        let wait = TIMEOUT
            .checked_sub(start.elapsed())
            .context("Stockfish timed out")?;
        self.output
            .recv_timeout(wait)
            .context("Stockfish stopped responding")
    }

    fn search(&mut self, pos: &Chess, nodes: u64, pv: usize) -> Result<Vec<Line>> {
        let start = Instant::now();
        writeln!(
            self.input,
            "setoption name MultiPV value {pv}\nucinewgame\nisready"
        )?;
        while self.receive(start)? != "readyok" {}
        writeln!(self.input, "position fen {}\ngo nodes {nodes}", fen(pos))?;
        let mut lines = vec![None; pv.min(pos.legal_moves().len())];
        loop {
            let line = self.receive(start)?;
            if line.starts_with("bestmove ") {
                break;
            }
            if let Some((rank, score)) = parse_info(&line, pos.turn())?
                && let Some(slot) = lines.get_mut(rank - 1)
            {
                *slot = Some(score)
            }
        }
        let mut lines = lines
            .into_iter()
            .collect::<Option<Vec<_>>>()
            .context("Incomplete engine scores; increase the node count")?;
        for line in &mut lines {
            let mut board = pos.clone();
            let mut moves = Vec::new();
            for uci in &line.pv {
                let m = uci.parse::<UciMove>()?.to_move(&board)?;
                moves.push(SanPlus::from_move_and_play_unchecked(&mut board, m).to_string());
            }
            line.san = moves.join(" ");
        }
        Ok(lines)
    }
}

fn parse_info(text: &str, turn: Color) -> Result<Option<(usize, Line)>> {
    let Some((info, moves)) = text.split_once(" pv ") else {
        return Ok(None);
    };
    if !info.starts_with("info depth ") || info.contains("bound") {
        return Ok(None);
    }
    let Some((head, score)) = info.split_once(" score ") else {
        return Ok(None);
    };
    let rank: usize = head
        .split_once(" multipv ")
        .and_then(|(_, v)| v.split_whitespace().next())
        .unwrap_or("1")
        .parse()?;
    ensure!(rank > 0, "Invalid MultiPV index");
    let mut words = score.split_whitespace();
    let mut line = Line::score(
        words.next().context("Missing score")?,
        words.next().context("Missing value")?.parse()?,
        turn,
    )?;
    line.pv = moves.split_whitespace().map(str::to_owned).collect();
    ensure!(!line.pv.is_empty(), "Empty Stockfish line");
    Ok(Some((rank, line)))
}

pub struct Stockfish {
    path: String,
    process: Process,
}
impl Stockfish {
    pub fn connect(path: &str) -> Result<Self> {
        let (process, path) = match Process::start(path) {
            Ok(engine) => (engine, path),
            Err(e) if path != "stockfish" => {
                eprintln!("Cannot start {path}: {e}. Trying PATH.");
                (Process::start("stockfish").context(HELP)?, "stockfish")
            }
            Err(e) => return Err(e.context(HELP)),
        };
        Ok(Self {
            process,
            path: path.to_owned(),
        })
    }
}
const HELP: &str = "Install Stockfish from https://stockfishchess.org/download/ and set stockfish_path in postmortem.json or put stockfish on PATH.";

impl Evaluator for Stockfish {
    fn version(&self) -> &str {
        &self.process.name
    }
    fn evaluate(&mut self, pos: &Chess, nodes: u64, pv: usize) -> Result<Vec<Line>> {
        if pos.is_checkmate() {
            return Ok(vec![Line::score("mate", 0, pos.turn())?]);
        }
        if pos.is_stalemate() || pos.is_insufficient_material() {
            return Ok(vec![Line::score("cp", 0, pos.turn())?]);
        }
        for attempt in 0..=2 {
            match self.process.search(pos, nodes, pv) {
                Ok(lines) => return Ok(lines),
                Err(e) if attempt < 2 => {
                    eprintln!("{e:#}. Restarting Stockfish.");
                    let _ = self.process.child.kill();
                    let next = Process::start(&self.path)?;
                    ensure!(
                        next.name == self.process.name,
                        "Engine changed during analysis"
                    );
                    self.process = next;
                }
                Err(e) => return Err(e),
            }
        }
        unreachable!()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Color::*;
    #[test]
    #[ignore = "requires native Stockfish"]
    fn restart_dead_engine_and_repeat_search() -> Result<()> {
        let path = crate::analysis::configured_path()?;
        let mut engine = Stockfish::connect(&path)?;
        let pos = Chess::default();
        let first = engine.evaluate(&pos, 5000, 3)?;
        engine.process.child.kill()?;
        engine.process.child.wait()?;
        let next = engine.evaluate(&pos, 5000, 3)?;
        assert_eq!(
            serde_json::to_string(&first)?,
            serde_json::to_string(&next)?
        );
        Ok(())
    }
    #[test]
    fn chances_and_mate_signs() {
        assert_eq!(chance(0), 50.);
        assert!((chance(100) - 59.1026).abs() < 0.01);
        assert!((chance(500) + chance(-500) - 100.).abs() < 1e-9);
        for (turn, mate, white) in [
            (White, 3, 100.),
            (Black, 3, 0.),
            (White, -2, 0.),
            (Black, -2, 100.),
            (White, 0, 0.),
            (Black, 0, 100.),
        ] {
            assert_eq!(Line::score("mate", mate, turn).unwrap().white, white);
        }
    }
    #[test]
    fn black_score_is_inverted_once() {
        let (rank, line) = parse_info(
            "info depth 9 multipv 2 score cp 135 nodes 100 pv e7e5 g1f3",
            Black,
        )
        .unwrap()
        .unwrap();
        assert_eq!((rank, line.cp, line.pv.len()), (2, Some(-135), 2));
        assert!(line.white < 50.);
        assert!(
            parse_info("info depth 7 score cp 200 lowerbound pv e2e4", White)
                .unwrap()
                .is_none()
        );
    }
}
