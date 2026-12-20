use serde::{Deserialize, Serialize};


// =====================================================================================================================//
// ALL OUR SEARCH PARAMETERS, CAN BE LOADED AND SAVE TO FROM YAML                                                       //
// =====================================================================================================================//
#[derive(Clone, Serialize, Deserialize)]
pub struct Params {
    pub raz_max_depth: i32,
    pub raz_thr: i32,
    pub raz_improving_margin: i32,

    pub nmp_margin: i32,
    pub nmp_scaling: i32,
    pub nmp_improving_scaling: i32,
    pub nmp_min_depth: i32,
    pub nmp_base_reduction: i32,
    pub nmp_reduction_scaling: i32,
    pub nmp_verif_depth: i32,

    pub snmp_scaling: i32,

    pub lmr_min_searches: i32,
    pub lmr_min_depth: i32,
    pub lmr_red_constant: f32,
    pub lmr_red_scaling: f32,
    pub lmr_history_divisor: i32,
    pub lmr_see_thr: i32,
    pub lmr_corr_scaling: i32,
    pub lmr_tt_capture: i32,
    pub lmr_not_improving: i32,
    pub lmr_cut_node: i32,
    pub lmr_bad_see: i32,
    pub lmr_child_check: i32,
    pub lmr_is_pv: i32,
    pub lmr_tt_pv: i32,

    pub aspw_min_depth: i32,
    pub aspw_window_size: i32,
    pub aspw_widening_factor: f32,

    pub fp_base: i32,
    pub fp_scaling: i32,
    pub fp_max_depth: i32,
    pub fp_improving_margin: i32,
    pub fp_min_moves_searched: i32,

    pub cont_hist_scaling: i32,
    pub cont_hist_base: i32,
    pub cont_hist_malus_scaling: i32,
    pub cont_hist_malus_base: i32,

    pub lmp_base: i32,
    pub lmp_lin_scaling: i32,
    pub lmp_quad_scaling: i32,
    pub lmp_max_depth: i32,

    pub rfp_scaling: i32,
    pub rfp_improving_scaling: i32,
    pub rfp_max_depth: i32,

    pub hpp_quiet_scaling: i32,
    pub hpp_tactical_scaling: i32,

    pub iir_min_depth: i32,
    pub se_dext_margin: i32,
    pub se_scaling: i32,
    pub se_depth_ok: i32,
    pub se_min_depth: i32,
    pub se_text_margin: i32,
    pub se_max_nr_dext: i32,
    pub hist_prune_margin: i32,
    pub hist_prune_depth: i32,
    pub pc_beta_margin: i32,
    pub pc_min_depth: i32,
    pub pc_improving_margin: i32,
    pub pc_see_divisor: i32,

    pub corrhist_material: i32,
    pub corrhist_pawn: i32,
    pub corrhist_minors: i32,
    pub corrhist_majors: i32,
    pub corrhist_npb: i32,
    pub corrhist_npw: i32,
    pub corrhist_cont2: i32,
    pub hmc_scaling: i32,
    pub mat_scaling_scale: i32,
    pub mat_scaling_base: i32,
    pub tm_moves_to_go: i32,
    pub tm_inc_frac: i32,
    pub tm_hard_mult: i32,
    pub tm_node_base: i32,
    pub tm_node_mult: i32,
    pub tm_score_drop_scale: i32,
    pub tm_score_drop_thr: i32,

    pub lmr_red_constant_noisy: f32,
    pub lmr_red_scaling_noisy: f32,
    pub lmr_history_divisor_noisy: i32,
    pub cont_hist_scaling_noisy: i32,
    pub cont_hist_malus_scaling_noisy: i32,
    pub cont_hist_base_noisy: i32,
    pub cont_hist_malus_base_noisy: i32,
    pub lmp_improving_perc: i32,
    pub qs_futility_margin: i32,
}

impl Params {
    pub fn default() -> Self {
        Self {
            // RAZORING
            raz_max_depth: 5,
            raz_thr: 268,
            raz_improving_margin: -2,
            // NULL MOVE PRUNING
            nmp_margin : 121,
            nmp_scaling : 20,
            nmp_improving_scaling: -5,
            nmp_min_depth: 3,
            nmp_base_reduction: 4,
            nmp_reduction_scaling: 4,
            nmp_verif_depth: 12,
            // STATIC NULL MOVE PRUNING
            snmp_scaling: 86,
            // LATE MOVE REDUCTION
            lmr_min_searches: 4,
            lmr_min_depth: 2,
            lmr_red_constant: 0.7504,
            lmr_red_scaling: 2.4690,
            lmr_red_constant_noisy: 0.0,
            lmr_red_scaling_noisy: 2.7,
            lmr_history_divisor: 8749,
            lmr_history_divisor_noisy: 4400,
            cont_hist_scaling_noisy: 150,
            cont_hist_malus_scaling_noisy: 300,
            cont_hist_malus_base_noisy: 100,
            cont_hist_base_noisy: 100,
            lmr_see_thr: 3,
            lmr_corr_scaling: 31,
            // ASPIRATION WINDOW
            lmr_tt_capture: 100,
            lmr_not_improving: 100,
            lmr_cut_node: 100,
            lmr_bad_see: 100,
            lmr_child_check: 100,
            lmr_is_pv: 100,
            lmr_tt_pv: 100,
            aspw_min_depth: 5,
            aspw_window_size: 32,
            aspw_widening_factor: 2.105,
            //FUTILITY PRUNING
            fp_base: 41,
            fp_scaling : 59,
            fp_max_depth: 8,
            fp_improving_margin: 3,
            fp_min_moves_searched: 2,
            // REVERSE FUTILITY PRUNING
            rfp_scaling: 48,
            rfp_improving_scaling: 106,
            rfp_max_depth: 10,
            // LATE MOVE PRUNING
            lmp_base: 4,
            lmp_lin_scaling: 3,
            lmp_quad_scaling: 0,
            lmp_max_depth: 5,
            lmp_improving_perc: 600,
            // N-PLY CONTINUATION HISTORY
            cont_hist_scaling: 377,
            cont_hist_base: 152,
            cont_hist_malus_scaling: 384,
            cont_hist_malus_base: 144,
            // hanging piece pruning
            hpp_quiet_scaling: 22,
            hpp_tactical_scaling: 86,
            // internal iterative deepening
            iir_min_depth: 2,
            se_dext_margin: 16,
            se_scaling: 3,
            se_depth_ok: 4,
            se_min_depth: 9,
            se_text_margin: 102,
            se_max_nr_dext: 8,
            // History pruning
            hist_prune_margin: 990,
            hist_prune_depth: 4,
            // probcut
            pc_beta_margin: 175,
            pc_min_depth: 5,
            pc_improving_margin: 50,
            pc_see_divisor: 1024,

            corrhist_material: 32,
            corrhist_pawn: 32,
            corrhist_minors: 32,
            corrhist_majors: 32,
            corrhist_npb: 32,
            corrhist_npw: 32,
            corrhist_cont2: 64,
            
            hmc_scaling: 300,
            mat_scaling_scale: 32,
            mat_scaling_base: 700,
            
            tm_moves_to_go: 30,
            tm_inc_frac: 80,
            tm_hard_mult: 500,
            tm_node_base: 150,
            tm_node_mult: 135,
            tm_score_drop_scale: 200,
            tm_score_drop_thr: 30,

            qs_futility_margin: 375,
            
        }
    }
}
