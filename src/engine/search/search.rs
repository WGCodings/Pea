use std::cmp;
use std::sync::atomic::Ordering;

use std::time::{Duration, Instant};
use shakmaty::{attacks, Bitboard, Chess, EnPassantMode, Move, Position};
use shakmaty::zobrist::{Zobrist64};
use crate::engine::corrhist::CorrhistKeys;
use crate::engine::eval::{evaluate};
use crate::engine::search::context::{make_move_nnue, unmake_move_nnue, SearchContext};
use crate::engine::search::ordering::{MovePicker};
use crate::engine::search::pv::PvTable;
use crate::engine::search::see::see;
use crate::engine::time_manager::{TimeBudget, TimeManager};
use crate::engine::tt::{encode_move, score_from_tt, tt_store, validate_move, Bound, TTEntry};
use crate::engine::types::{DRAW_SCORE, MATE_SCORE, MAX_INF, MAX_PLY, MIN_INF, NO_EVAL};
use crate::engine::utility::{print_search_info};
use crate::uci::state::UciState;

#[derive(Clone, Copy)]
pub struct SearchStats {
    pub nodes: u64,
    pub depth_sum: u64,
    pub depth_samples: u64,
    pub seldepth: u32,
    pub completed_depth: usize,
    pub duration: Duration,
    pub singular_extensions : u32
}

impl SearchStats {
    pub(crate) fn default() -> SearchStats {
        Self {
            nodes: 0,
            depth_sum: 0,
            depth_samples: 0,
            seldepth: 0,
            completed_depth: 0,
            duration: Duration::ZERO,
            singular_extensions: 0,
        }
    }
}

pub fn search(pos: &Chess, ctx: &mut SearchContext, uci : &UciState, max_depth: usize, budget: TimeBudget, max_nodes : u64) -> (i32, Move, Vec<Option<Move>>,SearchStats) {
    let start_time = Instant::now();

    ctx.time_limit = budget.optimum;
    ctx.node_limit = max_nodes;

    ctx.start_time = start_time;
    (*ctx.stop).store(false, Ordering::Relaxed);

    ctx.tt.increment_age();

    let mut tm = TimeManager::new(budget, start_time);
    let mut best_score = MIN_INF;
    let mut best_move = None;
    let mut pv = PvTable::new();
    let mut latest_pv;
    let mut prev_score: i32 = 0;
    let mut avg_score = 0;
    let mut tt_pv = vec![];



    for depth in 1..=max_depth {
        pv.clear();

        if tm.should_stop() && depth > 1 { break; }
        
        let score = if depth >= ctx.params.aspw_min_depth as usize{
            aspiration_search(pos, ctx, depth, prev_score, avg_score, &mut pv)
        } else {
            negamax(pos, ctx, depth, 0, MIN_INF, MAX_INF, true, false, &mut pv)
        };

        if (*ctx.stop).load(Ordering::Relaxed) && depth >1 { break; }


        let node_frac = match pv.best_move() {
            Some(m) => ctx.root_move_nodes[m.from().unwrap() as usize][m.to() as usize] as f64 / ctx.stats.nodes.max(1) as f64,
            None => 0.5,
        };
        tm.update(score, pv.best_move(), node_frac, ctx.params);

        // set hard limit
        ctx.time_limit = budget.optimum.mul_f32(ctx.params.tm_hard_mult as f32 / 100.0).min(budget.maximum);

        best_score = score;
        prev_score = score;
        avg_score = (avg_score * (depth as i32-1) + score) / depth as i32;
        best_move = pv.best_move();
        latest_pv = pv; // why use pv table if we get pv from tt? verification?
        ctx.stats.completed_depth = depth;

        if ctx.is_main {
            tt_pv = print_search_info(ctx, uci, pos, depth, best_score, tm.elapsed(), latest_pv);
        }

    }

    ctx.stats.duration = tm.elapsed();

    // Age history tables
    ctx.corrhist.age_entries();
    
    (best_score, best_move.unwrap(), tt_pv, ctx.stats)
}



#[inline(always)]
pub fn negamax(
    pos: &Chess,
    ctx: &mut SearchContext,
    mut depth: usize,
    ply: usize,
    mut alpha: i32,
    mut beta: i32,
    do_null : bool,
    cut_node : bool,
    pv: &mut PvTable,
) -> i32 {
    (*ctx.node_count).fetch_add(1, Ordering::Relaxed);
    ctx.stats.nodes += 1;
    ctx.stats.seldepth = cmp::max(ply as u32, ctx.stats.seldepth);
    ctx.stats.depth_sum += ply as u64;
    ctx.stats.depth_samples += 1;

    let is_root = ply == 0;
    let in_check = pos.is_check();
    let is_pv = beta-alpha >1;
    let is_excluded = ctx.excluded_move[ply].is_some();

    let mut best_score = MIN_INF;
    let mut corr = 0;
    let mut best_move = None;

    if ply > 0 {
        ctx.stack.double_exts[ply] = ctx.stack.double_exts[ply-1];
    }

    check_time(ctx);

    if !is_root{
        if ctx.is_threefold(pos) || ctx.is_50_moves(pos)  || pos.is_insufficient_material() {
            return DRAW_SCORE;
        }

        // mate distance pruning
        alpha = alpha.max(ply as i32- MATE_SCORE);
        beta = beta.min(MATE_SCORE - ply as i32 - 1);
        if alpha >= beta {
            return alpha;
        }

        if in_check {
            depth += 1;
        }
    }

    if (*ctx.stop).load(Ordering::Relaxed){ return DRAW_SCORE; }


    if depth <= 0 {
        (*ctx.node_count).fetch_sub(1, Ordering::Relaxed);
        ctx.stats.nodes -= 1;
        return quiescence(pos, ctx, alpha, beta,ply);
    }

    let hash = *ctx.repetition_stack.last().unwrap();
    let mut score;

    // =====================================================================================================================//
    // TT PROBE                                                                                                             //
    // =====================================================================================================================//

    let tt_entry = if !is_excluded {
        ctx.tt.probe(hash)
    } else {
        None
    };

    if !is_pv && !is_root && !is_excluded && tt_entry.is_some() {
        if let Some(score) = tt_entry.as_ref().and_then(|e| e.try_score(depth, alpha, beta, ply)) {
            return score;
        }
    }
    let raw_eval = if in_check {
        NO_EVAL
    } else if is_excluded {
        ctx.stack.evals[ply]
    } else if let Some(e) = tt_entry.as_ref().filter(|e| e.eval != NO_EVAL) {
        e.eval
    } else {
        let eval = evaluate(pos, ctx.network, &mut ctx.nnue, ctx.material_scaling, ctx.hmc_scaling, ctx.params);
        tt_store(hash, ctx, depth, 0, eval, Bound::None, None ,ply);
        eval
    };

    let mut corr_keys = CorrhistKeys::default();

    let static_eval = if is_excluded || in_check {
        raw_eval
    } else {
        corr_keys = CorrhistKeys::calculate_keys(&pos);
        corr = ctx.corrhist.correct_evaluation(pos, &ctx.stack.moves, ply, &corr_keys);
        raw_eval + corr
    };

    ctx.stack.evals[ply] = static_eval;

    let eval = if !in_check && !is_excluded { correct_static_eval_with_tt(ply, tt_entry.as_ref(), static_eval)} else {static_eval};

    // Safety
    if ply > 63{
        return if in_check { 0 } else { static_eval };
    }

    ctx.clear_killers_at(ply+1);


    let do_pruning = minors_or_majors(pos).count() >0 && !is_excluded;
    let improving = ctx.is_improving(ply, in_check);

    let mut can_futility_prune = false;

    // =====================================================================================================================//
    // HINDSIGHT REDUCTION/EXTENSION (idea from Viridithas)                                                                 //
    // =====================================================================================================================//
    if !is_root && !is_pv && !in_check && !is_excluded && ctx.stack.evals[ply - 1] != NO_EVAL {
        let prior_red = ctx.stack.reduction[ply - 1];
        let eval_sum = static_eval + ctx.stack.evals[ply - 1];

        if prior_red >= 3 && eval_sum <= 0 {
            depth += 1;
        }
        if depth >= 2 && prior_red >= 2 && eval_sum > 125 {
            depth -= 1;
        }
    }
    // Evaluation correction to quiet history
    // If our static eval is better than our opponents eval last move, then give malus to the opponents move.
    // If our static eval is worse than our opponents eval last move, give bonus.
    if !is_root && !in_check && !is_excluded && ctx.stack.evals[ply - 1] != NO_EVAL {
        if let Some(prev) = ctx.stack.moves[ply - 1] {
            if !prev.is_capture() && !prev.is_promotion() {
                let diff = static_eval + ctx.stack.evals[ply - 1];
                let bonus = (-(diff - ctx.params.eval_hist_offset) * ctx.params.eval_hist_mul / 32).clamp(-ctx.params.eval_hist_max, ctx.params.eval_hist_max);
                ctx.history.quiet.update(!pos.turn() as usize, &prev, bonus, 0, &[],ctx.stack.threats[ply - 1]);
            }
        }
    }

    // =====================================================================================================================//
    // REVERSE FUTILITY PRUNING                                                                                             //
    // =====================================================================================================================//
    let futility = (ctx.params.rfp_scaling as usize* depth) as i32 + ctx.params.rfp_improving_scaling * !improving as i32;
    if do_pruning && !is_pv && !in_check && depth <= ctx.params.rfp_max_depth as usize && !is_root && eval - futility >= beta {
        return (eval + beta)/2;
    }

    // =====================================================================================================================//
    // STATIC NULL MOVE PRUNING                                                                                             //
    // =====================================================================================================================//
    if  do_pruning && !in_check && !is_pv && !is_mate_score(beta) {
        let score_margin = ctx.params.snmp_scaling * depth as i32;
        if static_eval-score_margin >= beta {
            return static_eval-score_margin
        }
    }

    // =====================================================================================================================//
    // NULL MOVE PRUNING                                                                                                    //
    // =====================================================================================================================//
    let nmp_margin : i32 = -ctx.params.nmp_margin + ctx.params.nmp_scaling * depth as i32 + ctx.params.nmp_improving_scaling * improving as i32 ;

    if  do_pruning && !in_check && !is_pv &&
        static_eval + nmp_margin >= beta &&
        do_null && !is_root && cut_node &&
        ply >= ctx.nmp_min_ply &&
        depth >=ctx.params.nmp_min_depth as usize &&
        eval >= static_eval &&
        eval >= beta &&
        !is_mate_score(beta) {

        // TODO add term (static_eval-beta)/divisor to reduction formula

        let mut reduction = (ctx.params.nmp_base_reduction as usize + depth/ctx.params.nmp_reduction_scaling as usize).min(depth);

        reduction += 2*improving as usize;

        reduction = reduction.clamp(1,depth);

        let child_pos = pos.clone().swap_turn().unwrap();

        let hash_child = child_pos.zobrist_hash::<Zobrist64>(EnPassantMode::Legal).0;
        ctx.increase_history(hash_child);

        let last_nullmove = ctx.last_nullmove_index;
        ctx.last_nullmove_index = ctx.repetition_stack.len() - 1;

        ctx.stack.moves[ply] = None;

        let score = -negamax(&child_pos, ctx, depth - reduction, ply + 1, -beta, -beta + 1, false, false, &mut PvTable::new());

        ctx.last_nullmove_index = last_nullmove;
        ctx.decrease_history();

        if (*ctx.stop).load(Ordering::Relaxed){ return DRAW_SCORE;}

        if score >= beta && !is_mate_score(score) {

            // low depth or in verification, dont verify again
            if ctx.nmp_min_ply > 0 || depth < ctx.params.nmp_verif_depth as usize {
                return score;
            }

            // Source stockfish for idea
            ctx.nmp_min_ply = ply + 3 * (depth - reduction) / 4;
            let v_score = negamax(pos, ctx, depth - reduction, ply, beta - 1, beta, false, false, &mut PvTable::new());
            ctx.nmp_min_ply = 0;

            if (*ctx.stop).load(Ordering::Relaxed){ return DRAW_SCORE;}

            if v_score >= beta {
                return v_score;
            }
        }
    }


    // =====================================================================================================================//
    // RAZORING                                                                                                             //
    // =====================================================================================================================//
    if  do_pruning && !in_check && !is_pv
        && depth <= ctx.params.raz_max_depth as usize
        && static_eval + ctx.params.raz_thr *(depth as i32)  + improving as i32 * ctx.params.raz_improving_margin < alpha
    {
        let razor_score = quiescence(pos,ctx,alpha,beta,ply);
        if razor_score <= alpha{
            return razor_score;
        }
    }

    // =====================================================================================================================//
    // FUTILITY PRUNING PART 1                                                                                              //
    // =====================================================================================================================//
    if  depth <= ctx.params.fp_max_depth as usize && !is_pv && !in_check && !is_mate_score(alpha) && !is_mate_score(beta) && !is_excluded{
        let margin = ctx.params.fp_base+ depth as i32 * ctx.params.fp_scaling + ctx.params.fp_improving_margin * improving as i32;
        can_futility_prune = static_eval+margin <= alpha;
    }

    let moves = pos.legal_moves();


    // best move is encoded in the tt as 16 bits but does not contain all info,
    // so when we need it we reconstruct the tt move based on all available legal moves
    let tt_move = tt_entry.as_ref().and_then(|e| {
        let encoded = encode_move(e.best_move);
        if encoded == 0 { return None; }
        validate_move(encoded,&moves)
    });


    // =====================================================================================================================//
    // INTERNAL ITERATIVE REDUCTION                                                                                         //
    // =====================================================================================================================//
    // TODO try extra reduction of larger depth
    // TODO add cutnode condition
    // TODO There is also an idea of reducing depth by more if the node has been searched before at a depth greater than or equal to current depth, but yet no hash move is found.
    if tt_move.is_none() && depth >= ctx.params.iir_min_depth as usize{
        depth -= 1;
    }

    // =====================================================================================================================//
    // PROBCUT                                                                                                              //
    // =====================================================================================================================//
    // TODO optimise, filter captures from moves above and calculate SEE once
    // TODO experiment with parameters, maybe add improving heuristic later

    let probcut_beta = beta + ctx.params.pc_beta_margin - i32::from(improving) * ctx.params.pc_improving_margin;
    let probcut_depth = depth.saturating_sub(4).max(1);

    let tt_blocks = tt_entry.as_ref().is_some_and(|e| {
        e.depth as usize >= probcut_depth + 1 && score_from_tt(e.score, ply) < probcut_beta
    });


    if !is_excluded
        && !in_check
        && depth >= ctx.params.pc_min_depth as usize
        && !is_mate_score(beta)
        && !tt_blocks
        && cut_node
    {

        let mut captures = pos.capture_moves();
        ctx.ordering.order_captures(pos, &mut captures, tt_move.as_ref());

        for mv in captures {

            // TODO only do probcut for captures with high histroy?

            if see(pos,mv) as i32 <= (probcut_beta - static_eval)*1024/ctx.params.pc_see_divisor {
                continue;
            }

            let mut child_pos = pos.clone();

            child_pos.play_unchecked(mv);

            make_move_nnue(pos, &child_pos, &mv ,&mut ctx.nnue);

            ctx.stack.moves[ply] = Some(mv);

            let hash_child = child_pos.zobrist_hash::<Zobrist64>(EnPassantMode::Legal).0;

            ctx.increase_history(hash_child);

            let mut probcut_score = -quiescence(&child_pos, ctx, -probcut_beta, -probcut_beta + 1, ply + 1);

            if probcut_score >= probcut_beta {
                probcut_score = -negamax(&child_pos, ctx, probcut_depth-1, ply + 1, -probcut_beta, -probcut_beta + 1, false, false, &mut PvTable::new());
            }

            ctx.decrease_history();

            unmake_move_nnue(pos, ctx.network, &mut ctx.nnue);

            ctx.stack.moves[ply] = None;

            if (*ctx.stop).load(Ordering::Relaxed){
                return DRAW_SCORE;
            }

            if probcut_score >= probcut_beta {
                tt_store(hash, ctx, probcut_depth+1, probcut_score, raw_eval, Bound::Lower, Some(mv), ply);
                return probcut_score - (probcut_beta - beta);
            }
        }
    }

    // =====================================================================================================================//
    // SINGULAR EXTENSION INFO                                                                                              //
    // =====================================================================================================================//

    let se_info: Option<(Move, i32)> = if !is_root && !is_excluded && depth >= ctx.params.se_min_depth as usize{
        tt_move.as_ref().and_then(|tt_mv| {
            tt_entry.as_ref().and_then(|entry| {
                let tt_depth_ok = entry.depth as usize + ctx.params.se_depth_ok as usize>= depth;
                let tt_score = score_from_tt(entry.score, ply);
                let not_mate = !is_mate_score(tt_score.abs());
                let is_lower_bound = matches!(entry.bound, Bound::Lower | Bound::Exact);

                if tt_depth_ok && not_mate && is_lower_bound {
                    Some((tt_mv.clone(), tt_score))
                } else {
                    None
                }
            })
        })
    } else {
        None
    };


    let mut moves_searched : i32 = 0;
    let mut local_pv = PvTable::new();
    let mut quiets_searched: Vec<Move> = Vec::new();
    let mut tacticals_searched: Vec<Move> = Vec::new();
    let mut node_type = Bound::Upper;

    ctx.stack.threats[ply] = threats(pos);

    let mut picker = MovePicker::new(&moves);

    while let Some(mv) = picker.pick_nick(&ctx.ordering, pos, ctx, tt_move.as_ref(), &ctx.killers[ply], ply) {
        // Skip excluded move (used during singular extension search)
        if ctx.excluded_move[ply] == Some(mv) {
            continue;
        }

        local_pv.clear();

        let is_capture = mv.is_capture();
        let is_quiet = !is_capture && !mv.is_promotion() ;

        // =====================================================================================================================//
        // FUTILITY PRUNING PART 2                                                                                              //
        // =====================================================================================================================//
        if can_futility_prune && moves_searched >ctx.params.fp_min_moves_searched && is_quiet{
            continue;
        }

        // =====================================================================================================================//
        // QUIET HISTORY PRUNING                                                                                                      //
        // =====================================================================================================================//
        // TODO FINETUNE PARAMETERS TO MAKE IT WORK ADD CAPTURE HISTORY PRUNING WITH LARGER MARGIN
        if !in_check
            && !is_pv
            && depth <= ctx.params.hist_prune_depth as usize
            && moves_searched > 0  // never prune first move?
        {
            if is_quiet{
                let hist =
                    ctx.history.quiet.get(pos, &mv, ctx.stack.threats[ply])
                        + ctx.history.continuation.get(&mv, ply, &ctx.stack.moves);
                if hist < -(ctx.params.hist_prune_margin * depth as i32) {
                    continue;
                }
            }
        }


        let see = see(pos, mv);

        // =====================================================================================================================//
        // LATE MOVE PRUNING                                                                                                    //
        // =====================================================================================================================//
        // TODO add history to tune threshold
        let mut lmp_moves= ctx.params.lmp_base
            + depth as i32 * ctx.params.lmp_lin_scaling
            + depth as i32 * depth as i32 * ctx.params.lmp_quad_scaling;
        if !improving {
            lmp_moves = lmp_moves * ctx.params.lmp_improving_perc / 1000;
        }
        if depth <= ctx.params.lmp_max_depth as usize
            && !is_pv
            && !in_check
            && moves_searched > lmp_moves
            && is_quiet {
            if see <= 0 {
                continue;
            }
        }
        // =====================================================================================================================//
        // HANGING PIECE PRUNING                                                                                                //
        // Prunes bad captures and quiet moves that hang pieces. It feels a little dangerous but it works so I leave it for now //
        // To be tuned later.                                                                                                   //
        // =====================================================================================================================//
        // From WIKI : This is usually done with a linear depth margin for captures, and a quadratic depth margin for quiets, though such details may vary.

        if !is_pv && !is_root && !in_check && !is_quiet{
            if (see as i32) <  - ctx.params.hpp_tactical_scaling * depth as i32  {
                continue;
            }
        }
        if !is_pv && !is_root && !in_check && is_quiet{
            if (see as i32) <  - ctx.params.hpp_quiet_scaling * depth as i32 * depth as i32  {
                continue;
            }
        }

        // =========================================================
        // SINGULAR EXTENSIONS (Thanks to Simbelmyne)
        // =========================================================
        let mut extension: i32 = 0;

        if let Some((ref se_mv, tt_score)) = se_info {
            if *se_mv == mv  {

                let mut se_pv = PvTable::new();

                let se_beta = (tt_score - ctx.params.se_scaling * depth as i32).max(-MATE_SCORE);
                let se_depth = (depth - 1) / 2;



                ctx.excluded_move[ply] = Some(mv);
                let se_score = negamax(pos, ctx, se_depth, ply, se_beta - 1, se_beta, false, cut_node, &mut se_pv);
                ctx.excluded_move[ply] = None;


                if (*ctx.stop).load(Ordering::Relaxed) { return DRAW_SCORE; }

                if se_score < se_beta  {
                    ctx.stats.singular_extensions += 1;
                    extension += 1;

                    if !is_pv
                        && se_score + (ctx.params.se_dext_margin) < se_beta
                        && ctx.stack.double_exts[ply] <= ctx.params.se_max_nr_dext
                    {
                        // Double extensions
                        extension += 1;
                        ctx.stack.double_exts[ply] += 1;
                        // Triple extensions
                        if is_quiet && se_score + (ctx.params.se_text_margin) < se_beta {
                            extension += 1;
                        }
                        if se_score <= se_beta - (100 + 150 * i32::from(!is_quiet)){
                            extension += 1;
                        }


                    }
                } else if se_beta >= beta{
                    return se_beta;
                }
                else if tt_score >= beta {
                    extension -= 1;
                }
                /*

                else if cut_node {
                    extension -= 2;
                }
                */
            }
        }

        // TODO TEST IF PROMOTIONS ARE BEST ADDED TO QUIETS OR TACTICALS
        // Punish bad quiets and tacticals
        if is_quiet {
            // penalize quiets that fail low
            quiets_searched.push(mv);
        }
        // malus for captures that did not fail high
        if !is_quiet {
            tacticals_searched.push(mv);
        }

        let incremented_z = pos.update_zobrist_hash::<Zobrist64>(Zobrist64(hash), mv, EnPassantMode::Legal);

        let mut child_pos = pos.clone();

        child_pos.play_unchecked(mv);

        let hash_child = incremented_z.unwrap_or_else(|| child_pos.zobrist_hash::<Zobrist64>(EnPassantMode::Legal)).0;

        ctx.tt.prefetch(hash_child);

        make_move_nnue(pos, &child_pos,&mv, &mut ctx.nnue);

        ctx.increase_history(hash_child);

        // Push move into stack for continuation history
        ctx.stack.moves[ply] = Some(mv);

        let nodes_pm = ctx.stats.nodes; // nodes pre move

        // =====================================================================================================================//
        // START PVS SEARCH WITH FULL WINDOW FOR THE FIRST MOVE AND LMR FOR LATE MOVES                                          //
        // =====================================================================================================================//

        let extended_depth = (depth as i32 + extension).max(0) as usize;
        if moves_searched == 0{
            score = -negamax(&child_pos, ctx, extended_depth - 1, ply + 1, -beta, -alpha, true, !is_pv && !cut_node, &mut local_pv);
        }
        else {
            let mut reduction : i32;
            let mut red_clamped : usize = 0;

            if moves_searched >=ctx.params.lmr_min_searches && depth >= ctx.params.lmr_min_depth as usize && !in_check{

                let (base, scaling) = if is_quiet {
                    (ctx.params.lmr_red_constant, ctx.params.lmr_red_scaling)
                } else {
                    (ctx.params.lmr_red_constant_noisy, ctx.params.lmr_red_scaling_noisy)
                };

                // Base reductionQ
                reduction = (base + (depth as f32).ln() * (moves_searched as f32).ln() / scaling) as i32;
                
                // TODO decrease if passed pawn push

                if let Some(ttm) = tt_move {
                    if ttm.is_capture() || ttm.is_promotion() {
                        reduction += 1;
                    }
                }

                reduction += i32::from(!improving);

                reduction += i32::from(cut_node);

                reduction -= corr.abs()/ctx.params.lmr_corr_scaling;


                if see as i32 <= ctx.params.lmr_see_thr {
                    reduction += 1;
                }

                if child_pos.is_check(){
                    reduction -=1;
                }
                if is_pv{
                    reduction -= 1;
                }

                let hist_red = if is_quiet {
                    (ctx.history.quiet.get(pos, &mv, ctx.stack.threats[ply])
                        + ctx.history.continuation.get(&mv, ply, &ctx.stack.moves)) / ctx.params.lmr_history_divisor
                } else {
                    ctx.history.noisy.get(pos, &mv, ctx.stack.threats[ply]) / ctx.params.lmr_history_divisor_noisy
                };

                reduction -= hist_red;

                red_clamped = (reduction.max(0) as usize).clamp(0,extended_depth - 1);

            }

            ctx.stack.reduction[ply] = red_clamped as i32;

            score = -negamax(&child_pos, ctx, (extended_depth - 1 - red_clamped).max(0) , ply + 1, -alpha-1, -alpha, true, true, &mut local_pv);

            ctx.stack.reduction[ply] = 0;

            let mut new_depth = extended_depth - 1;

            if score > alpha && red_clamped >0 {

                let reduced_depth = new_depth - red_clamped;

                if score > best_score + ctx.params.lmr_ext_margin + 2 * new_depth as i32{
                    new_depth += 1;
                }
                if new_depth > reduced_depth {
                    score = -negamax(&child_pos, ctx, new_depth, ply + 1, -alpha - 1, -alpha, true, !cut_node, &mut local_pv);
                }
            }
            if score > alpha && score < beta {
                score = -negamax(&child_pos, ctx, new_depth, ply + 1, -beta, -alpha, true, false, &mut local_pv);
            }
        }

        // Pop move from stack
        ctx.stack.moves[ply] = None;

        ctx.decrease_history();
        unmake_move_nnue(pos, ctx.network, &mut ctx.nnue);

        ctx.update_root_move_nodes(is_root, &mv, nodes_pm);

        moves_searched +=1;

        if score > best_score {
            best_score = score;
            best_move = Some(mv);
        }

        // Add pv for mate scores where score = beta. Fixes possible missing pv for mating move
        if is_pv && score > alpha {
            pv.add_child_to_parent(mv, &local_pv);
        }

        if score >= beta {
            let bonus = ctx.params.cont_hist_scaling * depth as i32 - ctx.params.cont_hist_base;
            let malus = ctx.params.cont_hist_malus_scaling * depth as i32 - ctx.params.cont_hist_malus_base;

            let bonus_capture = (ctx.params.cont_hist_scaling_noisy * depth as i32 - ctx.params.cont_hist_base_noisy).min(2000);
            let malus_capture = (ctx.params.cont_hist_malus_scaling_noisy * depth as i32 - ctx.params.cont_hist_malus_base_noisy).min(3000);
            node_type = Bound::Lower;

            if !is_capture{

                ctx.store_killer(ply, mv);

                ctx.history.quiet.update(pos.turn() as usize,&mv,bonus,malus,&quiets_searched, ctx.stack.threats[ply]); // Update quiet history, bonus for move, malus for quiets searched

                ctx.history.continuation.update(ply, &mv, bonus, malus, &quiets_searched, &ctx.stack.moves); // Update continuation history, bonus for move, malus for quiets searched

                ctx.history.noisy.update(pos,&mv,0,malus_capture,&tacticals_searched, ctx.stack.threats[ply]);
            }else {
                ctx.history.noisy.update(pos,&mv,bonus_capture,malus_capture,&tacticals_searched,ctx.stack.threats[ply]);
            }
            break;
        }
        if score > alpha {
            alpha = score;
            node_type = Bound::Exact;
        }
    }

    if moves_searched == 0{
        if is_excluded { return alpha; }
        return i32::from(in_check) * (-MATE_SCORE + ply as i32);
    }

    if !is_excluded && !in_check && !best_move.is_some_and(|mv| mv.is_capture() || mv.is_promotion())
        && !(node_type == Bound::Lower && best_score <= static_eval)
        && !(node_type == Bound::Upper && best_score >= static_eval) {
        ctx.corrhist.update_correction_history(pos, depth as i32, best_score - static_eval, &ctx.stack.moves, ply, &corr_keys);
    }


    if !(*ctx.stop).load(Ordering::Relaxed) && !is_excluded{
        tt_store(hash, ctx, depth, best_score, raw_eval,node_type, best_move,ply);
    }
    best_score
}

// =====================================================================================================================//
// Q SEARCH                                                                                                             //
// =====================================================================================================================//

#[inline(always)]
pub fn quiescence(
    pos: &Chess,
    ctx: &mut SearchContext,
    mut alpha: i32,
    beta: i32,
    ply : usize
) -> i32 {

    ctx.stats.nodes += 1;
    (*ctx.node_count).fetch_add(1, Ordering::Relaxed);
    check_time(ctx);
    if (*ctx.stop).load(Ordering::Relaxed){ return DRAW_SCORE; }

    if ctx.is_threefold(pos) || ctx.is_50_moves(pos) {
        return DRAW_SCORE;
    }

    let in_check = pos.is_check();

    let hash = *ctx.repetition_stack.last().unwrap();

    // TT probe for qsearch
    let tt_entry = ctx.tt.probe(hash);

    if tt_entry.is_some() {
        if let Some(score) = tt_entry.as_ref().and_then(|e| e.try_score(0, alpha, beta, ply)) {
            return score;
        }
    }

    // TODO if in check, generate all evasions, not only capture evasions
    let raw_eval = if in_check{
        NO_EVAL
    }
    else if let Some(entry) = tt_entry.as_ref().filter(|e| e.eval != NO_EVAL) {
        entry.eval
    } else {
        let eval = evaluate(pos, ctx.network, &mut ctx.nnue, ctx.material_scaling, ctx.hmc_scaling, ctx.params);
        tt_store(hash, ctx, 0, 0, eval, Bound::None, None ,ply);
        eval
    };

    let static_eval = if in_check{
        -MATE_SCORE + ply as i32
    } else{
        raw_eval + ctx.corrhist.correct_evaluation(pos,&ctx.stack.moves,ply, &CorrhistKeys::calculate_keys(pos))
    };

    let eval = if !in_check { correct_static_eval_with_tt(ply, tt_entry.as_ref(), static_eval)} else {static_eval};

   if eval >= beta {
        return eval;
    }

    if eval > alpha {
        alpha = eval;
    }

    let mut node_type = Bound::Upper;
    let mut best_move = None;
    let mut moves_searched = 0;
    let mut best_score = if in_check { alpha } else { eval };

    // Check evasions
    let mut moves = pos.capture_moves();

    let tt_move = tt_entry.as_ref().and_then(|e| validate_move(encode_move(e.best_move), &moves));
    ctx.ordering.order_captures(pos, &mut moves, tt_move.as_ref());

    let futility_margin = eval + ctx.params.qs_futility_margin;
    let prev_move_to = if ply > 0 { ctx.stack.moves[ply-1].map(|m| m.to())} else { None };

    for mv in moves {

        let see = see(pos, mv) as i32;

        if see < 0 {
            continue;
        }

        moves_searched +=1;

        let is_recapture = Some(mv.to()) == prev_move_to;

        // If we think this capture can not raise alpha based on stand pat + margin, skip the move
        // Only if not in check and opponents previous move was not a capture on same square, because then we are in capture sequence and scores are noisy
        let can_futility_prune = !in_check && see <=0 && futility_margin < alpha && !is_mate_score(alpha) && !is_recapture;

        let can_late_move_prune = !in_check && !is_mate_score(alpha) && !is_recapture && moves_searched > 2;

        let incremented_z = pos.update_zobrist_hash::<Zobrist64>(Zobrist64(hash), mv, EnPassantMode::Legal);

        let mut child = pos.clone();

        child.play_unchecked(mv);

        if !child.is_check() {
            if can_futility_prune { best_score = best_score.max(futility_margin);continue;}
            if can_late_move_prune { continue; }
        }

        let child_hash = incremented_z.unwrap_or_else(|| child.zobrist_hash::<Zobrist64>(EnPassantMode::Legal)).0;

        ctx.tt.prefetch(child_hash);

        make_move_nnue(pos, &child, &mv, &mut ctx.nnue);

        ctx.increase_history(child_hash);

        ctx.stack.moves[ply] = Some(mv);

        let score = -quiescence(&child, ctx, -beta, -alpha,ply+1);

        ctx.stack.moves[ply] = None;

        ctx.decrease_history();

        unmake_move_nnue(pos, ctx.network, &mut ctx.nnue);

        if score > best_score {
            best_score = score;
        }

        if score >= beta {
            if !(*ctx.stop).load(Ordering::Relaxed) {
                tt_store(hash, ctx, 0, score, raw_eval, Bound::Lower, Some(mv), ply);
            }
            return score;
        }

        if score > alpha {
            node_type = Bound::Exact;
            best_move = Some(mv);
            alpha = score;
        }
    }
    if !(*ctx.stop).load(Ordering::Relaxed) {
        tt_store(hash, ctx, 0, best_score, raw_eval,node_type,best_move,ply);
    }
    best_score
}

// =====================================================================================================================//
// ASPIRATION SEARCH                                                                                                    //
// =====================================================================================================================//

#[inline(always)]
fn aspiration_search(pos: &Chess, ctx: &mut SearchContext, max_depth: usize, prev_score: i32, avg_score : i32, pv: &mut PvTable) -> i32 {
    let mut window = ctx.params.aspw_window_size + avg_score.abs()/50;
    let mut alpha = prev_score - window;
    let mut beta = prev_score + window;
    let mut depth = max_depth;

    loop {
        let score = negamax(pos, ctx, depth, 0, alpha, beta, true, false, pv);

        if (*ctx.stop).load(Ordering::Relaxed) { return score; }

        if score <= alpha {
            beta = (alpha + beta) / 2;
            alpha = cmp::max(alpha - window, MIN_INF);
            depth = max_depth;
        } else if score >= beta {
            beta = cmp::min(beta + window, MAX_INF);
            if depth > 1 && depth + 3 > max_depth {
                if !is_mate_score(score){
                    depth = (depth-1).max(max_depth.saturating_sub(3)).max(1);
                }
            }
        } else {
            return score;
        }

        window = (window as f32 * ctx.params.aspw_widening_factor) as i32;
    }
}
#[inline(always)]
fn check_time(ctx: &SearchContext) {
    if ctx.stats.nodes % 2047 == 0 {
        if (ctx.start_time.elapsed() >= ctx.time_limit) || (ctx.stats.nodes >= ctx.node_limit) {
            (*ctx.stop).store(true, Ordering::Relaxed);
        }
    }
}

#[inline(always)]
fn minors_or_majors(pos : &Chess) -> Bitboard {
    let board = pos.board();
    (board.rooks_and_queens() | board.knights() | board.bishops()) & pos.us()
}
#[inline(always)]
fn is_mate_score(score : i32) -> bool {
    score.abs() >= MATE_SCORE-MAX_PLY as i32
}

#[inline(always)]
pub fn threats(pos: &Chess) -> Bitboard {
    let board = pos.board();
    let occupied = board.occupied();
    let mut threats = Bitboard::EMPTY;
    for sq in board.by_color(!pos.turn()) {
        let piece = board.piece_at(sq).unwrap();
        threats |= attacks::attacks(sq, piece, occupied);
    }
    threats
}

// Helper function to replace the static eval with the score from the tt if bounds allow it
#[inline(always)]
fn correct_static_eval_with_tt(ply : usize, tt_entry: Option<&TTEntry>, static_eval : i32) -> i32{
    if let Some(e) = tt_entry {
        let tt_score = score_from_tt(e.score, ply);
        let usable = match e.bound {
            Bound::Exact => true,
            Bound::Lower => tt_score > static_eval,
            Bound::Upper => tt_score < static_eval,
            Bound::None  => false,
        };
        if usable && !is_mate_score(tt_score) {
            return tt_score;
        }
    }
    static_eval
}