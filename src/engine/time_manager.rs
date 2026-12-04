use std::time::{Duration, Instant};
use shakmaty::{Chess, Color, Move, Position};
use crate::engine::params::Params;

const MIN_TIME: Duration = Duration::from_millis(20);
const MAX_OPTIMUM_DIVISOR: u32 = 4;
const MAX_TIME_DIVISOR: u32 = 2;
const MIN_SCALE: f32 = 0.25;
const MAX_SCALE: f32 = 4.0;

// =====================================================================================================================//
// TIME BUDGET: WHAT THE CLOCK ALLOWS FOR THIS MOVE                                                                     //
// =====================================================================================================================//
#[derive(Clone, Copy, Debug)]
pub struct TimeBudget {
    pub optimum: Duration,
    pub maximum: Duration,
    pub scalable: bool,
}

impl TimeBudget {
    pub fn fixed(t: Duration) -> Self {
        Self { optimum: t, maximum: t, scalable: false }
    }
    pub fn infinite() -> Self {
        Self::fixed(Duration::MAX / 10)
    }
    pub fn from_go(
        pos: &Chess,
        wtime: Option<u64>,
        btime: Option<u64>,
        winc: Option<u64>,
        binc: Option<u64>,
        movetime: Option<u64>,
        depth: Option<u32>,
        nodes: Option<u64>,
        move_overhead: u64,
        params: &Params,
    ) -> Self {
        let overhead = Duration::from_millis(move_overhead);

        if let Some(ms) = movetime {
            return Self::fixed(Duration::from_millis(ms).saturating_sub(overhead));
        }
        if depth.is_some() || nodes.is_some() {
            return Self::infinite();
        }

        let (time, inc) = match pos.turn() {
            Color::White => (wtime, winc),
            Color::Black => (btime, binc),
        };
        // go infinite
        let Some(time) = time else { return Self::infinite() };

        let remaining = Duration::from_millis(time);
        let increment = Duration::from_millis(inc.unwrap_or(0));

        let mut optimum = remaining / params.tm_moves_to_go as u32 + increment.mul_f32(params.tm_inc_frac as f32 / 100.0);

        let complexity = (pos.legal_moves().len() as f32 / 25.0).clamp(0.8, 1.2);
        optimum = optimum.mul_f32(complexity);

        let max_optimum = (remaining / MAX_OPTIMUM_DIVISOR).max(MIN_TIME);
        optimum = optimum.clamp(MIN_TIME, max_optimum).saturating_sub(overhead);

        let maximum = (remaining / MAX_TIME_DIVISOR).saturating_sub(overhead).max(optimum);

        Self { optimum, maximum, scalable: true }
    }
}

// =====================================================================================================================//
// TIME MANAGER: ADJUSTS THE LIMIT DURING THE SEARCH                                                                    //
// =====================================================================================================================//
pub struct TimeManager {
    start_time: Instant,
    budget: TimeBudget,
    pub limit: Duration,
    best_move_stability: u32,
    score_stability: u32,
    prev_score: i32,
    prev_best_move: Option<Move>,
}

impl TimeManager {
    pub fn new(budget: TimeBudget, start_time: Instant) -> Self {
        Self {
            start_time,
            budget,
            limit: budget.optimum,
            best_move_stability: 0,
            score_stability: 0,
            prev_score: 0,
            prev_best_move: None,
        }
    }

    pub fn update(&mut self, score: i32, best_move: Option<Move>, node_frac: f64, params: &Params) {
        if !self.budget.scalable {
            return;
        }

        let score_change = score - self.prev_score;

        self.best_move_stability = if best_move == self.prev_best_move { self.best_move_stability + 1 } else { 0 };
        self.score_stability     = if score_change.abs() <= 15 { self.score_stability + 1 } else { 0 };
        self.prev_score     = score;
        self.prev_best_move = best_move;

        let mut scale = best_move_factor(self.best_move_stability)
            * score_stability_factor(self.score_stability)
            * score_change_factor(score_change, params.tm_score_drop_scale, params.tm_score_drop_thr);

        if scale >= 1.0 {
            scale *= 2.0;
        }

        scale *= node_factor(node_frac, params.tm_node_base, params.tm_node_mult);
        scale = scale.clamp(MIN_SCALE, MAX_SCALE);

        self.limit = self.budget.optimum.mul_f32(scale).min(self.budget.maximum);
    }

    pub fn should_stop(&self) -> bool {
        self.start_time.elapsed() > self.limit
    }

    pub fn elapsed(&self) -> Duration {
        self.start_time.elapsed()
    }
}

// =====================================================================================================================//
// SCALING FACTORS                                                                                                      //
// =====================================================================================================================//

fn best_move_factor(stability: u32) -> f32 {
    match stability {
        0 => 1.2,
        1..=3 => 1.0,
        4..=6 => 0.9,
        _ => 0.75,
    }
}

fn score_stability_factor(stability: u32) -> f32 {
    match stability {
        0 => 1.1,
        1..=5 => 1.0,
        _ => 0.9,
    }
}
fn score_change_factor(change: i32, tm_score_drop_scale : i32, tm_score_drop_thr : i32) -> f32 {
    if change < -tm_score_drop_thr {
        tm_score_drop_scale as f32 / 100.0
    } else if change > tm_score_drop_thr {
        0.9
    } else {
        1.0
    }
}
fn node_factor(node_frac: f64, base : i32, scale : i32) -> f32 {
    ((base as f64 / 100.0 - node_frac) * (scale as f64 / 100.0)) as f32
}