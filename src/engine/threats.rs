use shakmaty::{attacks, Bitboard, Chess, Position, Role};

#[derive(Clone, Copy)]
pub struct Threats {
    pub pawn: Bitboard,
    pub minor: Bitboard,
    pub rook: Bitboard,
    pub all: Bitboard,
    pub defended: Bitboard
}

impl Threats {
    pub const EMPTY: Self = Self { pawn: Bitboard::EMPTY, minor: Bitboard::EMPTY, rook: Bitboard::EMPTY, all: Bitboard::EMPTY, defended: Bitboard::EMPTY };

    // get bitboards of pieces that would threaten our piece. For example pawn always threatens every other piece,
    // but queen only threatens rook if rook is undefended
    #[inline(always)]
    pub fn for_role(&self, role: Role) -> Bitboard {
        let lesser = match role {
            Role::Knight | Role::Bishop => self.pawn,
            Role::Rook                  => self.pawn | self.minor,
            Role::Queen                 => self.pawn | self.minor | self.rook,
            Role::Pawn | Role::King     => self.all,
        };
        lesser | (self.all & !self.defended)
    }
}

pub fn threats(pos: &Chess) -> Threats {
    let board = pos.board();
    let us = pos.turn();
    let them = !us;
    let occ = board.occupied();
    let theirs = board.by_color(them);
    let mut t = Threats::EMPTY;

    for sq in theirs & board.pawns() { t.pawn |= attacks::pawn_attacks(them, sq); }
    for sq in theirs & (board.knights() | board.bishops()) { t.minor |= attacks::attacks(sq, board.piece_at(sq).unwrap(), occ); }
    for sq in theirs & board.rooks() { t.rook |= attacks::rook_attacks(sq, occ); }
    t.all = t.pawn | t.minor | t.rook;
    for sq in theirs & (board.queens() | board.kings()) { t.all |= attacks::attacks(sq, board.piece_at(sq).unwrap(), occ); }

    for sq in board.by_color(us) { t.defended |= attacks::attacks(sq, board.piece_at(sq).unwrap(), occ); }
    t
}