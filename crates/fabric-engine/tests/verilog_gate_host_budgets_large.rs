#![cfg(feature = "verilog")]
// Each test target uses a different part of the shared budget fixtures.
#[allow(dead_code)]
#[path = "support/verilog_budget_shared.rs"]
mod budget_shared;
use budget_shared::assert_below_need_rejects;

#[test]
fn azure_budget_below_measured_need_fails_closed() {
    assert_below_need_rejects("azure-ai-inspired");
}

#[test]
fn datacenter_budget_below_measured_need_fails_closed() {
    assert_below_need_rejects("datacenter");
}

#[test]
fn nvl72_greenfield_budget_below_measured_need_fails_closed() {
    assert_below_need_rejects("nvl72-greenfield-fill");
}

#[test]
fn cm2_hypercube_budget_below_measured_need_fails_closed() {
    assert_below_need_rejects("cm2-hypercube");
}

#[test]
fn showcase_cm2_constraint_budget_below_measured_need_fails_closed() {
    assert_below_need_rejects("showcase-cm-2");
}

#[test]
fn gb200_ai_pod_960kw_budget_below_measured_need_fails_closed() {
    assert_below_need_rejects("gb200-ai-pod-960kw");
}

#[test]
fn gb200_dual_row_budget_below_measured_need_fails_closed() {
    assert_below_need_rejects("gb200-dual-row");
}

#[test]
fn gb200_4plane_breakout_budget_below_measured_need_fails_closed() {
    assert_below_need_rejects("gb200-4plane-breakout");
}

#[test]
fn gb200_16rack_budget_below_measured_need_fails_closed() {
    assert_below_need_rejects("gb200-16rack");
}

#[test]
fn gb200_merged_core_budget_below_measured_need_fails_closed() {
    assert_below_need_rejects("gb200-merged-core");
}

#[test]
fn gb200_aria_800g_budget_below_measured_need_fails_closed() {
    assert_below_need_rejects("gb200-aria-800g");
}

#[test]
fn gb200_single_hall_leaf_budget_below_measured_need_fails_closed() {
    assert_below_need_rejects("gb200-single-hall-leaf");
}

#[test]
fn nvidia_gb300_ai_factory_8su_budget_below_measured_need_fails_closed() {
    assert_below_need_rejects("nvidia-gb300-ai-factory-8su");
}

#[test]
fn showcase_cm_5_budget_below_measured_need_fails_closed() {
    assert_below_need_rejects("showcase-cm-5");
}

#[test]
fn showcase_lumi_budget_below_measured_need_fails_closed() {
    assert_below_need_rejects("showcase-lumi");
}

#[test]
fn showcase_alps_budget_below_measured_need_fails_closed() {
    assert_below_need_rejects("showcase-alps");
}

#[test]
fn showcase_summit_budget_below_measured_need_fails_closed() {
    assert_below_need_rejects("showcase-summit");
}

#[test]
fn showcase_frontier_budget_below_measured_need_fails_closed() {
    assert_below_need_rejects("showcase-frontier");
}

#[test]
fn showcase_el_capitan_budget_below_measured_need_fails_closed() {
    assert_below_need_rejects("showcase-el-capitan");
}

#[test]
fn showcase_aurora_budget_below_measured_need_fails_closed() {
    assert_below_need_rejects("showcase-aurora");
}

#[test]
fn showcase_colossus_budget_below_measured_need_fails_closed() {
    assert_below_need_rejects("showcase-colossus");
}
