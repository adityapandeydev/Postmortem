use crate::engine::Line;
use Role::*;
use shakmaty::{Chess, Move, Position, Role, Square, attacks, uci::UciMove};

const UNKNOWN: &str = "Unclassified";

fn move_at(pos: &Chess, line: &Line, index: usize) -> Option<Move> {
    line.pv
        .get(index)?
        .parse::<UciMove>()
        .ok()?
        .to_move(pos)
        .ok()
}

fn free(pos: &Chess, m: Move) -> bool {
    m.is_capture()
        && pos.clone().play(m).is_ok_and(|next| {
            !next
                .legal_moves()
                .iter()
                .any(|reply| reply.is_capture() && reply.to() == m.to())
        })
}

fn hanging(pos: &Chess, played: Move, after: &Chess, reply: Move) -> bool {
    if played.is_capture()
        || !matches!(reply.capture(), Some(Knight | Bishop | Rook | Queen))
        || !free(after, reply)
    {
        return false;
    }
    // Require a newly exposed target, or a piece moved onto the attacked square.
    played.to() == reply.to()
        || pos
            .board()
            .attacks_to(reply.to(), after.turn(), pos.board().occupied())
            .is_empty()
}

pub fn classify(
    pos: &Chess,
    played: Move,
    after: &Chess,
    before: &Line,
    reply: &Line,
) -> &'static str {
    if reply.mate.is_none()
        && before.mate.is_none()
        && let Some(take) = move_at(after, reply, 0)
        && hanging(pos, played, after, take)
    {
        return "Hung piece";
    }
    let wins = |line: &Line| line.mate.is_some() && (line.white == 100.) == pos.turn().is_white();
    if wins(before) && !wins(reply) {
        return "Missed mate";
    }
    if reply.mate.is_some() && !wins(reply) && before.mate.is_none() {
        return "Allowed mate";
    }
    if before.mate.is_some() || reply.mate.is_some() {
        return UNKNOWN;
    }
    let Some(best) = move_at(pos, before, 0) else {
        return UNKNOWN;
    };
    if best == played || best.is_castle() {
        return UNKNOWN;
    }
    motif(pos, best, before).unwrap_or(UNKNOWN)
}

// Only claim a tactical idea if the engine actually collects the target
// on its next turn. A geometric attack alone is not enough.
fn motif(pos: &Chess, best: Move, line: &Line) -> Option<&'static str> {
    if free(pos, best) {
        return Some("Missed free capture");
    }
    if best.is_capture() || best.is_promotion() {
        return None;
    }
    let next = pos.clone().play(best).ok()?;
    let response = move_at(&next, line, 1)?;
    if response.is_capture() || response.is_castle() {
        return None;
    }
    let third = next.clone().play(response).ok()?;
    let take = move_at(&third, line, 2)?;
    if !matches!(take.capture(), Some(Knight | Bishop | Rook | Queen)) || !free(&third, take) {
        return None;
    }
    let target = take.to();
    let from = take.from()?;
    let board = next.board();
    let king = board.king_of(next.turn())?;
    let attacks = board.attacks_from(from);
    if from == best.to()
        && matches!(best.role(), Knight | Pawn)
        && attacks.contains(king)
        && attacks.contains(target)
    {
        return Some("Missed fork");
    }
    if !matches!(take.role(), Bishop | Rook | Queen) {
        return None;
    }
    if from == best.to() {
        let old = pos.board().attacks_from(best.from()?);
        if attacks.contains(target)
            && !old.contains(target)
            && sole_blocker(&next, from, king, target)
        {
            return Some("Missed pin");
        }
        if attacks.contains(king)
            && response.role() == King
            && sole_blocker(&next, from, target, king)
        {
            return Some("Missed skewer");
        }
    } else if attacks.contains(target) && sole_blocker(pos, from, target, best.from()?) {
        return Some("Missed discovered attack");
    }
    None
}

fn sole_blocker(pos: &Chess, from: Square, to: Square, blocker: Square) -> bool {
    let occupied = attacks::between(from, to) & pos.board().occupied();
    occupied.count() == 1 && occupied.contains(blocker)
}

#[cfg(test)]
mod tests {
    use super::*;
    use shakmaty::{CastlingMode, fen::Fen};
    fn board(f: &str) -> Chess {
        f.parse::<Fen>()
            .unwrap()
            .into_position(CastlingMode::Standard)
            .unwrap()
    }
    fn line(pv: &str) -> Line {
        Line {
            cp: Some(0),
            mate: None,
            white: 50.,
            pv: pv.split_whitespace().map(str::to_owned).collect(),
            san: String::new(),
        }
    }
    fn play(pos: &Chess, uci: &str) -> Move {
        uci.parse::<UciMove>().unwrap().to_move(pos).unwrap()
    }
    fn idea(f: &str, pv: &str) -> Option<&'static str> {
        let p = board(f);
        let l = line(pv);
        let mut check = p.clone();
        for u in &l.pv {
            let m = play(&check, u);
            check.play_unchecked(m)
        }
        motif(&p, move_at(&p, &l, 0).unwrap(), &l)
    }
    #[test]
    fn hung_piece_requires_no_recapture() {
        for (f, expected) in [
            ("4k3/8/8/3p4/8/8/5N2/4K3 w - - 0 1", "Hung piece"),
            ("4k3/8/8/3p4/8/3P4/5N2/4K3 w - - 0 1", UNKNOWN),
        ] {
            let p = board(f);
            let m = play(&p, "f2e4");
            assert_eq!(
                classify(
                    &p,
                    m,
                    &p.clone().play(m).unwrap(),
                    &line("f2d1"),
                    &line("d5e4")
                ),
                expected
            );
        }
    }
    #[test]
    fn forced_mates_must_change() {
        let p = board("7k/8/5KQ1/8/8/8/8/8 w - - 0 1");
        let m = play(&p, "g6f7");
        let after = p.clone().play(m).unwrap();
        assert!(after.is_stalemate());
        let mut mate = line("g6g7");
        mate.mate = Some(1);
        mate.white = 100.;
        assert_eq!(classify(&p, m, &after, &mate, &line("")), "Missed mate");
        let m = play(&p, "g6g7");
        let after = p.clone().play(m).unwrap();
        assert!(after.is_checkmate());
        let mut delivered = mate.clone();
        delivered.mate = Some(0);
        delivered.pv.clear();
        assert_eq!(classify(&p, m, &after, &mate, &delivered), UNKNOWN);
        let p = board("rnbqkbnr/pppp1ppp/8/4p3/8/5P2/PPPPP1PP/RNBQKBNR w KQkq - 0 2");
        let m = play(&p, "g2g4");
        let after = p.clone().play(m).unwrap();
        let mut reply = line("d8h4");
        reply.mate = Some(-1);
        reply.white = 0.;
        assert_eq!(
            classify(&p, m, &after, &line("e2e4"), &reply),
            "Allowed mate"
        );
        let m = play(&p, "e2e4");
        let after = p.clone().play(m).unwrap();
        assert_eq!(
            classify(&p, m, &after, &line("e2e4"), &line("b8c6")),
            UNKNOWN
        );
    }
    #[test]
    fn similar_boards_without_the_tactic() {
        for (fen, pv) in [
            ("r6k/8/8/3N4/8/8/8/6K1 w - - 0 1", "d5c7 h8g7 c7a8"),
            ("7k/p7/8/4q3/8/8/8/R5K1 w - - 0 1", "a1e1 a7a6 e1e5"),
            ("4r3/8/8/3k4/8/8/8/R5K1 w - - 0 1", "a1e1 d5c5 e1e8"),
            ("7k/p7/4q3/8/8/8/3B4/4R1K1 w - - 0 1", "d2b4 a7a6 e1e6"),
            ("7k/8/8/8/8/1p6/q7/R5K1 w - - 0 1", "a1a2"),
        ] {
            assert_eq!(idea(fen, pv), None)
        }
    }
    #[test]
    fn motifs_require_line_and_geometry() {
        for (name, f, pv, other) in [
            (
                "Missed fork",
                "r3k3/8/8/3N4/8/8/8/6K1 w - - 0 1",
                "d5c7 e8d7 c7a8",
                "d5c7 e8d7 c7b5",
            ),
            (
                "Missed pin",
                "4k3/p7/8/4q3/8/8/8/R5K1 w - - 0 1",
                "a1e1 a7a6 e1e5",
                "a1e1 a7a6 e1e2",
            ),
            (
                "Missed skewer",
                "4r3/8/8/4k3/8/8/8/R5K1 w - - 0 1",
                "a1e1 e5d5 e1e8",
                "a1e1 e5d5 e1e2",
            ),
            (
                "Missed discovered attack",
                "7k/p7/4q3/8/8/8/4B3/4R1K1 w - - 0 1",
                "e2b5 a7a6 e1e6",
                "e2b5 a7a6 e1e2",
            ),
            (
                "Missed free capture",
                "7k/8/8/8/8/8/q7/R5K1 w - - 0 1",
                "a1a2",
                "a1b1",
            ),
        ] {
            assert_eq!(idea(f, pv), Some(name));
            assert_eq!(idea(f, other), None);
        }
    }
}
