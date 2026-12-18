use shakmaty::{Chess, Move, MoveList, Position, Role};
use crate::engine::search::context::SearchContext;
use crate::engine::search::see::see;
use crate::engine::types::{MAX_HISTORY, MAX_PLY_CONTINUATION_HISTORY};
use arrayvec::ArrayVec;

#[derive(Clone)]
pub struct MoveOrdering {
    mvv_lva: [[i32; 6]; 6],
}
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
    ) -> i32 {


        // ============================================================
        // 1. TT move (highest priority)
        // ============================================================
        if Some(mv) == tt_move {
            return 1_000_000;
        }
        // ============================================================
        // 2. Captures W SEE
        // ============================================================
        // TODO ADD CAPTURE HISTORY
        if mv.is_capture() {
            let see = see(pos, *mv);
            let hist = ctx.history.noisy.get(pos, mv, ctx.stack.threats[ply]);

            if see > 0{
                return 800_000 + see as i32 + 16 * self.mvv_lva_score(pos, mv) + hist ;
            }
            else if see == 0{
                return 750_000 + hist;
            }
            else {
                return -5_000 + see as i32 + hist;
            }

        }
        // ============================================================
        // 3. Killer moves
        // ============================================================
        if killers[0].as_ref() == Some(mv) {
            return 700_000;
        }
        if killers[1].as_ref() == Some(mv) {
            return 699_000;
        }
        if killers[2].as_ref() == Some(mv) {
            return 698_000;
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

        if mv.from().is_some() && mv.from() == ctx.stack.nmp_threat_square[ply] {
            score = if score > 0 {
                (score * 200 / 100).min(score + MAX_HISTORY)
            } else {
                score + 20_000
            };
        }

        score
    }



    // =====================================================================================================================//
    // ASSIGN SCORE CAPTURE MOVES, SHOULD ADD SEE                                                                           //
    // =====================================================================================================================//
    // TODO ADD SEE AND CAPTURE HISTORY
    #[inline(always)]
    pub fn order_captures(&self, pos: &Chess, moves: &mut [Move], tt_move: Option<&Move>) {
        moves.sort_by_key(|mv| {
            if Some(mv) == tt_move { -1_000_000 }
            else {
                -self.mvv_lva_score(pos, mv)
            }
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

const NO_SCORE: i32 = i32::MIN >> 8;

pub struct MovePicker<'a> {
    moves: &'a MoveList,
    keys: ArrayVec<i32, 256>, // get a reference of movelist to reduce stack, keep track of move by keeping keys based on score and move index
    idx: usize,         // what move in list we on
    stage: u8,          // 0: ttmove, 1: score captures and killers, 2: all rest
}

#[inline(always)]
fn key(score: i32, i: usize) -> i32 { (score << 8) | i as i32 }
#[inline(always)]
fn index(key: i32) -> usize { (key & 0xFF) as usize }
#[inline(always)]
fn score(key: i32) -> i32 { key >> 8 }

impl <'a> MovePicker<'a> {
    // get reference to movelist, store packed score/index
    #[inline(always)]
    pub fn new(moves: &'a MoveList) -> Self {
        let mut keys = ArrayVec::new();
        for i in 0..moves.len() {
            keys.push(key(NO_SCORE, i));
        }
        MovePicker { moves, keys, idx: 0, stage: 0 }
    }

    #[inline(always)]
    pub fn pick_nick(&mut self, ordering: &MoveOrdering, pos: &Chess, ctx: &SearchContext,
                tt_move: Option<&Move>, killers: &[Option<Move>; 3], ply: usize) -> Option<Move> {
        let len = self.moves.len();

        if self.idx >= len { return None; }

        // return tt move and put it in front of movelist
        if self.stage == 0 {
            self.stage = 1;
            if let Some(tt) = tt_move {
                if let Some(j) = self.keys.iter().position(|&k| self.moves[index(k)] == *tt) {
                    self.keys.swap(0, j);
                    self.idx = 1;
                    return Some(*tt);
                }
            }
        }

        // get captures and killers and score them
        if self.stage == 1 {
            for j in self.idx..len {
                let i = index(self.keys[j]);
                let mv = self.moves[i];
                if mv.is_capture() || killers.contains(&Some(mv)) {
                    self.keys[j] = key(ordering.score_move(pos, ctx, &mv, tt_move, killers, ply), i);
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
                if self.keys[j] > self.keys[best] { best = j; }
            }

            if score(self.keys[best]) >= 698_000{
                self.keys.swap(self.idx, best);
            } else {
                // all captures/killers done, do quiets and sort them all at once
                for j in self.idx..len {
                    if score(self.keys[j]) == NO_SCORE {
                        let i = index(self.keys[j]);
                        self.keys[j] = key(ordering.score_move(pos, ctx, &self.moves[i], tt_move, killers, ply), i);
                    }
                }
                self.keys[self.idx..len].sort_unstable_by(|a, b| b.cmp(a));
                self.stage = 3;
            }
        }

        let i = index(self.keys[self.idx]);
        self.idx += 1;
        Some(self.moves[i])
    }
}