//! `Unhashed` write-only field projection verification and helper (Specialist `W3-A2`).
//!
//! Bridges `p_ir::UnhashedMask` and `p_vm::code::Code::unhashed` with a compile-time/CI
//! bytecode soundness verifier guaranteeing that every field excluded from `Hash128` state
//! hashing is genuinely write-only (never read by any `Instr::LoadField` instruction).

use p_ir::CoreProgram;
use p_vm::code::{Code, Instr};

/// Summary of write-only (`unhashed`) fields detected in a compiled P program.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UnhashedSummary {
    /// Total number of non-ghost machine/monitor fields across all machines.
    pub total_fields: usize,
    /// Number of fields marked write-only / excluded from `Hash128` state hashing.
    pub unhashed_fields: usize,
    /// `(machine_name, unhashed_field_names)` for every machine with at least one unhashed field.
    pub per_machine: Vec<(String, Vec<String>)>,
}

/// Summarizes the projected `Code::unhashed` write-only field mask across all machines in `code`.
pub fn summarize_unhashed(code: &Code) -> UnhashedSummary {
    let mut total_fields = 0usize;
    let mut unhashed_fields = 0usize;
    let mut per_machine = Vec::new();

    for mdef in &code.machines {
        total_fields += mdef.fields.len();
        let mut names = Vec::new();
        for (slot, field) in mdef.fields.iter().enumerate() {
            if code.is_field_unhashed(mdef.id, slot) {
                unhashed_fields += 1;
                names.push(field.name.to_string());
            }
        }
        if !names.is_empty() {
            per_machine.push((mdef.name.to_string(), names));
        }
    }

    UnhashedSummary {
        total_fields,
        unhashed_fields,
        per_machine,
    }
}

/// Summarizes the IR-level [`p_ir::UnhashedMask`] across all non-ghost machine fields in `core`.
pub fn summarize_ir_unhashed(core: &CoreProgram) -> UnhashedSummary {
    let mut total_fields = 0usize;
    let mut unhashed_fields = 0usize;
    let mut per_machine = Vec::new();

    for m in &core.machines {
        let mut names = Vec::new();
        for (orig_slot, &vid) in m.fields.iter().enumerate() {
            let var = &core.vars[vid.0 as usize];
            if var.is_ghost {
                continue;
            }
            total_fields += 1;
            if core.unhashed.is_field_unhashed(m.id, orig_slot) {
                unhashed_fields += 1;
                names.push(var.name.to_string());
            }
        }
        if !names.is_empty() {
            per_machine.push((m.name.to_string(), names));
        }
    }

    UnhashedSummary {
        total_fields,
        unhashed_fields,
        per_machine,
    }
}

/// Statically verifies that every field marked `unhashed` in `code` is genuinely never read
/// by any bytecode `Instr::LoadField` instruction across all functions in `code`.
///
/// Guarantees that write-only field slicing in `p_vm::hash` can never merge two semantically
/// distinguishable states.
pub fn verify_unhashed_projection(code: &Code) -> Result<UnhashedSummary, Vec<String>> {
    let mut errors = Vec::new();

    if code.unhashed.len() != code.machines.len() {
        errors.push(format!(
            "unhashed mask machine count mismatch: mask has {} entries, code has {} machines",
            code.unhashed.len(),
            code.machines.len()
        ));
    }

    for mdef in &code.machines {
        if let Some(mask) = code.unhashed.get(mdef.id as usize)
            && mask.len() != mdef.fields.len()
        {
            errors.push(format!(
                "machine '{}' unhashed mask length {} does not match field count {}",
                mdef.name,
                mask.len(),
                mdef.fields.len()
            ));
        }
    }

    for fun in &code.funs {
        let Some(owner_mid) = fun.owner else {
            continue;
        };
        let machine_name = code
            .machines
            .get(owner_mid as usize)
            .map(|m| m.name.as_str())
            .unwrap_or("<unknown>");

        for (pc, instr) in fun.instructions.iter().enumerate() {
            if let Instr::LoadField(_, slot) = *instr {
                let slot_idx = slot as usize;
                if code.is_field_unhashed(owner_mid, slot_idx) {
                    let field_name = code
                        .machines
                        .get(owner_mid as usize)
                        .and_then(|m| m.fields.get(slot_idx))
                        .map(|f| f.name.as_str())
                        .unwrap_or("<unknown>");
                    errors.push(format!(
                        "unsound unhashed field: machine '{machine_name}' field '{field_name}' \
                         (slot {slot_idx}) is marked unhashed but read by LoadField in '{}' at pc {pc}",
                        fun.name
                    ));
                }
            }
        }
    }

    if errors.is_empty() {
        Ok(summarize_unhashed(code))
    } else {
        Err(errors)
    }
}

/// Verifies that `core.unhashed` (from `p-ir`) and `code.unhashed` (projected into `p-vm` bytecode)
/// agree exactly on every non-ghost field of every machine.
pub fn verify_ir_code_unhashed_alignment(
    core: &CoreProgram,
    code: &Code,
) -> Result<(), Vec<String>> {
    let mut errors = Vec::new();

    if core.machines.len() != code.machines.len() {
        errors.push(format!(
            "machine count mismatch between IR ({}) and Code ({})",
            core.machines.len(),
            code.machines.len()
        ));
        return Err(errors);
    }

    for (ir_m, code_m) in core.machines.iter().zip(code.machines.iter()) {
        let mut code_slot = 0usize;
        for (orig_slot, &vid) in ir_m.fields.iter().enumerate() {
            let var = &core.vars[vid.0 as usize];
            if var.is_ghost {
                continue;
            }
            let ir_flag = core.unhashed.is_field_unhashed(ir_m.id, orig_slot);
            let code_flag = code.is_field_unhashed(code_m.id, code_slot);
            if ir_flag != code_flag {
                errors.push(format!(
                    "unhashed projection drift on machine '{}' field '{}': IR={ir_flag}, Code={code_flag}",
                    ir_m.name, var.name
                ));
            }
            code_slot += 1;
        }
        if code_slot != code_m.fields.len() {
            errors.push(format!(
                "non-ghost field count mismatch on machine '{}': IR={code_slot}, Code={}",
                ir_m.name,
                code_m.fields.len()
            ));
        }
    }

    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}
