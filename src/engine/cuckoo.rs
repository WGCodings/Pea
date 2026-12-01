// Paper: http://web.archive.org/web/20201107002606/https://marcelk.net/2013-04-06/paper/upcoming-rep-v2.pdf
// Code Reference : https://github.com/cosmobobak/viridithas/blob/master/src/cuckoo.rs

use shakmaty::zobrist::{Zobrist64, ZobristValue};
use shakmaty::{attacks, Bitboard, Chess, Color, Move, Piece, Position, Role, Square};

const SIZE: usize = 8192;
#[inline(always)]
fn h1(key: u64) -> usize { (key & 0x1FFF) as usize }
#[inline(always)]
fn h2(key: u64) -> usize { ((key >> 16) & 0x1FFF) as usize }

pub struct Cuckoo {
    keys: Box<[u64; SIZE]>,
    moves: Box<[Option<(Square, Square)>; SIZE]>,
}

fn move_key(pc: Piece, a: Square, b: Square) -> u64 {
    Zobrist64::zobrist_for_piece(a, pc).0 ^ Zobrist64::zobrist_for_piece(b, pc).0 ^ Zobrist64::zobrist_for_white_turn().0
}

impl Cuckoo {
    pub fn new() -> Self {
        let mut t = Cuckoo { keys: Box::new([0; SIZE]), moves: Box::new([None; SIZE]) };
        let mut count = 0;

        for color in Color::ALL {
            for role in [Role::Knight, Role::Bishop, Role::Rook, Role::Queen, Role::King] {
                let pc = Piece { color, role };
                for a in Square::ALL {
                    for b in attacks::attacks(a, pc, Bitboard::EMPTY) {
                        if b <= a { continue; }

                        let mut key = move_key(pc, a, b);
                        let mut mv = Some((a, b));
                        let mut i = h1(key);
                        loop {
                            std::mem::swap(&mut t.keys[i], &mut key);
                            std::mem::swap(&mut t.moves[i], &mut mv);
                            if mv.is_none() { break; }
                            i = if i == h1(key) { h2(key) } else { h1(key) };
                        }
                        count += 1;
                    }
                }
            }
        }
        assert_eq!(count, 3668);
        t
    }

    #[inline(always)]
    fn lookup(&self, diff: u64) -> Option<(Square, Square)> {
        let i = h1(diff);
        if self.keys[i] == diff { return self.moves[i]; }
        let i = h2(diff);
        if self.keys[i] == diff { return self.moves[i]; }
        None
    }

    pub fn upcoming_repetition(&self, pos: &Chess, repetition_stack: &[u64], moves: &[Option<Move>], ply: usize) -> bool {
        let len = repetition_stack.len();

        // Look for last reversible move, stop also at null moves
        let mut end = (pos.halfmoves() as usize).min(len.saturating_sub(1));
        if end < 3 { return false; }
        let lo = ply.saturating_sub(end);
        if let Some(k) = moves[lo..ply].iter().rposition(|m| m.is_none()) {
            end = end.min(ply - 1 - (lo + k));
        }
        if end < 3 { return false; }

        let cur = repetition_stack[len - 1];
        let board = pos.board();
        let occupied = board.occupied();
        let ours = board.by_color(pos.turn());

        let mut i = 3;
        while i <= end {
            if let Some((a, b)) = self.lookup(cur ^ repetition_stack[len - 1 - i]) {

                let (from, to) = if occupied.contains(a) { (a, b) } else { (b, a) };

                if !occupied.contains(to)
                    && ours.contains(from)
                    && (attacks::between(from, to) & occupied).is_empty()
                    && i < ply
                {
                    return true;
                }
            }
            i += 2;
        }
        false
    }
}
