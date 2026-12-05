use shakmaty::{Chess, Move, MoveList, Position, Role};
use crate::engine::search::context::SearchContext;
use crate::engine::search::see::see;
use crate::engine::types::MAX_PLY_CONTINUATION_HISTORY;
use arrayvec::ArrayVec;
#[derive(Clone)]
pub struct MoveOrdering {
    mvv_lva: [[i32; 6]; 6],
}

pub const NO_SEE: i16 = i16::MIN;

impl MoveOrdering {

    // =====================================================================================================================//
    // CREATE MVV LVA TABLE                                                                                                 //
    // =====================================================================================================================//

    pub fn new(piece_values: &[i32; 6]) -> Self {
        let mut table = [[0; 6]; 6];

        for attacker in 0..6 {
            for victim in 0..6 {
                // Higher = better
                table[attacker][victim] =
                    (piece_values[victim] as i32 + 6)
                        - (piece_values[attacker] as i32 / 100);
            }
        }

        Self { mvv_lva: table }
    }

    // =====================================================================================================================//
    // ASSIGN SCORE TO MOVES                                                                                                //
    // =====================================================================================================================//
    #[inline(always)]
    fn score_move(
        &self,
        pos: &Chess,
        ctx: &SearchContext,
        mv: &Move,
        tt_move: Option<&Move>,
        killers: &[Option<Move>; 3],
        ply : usize,
    ) -> (i32,i16) {


        // ============================================================
        // 1. TT move (highest priority)
        // ============================================================
        if Some(mv) == tt_move {
            return (1_000_000,NO_SEE);
        }
        // ============================================================
        // 2. Captures W SEE
        // ============================================================
        // TODO ADD CAPTURE HISTORY
        if mv.is_capture() {
            let see = see(pos, *mv);

            if see > 0{
                return (800_000 + see as i32,see)
            }
            else if see == 0{
                return (750_000,see)
            }
            else {
                return (-5_000 + see as i32,see);
            }

        }
        // ============================================================
        // 3. Killer moves
        // ============================================================
        if killers[0].as_ref() == Some(mv) {
            return (700_000,NO_SEE);
        }
        if killers[1].as_ref() == Some(mv) {
            return (699_000,NO_SEE);
        }
        if killers[2].as_ref() == Some(mv) {
            return (698_000,NO_SEE);
        }
        // ============================================================
        // 4. Quiet move ordering : Continuation history + normal history
        // ============================================================
        let piece = mv.role() as usize-1;
        let to    = mv.to() as usize;
        
        let mut score = ctx.history.quiet.get(pos, mv, ctx.stack.threats[ply]);
        
        // onlY compare even plies ago, 1,2,2n ply continuation
        for i in 0..MAX_PLY_CONTINUATION_HISTORY {
            if ply > i  && ((1+i)%2 ==0 || i==0) {
                if let Some(prev) = ctx.stack.moves[ply - 1 - i] {
                    let prev_piece = prev.role() as usize - 1;
                    let prev_to    = prev.to() as usize;


                    score += ctx.history.continuation.table[i][prev_piece][prev_to][piece][to] as i32;
                }
            }
        }
        (score,NO_SEE)
    }



    // =====================================================================================================================//
    // ASSIGN SCORE CAPTURE MOVES, SHOULD ADD SEE                                                                           //
    // =====================================================================================================================//
    // TODO ADD SEE AND CAPTURE HISTORY
    #[inline(always)]
    pub fn order_captures(&self, pos : &Chess, moves: &mut [Move]) {

        moves.sort_by_key(|mv| {
            -self.mvv_lva_score(pos, mv)
        });
    }
    #[inline(always)]
    fn mvv_lva_score(&self, pos: &Chess, mv: &Move) -> i32 {
        let board = pos.board();

        let attacker_role = board
            .role_at(mv.from().unwrap())
            .expect("attacker must exist");

        let victim_role = board
            .role_at(mv.to())
            .unwrap_or(Role::Pawn); // en passant

        let attacker = attacker_role as usize - 1;
        let victim = victim_role as usize - 1;

        self.mvv_lva[attacker][victim]
    }
}

pub struct MovePicker {
    moves: ArrayVec<(i32, Move, i16), 256>,
    idx: usize,         // what move in list we on
    stage: u8,          // 0: ttmove, 1: score captures and killers, 2: all rest
}

impl MovePicker {
    // Copy movelist into movepicker
    #[inline(always)]
    pub fn new(moves: &MoveList) -> Self {
        let mut p = MovePicker { moves: ArrayVec::new(), idx: 0, stage: 0 };
        for &mv in moves.iter() {
            p.moves.push((i32::MIN, mv, NO_SEE));
        }
        p
    }

    #[inline(always)]
    pub fn pick_nick(&mut self, ordering: &MoveOrdering, pos: &Chess, ctx: &SearchContext,
                tt_move: Option<&Move>, killers: &[Option<Move>; 3], ply: usize) -> (Option<Move>,i16) {
        let len = self.moves.len();

        if self.idx >= len { return (None, NO_SEE); }

        // return tt move and put it in front of movelist
        if self.stage == 0 {
            self.stage = 1;
            if let Some(tt) = tt_move {
                if let Some(j) = self.moves.iter().position(|(_, m, _)| m == tt) {
                    self.moves.swap(0, j);
                    self.idx = 1;
                    return (Some(*tt), NO_SEE);
                }
            }
        }

        // get captures and killers and score them
        if self.stage == 1 {
            for j in self.idx..len {
                let mv = self.moves[j].1;
                if mv.is_capture() || killers.contains(&Some(mv)) {
                    (self.moves[j].0, self.moves[j].2) = ordering.score_move(pos, ctx, &mv, tt_move, killers, ply);
                }
            }
            self.stage = 2;
        }

        // select killers and captures based on score
        // find best scored and return move
        // only do quiets after all (good) captures and killers are done
        if self.stage == 2 {
            let mut best = self.idx;
            for j in self.idx + 1..len {
                if self.moves[j].0 > self.moves[best].0 { best = j; }
            }

            if self.moves[best].0 >= 698_000{
                self.moves.swap(self.idx, best);
            } else {
                // all captures/killers done, do quiets and sort them all at once
                for j in self.idx..len {
                    if self.moves[j].0 == i32::MIN {
                        (self.moves[j].0, self.moves[j].2) = ordering.score_move(pos, ctx, &self.moves[j].1, tt_move, killers, ply);
                    }
                }
                self.moves[self.idx..len].sort_unstable_by(|a, b| b.0.cmp(&a.0));
                self.stage = 3;
            }
        }

        let (_, mv, see) = self.moves[self.idx];
        self.idx += 1;
        (Some(mv),see)
    }

}