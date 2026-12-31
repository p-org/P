#![forbid(unsafe_code)]
//! Pure static model-quality linter (`L0101+` blocking lints & `W0101+` warnings).

mod entry_loops;
mod foreach_order;
mod reachability;
mod scenario;
mod util;

use p_diag::Diagnostic;
use p_ir::CoreProgram;

/// Runs all pure static lint rules over a lowered [`CoreProgram`].
///
/// Diagnostics emitted:
/// - `W0101` ([`p_diag::codes::W_FOREACH_ORDER_DEP`]): non-blocking warning for order-dependent
///   `foreach` over unordered `set`/`map` in the verifiable subset.
/// - `W0102` ([`p_diag::codes::W_ENTRY_LOOP`]): non-blocking warning for entry code that can lead
///   back to its own state without taking a message.
/// - `L0101` ([`p_diag::codes::L_DEAD_STATE`]): blocking lint for states unreachable from `start`.
/// - `L0102` ([`p_diag::codes::L_COLD_SCENARIO_START`]): blocking lint for trivially cold
///   `scenario` start states or `scenario` monitors lacking any `cold` state.
/// - `L0103` ([`p_diag::codes::L_UNREACHABLE_HANDLER`]): blocking lint for unreachable monitor
///   handlers, unreachable machine handlers, and statements following unconditional `goto`/`raise`/`return`.
/// - `L0104` ([`p_diag::codes::L_UNINIT_REF`]): blocking lint for variables without a default value
///   that may be read before they have one. `p-sema` finds them.
pub fn lint_program(core: &CoreProgram) -> Vec<Diagnostic> {
    let mut diags = Vec::new();
    foreach_order::check(core, &mut diags);
    entry_loops::check(core, &mut diags);
    reachability::check(core, &mut diags);
    scenario::check(core, &mut diags);
    diags.extend(core.unassigned.iter().cloned());
    diags.retain(|d| {
        let place = d.primary_span().map(|span| span.file);
        place.is_none_or(|file| !core.files_of_others.contains(&file))
    });
    diags
}

/// Returns `true` if `diag` is a blocking model-quality lint (`L0100+` code band).
///
/// Non-blocking warnings (`W0101`, `W0102`) return `false`.
pub fn is_blocking_lint(diag: &Diagnostic) -> bool {
    diag.code.is_some_and(is_blocking_lint_code)
}

/// Filters `diags` to only the blocking model-quality lints (`L0100+`).
pub fn blocking_lints(diags: &[Diagnostic]) -> Vec<&Diagnostic> {
    diags.iter().filter(|d| is_blocking_lint(d)).collect()
}

/// Returns `true` if `diags` contains at least one blocking lint (`L0100+`).
pub fn has_blocking_lints(diags: &[Diagnostic]) -> bool {
    diags.iter().any(is_blocking_lint)
}

fn is_blocking_lint_code(code: &str) -> bool {
    code.strip_prefix('L')
        .and_then(|num| num.parse::<u32>().ok())
        .is_some_and(|n| n >= 100)
}
