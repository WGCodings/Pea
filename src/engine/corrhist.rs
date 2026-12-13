use std::marker::PhantomData;
use shakmaty::{Chess, Move, Position, Role};
use shakmaty::Color::{Black, White};
use crate::engine::hash::{PIECE_HASHES};
use crate::engine::params::Params;
// Special thanks to Jamie Whiting, author of Akimbo for inspiration and code examples. Only slight modifications were made.

const SIZE: usize = 16384;
const GRAIN: i32 = 256;

#[derive(Clone)]
pub struct CorrHistTables {
    pub material: CorrectionHistoryTable<MaterialKey>,
    pub pawn: CorrectionHistoryTable<PawnKey>,
    pub minors_kings: CorrectionHistoryTable<MinorsAndKingsKey>,
    pub majors_kings : CorrectionHistoryTable<MajorsAndKingsKey>,
    pub nonpawn_black: CorrectionHistoryTable<NonPawnBlackKey>,
    pub nonpawn_white: CorrectionHistoryTable<NonPawnWhiteKey>,
    pub cont2: CorrectionHistoryTable<Cont2Key>


}

impl CorrHistTables {
    pub(crate) fn clear(&mut self) {
        self.material.clear();
        self.pawn.clear();
        self.minors_kings.clear();
        self.majors_kings.clear();
        self.nonpawn_black.clear();
        self.nonpawn_white.clear();
        self.cont2.clear();
    }

    pub(crate) fn update_correction_history(&mut self, pos: &Chess, depth: i32, diff: i32, move_stack :&[Option<Move>], ply : usize, keys : &CorrhistKeys) {
        self.material.update_correction_history(pos, depth, diff,move_stack,ply, keys);
        self.pawn.update_correction_history(pos, depth, diff,move_stack,ply, keys);
        self.minors_kings.update_correction_history(pos, depth, diff,move_stack,ply, keys);
        self.majors_kings.update_correction_history(pos, depth, diff,move_stack,ply, keys);
        self.nonpawn_black.update_correction_history(pos, depth, diff,move_stack,ply, keys);
        self.nonpawn_white.update_correction_history(pos, depth, diff,move_stack,ply, keys);
        self.cont2.update_correction_history(pos, depth, diff, move_stack, ply, keys);
    }
    pub(crate) fn age_entries(&mut self) {
        self.material.age_entries();
        self.pawn.age_entries();
        self.minors_kings.age_entries();
        self.majors_kings.age_entries();
        self.nonpawn_black.age_entries();
        self.nonpawn_white.age_entries();
        //self.cont2.age_entries();
    }

    pub(crate) fn correct_evaluation(&self, pos: &Chess, move_stack :&[Option<Move>], ply : usize, keys : &CorrhistKeys) -> i32 {
        self.pawn.correct_evaluation(pos,move_stack,ply, keys)
            + self.minors_kings.correct_evaluation(pos,move_stack,ply, keys)
            + self.majors_kings.correct_evaluation(pos,move_stack,ply, keys)
            + self.material.correct_evaluation(pos,move_stack,ply, keys)
            + self.nonpawn_white.correct_evaluation(pos,move_stack,ply, keys)
            + self.nonpawn_black.correct_evaluation(pos,move_stack,ply, keys)
            + self.cont2.correct_evaluation(pos, move_stack, ply, keys)
    }
    pub fn new(params : &Params)->Self {
        Self {
            material: CorrectionHistoryTable::new(256,params.corrhist_material),
            pawn: CorrectionHistoryTable::new(256,params.corrhist_pawn),
            minors_kings: CorrectionHistoryTable::new(256,params.corrhist_minors),
            majors_kings: CorrectionHistoryTable::new(256,params.corrhist_majors),
            nonpawn_white : CorrectionHistoryTable::new(256,params.corrhist_npw),
            nonpawn_black : CorrectionHistoryTable::new(256,params.corrhist_npb),
            cont2: CorrectionHistoryTable::new(128, params.corrhist_cont2),
        }
    }
}

// Key can be different for other kinds of corrhist tables
pub trait CorrHistKey {
    fn key(move_stack :&[Option<Move>], ply : usize, keys : &CorrhistKeys) -> Option<usize>;
}

#[derive(Clone)]
pub struct CorrectionHistoryTable<K: CorrHistKey> {
    pub(crate) table: Box<[[i32; SIZE]; 2]>,
    pub scale: i32,
    pub max: i32,
    _marker: PhantomData<K>,
}

impl<K: CorrHistKey> CorrectionHistoryTable<K>{
    pub(crate) fn new(scale : i32, max_cp : i32) -> Self {
        Self {
            table: vec![[0i32; SIZE]; 2]
                .into_boxed_slice()
                .try_into()
                .unwrap(),
            scale,
            max: max_cp*scale,
            _marker: PhantomData
        }
    }
    // Age entries, reduce importance
    pub fn age_entries(&mut self) {
        self.table.iter_mut().flatten().for_each(|x| *x /= 2);
    }
    // Clear table
    pub fn clear(&mut self) {
        self.table.iter_mut().for_each(|t| t.fill(0));
    }

    // Update the correction history based on the key and difference between static eval and score
    pub fn update_correction_history(&mut self, pos: &Chess, depth: i32, eval_diff: i32, move_stack :&[Option<Move>], ply : usize, keys : &CorrhistKeys) {
        let Some(key) = K::key(move_stack, ply, keys) else { return };
        let entry = &mut self.table[usize::from(pos.turn())][key];
        let scaled_diff = eval_diff * GRAIN;
        let new_weight = 16.min(depth + 1);
        let update = *entry * (self.scale - new_weight) + scaled_diff * new_weight;
        *entry = i32::clamp(update / self.scale, -self.max, self.max);
    }

    // If key matches, correct raw eval with correction
    pub fn correct_evaluation(&self, pos: &Chess, move_stack :&[Option<Move>], ply : usize, keys : &CorrhistKeys) -> i32 {
        match K::key(move_stack, ply, keys) {
            Some(key) => self.table[usize::from(pos.turn())][key] / GRAIN,
            None      => 0,
        }
    }
}

// Pawn correction history
#[derive(Clone)]
pub struct PawnKey;
impl CorrHistKey for PawnKey {
    fn key(_: &[Option<Move>], _: usize, keys : &CorrhistKeys) -> Option<usize> {
        Some(keys.pawn as usize % SIZE)
    }
}

// material corrhistkey
#[derive(Clone)]
pub struct MaterialKey;
impl CorrHistKey for MaterialKey {
    fn key(_: &[Option<Move>], _: usize, keys : &CorrhistKeys) -> Option<usize> {
        Some(keys.material as usize % SIZE)
    }
}

#[derive(Clone)]
pub struct MinorsAndKingsKey;
impl CorrHistKey for MinorsAndKingsKey {
    fn key(_: &[Option<Move>], _: usize, keys : &CorrhistKeys) -> Option<usize> {
        Some(keys.minors as usize % SIZE)
    }
}

#[derive(Clone)]
pub struct MajorsAndKingsKey;
impl CorrHistKey for MajorsAndKingsKey {
    fn key(_: &[Option<Move>], _: usize, keys : &CorrhistKeys) -> Option<usize> {
        Some(keys.majors as usize % SIZE)
    }
}

#[derive(Clone)]
pub struct NonPawnWhiteKey;
impl CorrHistKey for NonPawnWhiteKey {
    fn key(_: &[Option<Move>], _: usize, keys : &CorrhistKeys) -> Option<usize> {
        Some(keys.nonpawn[White as usize] as usize % SIZE)
    }
}
#[derive(Clone)]
pub struct NonPawnBlackKey;

impl CorrHistKey for NonPawnBlackKey {
    fn key(_: &[Option<Move>], _: usize, keys : &CorrhistKeys) -> Option<usize>{
        Some(keys.nonpawn[Black as usize] as usize % SIZE)
    }
}

#[derive(Clone)]
pub struct Cont2Key;
impl CorrHistKey for Cont2Key {
    fn key(moves: &[Option<Move>], ply: usize, _ : &CorrhistKeys) -> Option<usize> {
        if ply < 2 { return None; }
        let (prev, last) = (moves[ply - 2]?, moves[ply - 1]?);
        let a = (prev.role() as usize - 1) * 64 + prev.to() as usize;
        let b = (last.role() as usize - 1) * 64 + last.to() as usize;
        Some((a * 384 + b) % SIZE)
    }
}

#[derive(Clone, Copy, Default)]
pub struct CorrhistKeys {
        pub pawn: u64,
        pub material: u64,
        pub minors: u64,
        pub majors: u64,
        pub nonpawn: [u64; 2],
    }
impl CorrhistKeys {
    // One function to calculate all hashes at once, no double work
    #[inline]
    pub fn calculate_keys(pos: &Chess) -> Self {
        let board = pos.board();
        let mut keys = CorrhistKeys::default();
        for color in [White, Black] {
            let c = color as usize;
            let us = board.by_color(color);
            for role in Role::ALL {
                let bb = us & board.by_role(role);
                let r = role as usize - 1;
                let mut hash = 0u64;
                for sq in bb { hash ^= PIECE_HASHES[c][r][sq as usize]; }
                match role {
                    Role::Pawn => keys.pawn ^= hash,
                    Role::Knight | Role::Bishop => { keys.minors ^= hash; keys.nonpawn[c] ^= hash; }
                    Role::Rook | Role::Queen => { keys.majors ^= hash; keys.nonpawn[c] ^= hash; }
                    Role::King => { keys.minors ^= hash; keys.majors ^= hash; keys.nonpawn[c] ^= hash; }
                }
                if role != Role::King { keys.material ^= PIECE_HASHES[c][r][bb.count()]; }
            }
        }
        keys
    }
}