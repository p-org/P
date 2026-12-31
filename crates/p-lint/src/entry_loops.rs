use p_diag::{Diagnostic, codes};
use p_ir::p_sema::MachineKind;
use p_ir::{CoreProgram, looping_entry_states};

/// `W0102` (`W_ENTRY_LOOP`): entry code of a machine that can lead back to its own state without
/// the machine taking a message on the way.
pub(crate) fn check(core: &CoreProgram, diags: &mut Vec<Diagnostic>) {
    for machine in &core.machines {
        if machine.kind != MachineKind::Machine {
            continue;
        }
        let looping = looping_entry_states(core, machine);
        for state in machine.states.iter().filter(|s| looping.contains(&s.id)) {
            diags.push(
                Diagnostic::warning(
                    state.span,
                    format!(
                        "the entry code of state '{}' in machine '{}' can lead back to '{}' before the machine takes a message",
                        state.name, machine.name, state.name
                    ),
                )
                .with_code(codes::W_ENTRY_LOOP)
                .with_help(
                    "other machines run between two rounds, but the machine takes no message while it loops; to let it take messages, do one round per event, for example one that the machine sends to itself",
                ),
            );
        }
    }
}
