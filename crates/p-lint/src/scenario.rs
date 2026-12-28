use p_diag::{Diagnostic, codes};
use p_ir::CoreProgram;
use p_ir::p_sema::{MachineKind, Temperature};

/// `L0102` (`L_COLD_SCENARIO_START`): validates temperature structure of `scenario` monitors.
///
/// - A `scenario` start state must not be `cold` (trivially satisfied before observing behavior).
/// - A `scenario` must contain at least one `cold` state so the scenario is satisfiable.
pub(crate) fn check(core: &CoreProgram, diags: &mut Vec<Diagnostic>) {
    for machine in &core.machines {
        if machine.kind != MachineKind::Scenario {
            continue;
        }

        if let Some(start_id) = machine.start_state
            && let Some(start_st) = machine.states.iter().find(|s| s.id == start_id)
            && start_st.temperature == Temperature::Cold
        {
            diags.push(
                Diagnostic::warning(
                    start_st.span,
                    format!(
                        "scenario '{}' start state '{}' is trivially cold/accepting before observing any behavior",
                        machine.name, start_st.name
                    ),
                )
                .with_code(codes::L_COLD_SCENARIO_START)
                .with_help(
                    "make the scenario start state warm or hot and transition to a cold state only after observing the target scenario behavior",
                ),
            );
        }

        let has_cold_state = machine
            .states
            .iter()
            .any(|s| s.temperature == Temperature::Cold);
        if !has_cold_state {
            diags.push(
                Diagnostic::warning(
                    machine.span,
                    format!(
                        "scenario '{}' has no accepting cold state and can never be satisfied",
                        machine.name
                    ),
                )
                .with_code(codes::L_COLD_SCENARIO_START)
                .with_help(
                    "add a reachable `cold state` representing successful completion of the scenario",
                ),
            );
        }
    }
}
