//! Central error-code registry for P 4.0 (`p4-rust`).
//!
//! Disjoint code bands prevent collisions across crates and let downstream tools
//! (e.g., `PeasyAI`) classify diagnostics by stable code without regex scraping.

// ---- E0001–E0099: p-syntax (Lexer & Parser) ----
pub const E_INVALID_CHAR: &str = "E0001";
pub const E_UNTERMINATED_COMMENT: &str = "E0002";
pub const E_UNTERMINATED_STRING: &str = "E0003";
pub const E_STRING_VALUE: &str = "E0004";
pub const E_SYNTAX: &str = "E0010";
pub const E_MISSING_SEMICOLON: &str = "E0011";
pub const E_UNBALANCED_BRACES: &str = "E0012";
pub const E_VAR_DECL_PLACE: &str = "E0013";
pub const E_DEPRECATED_SYNTAX: &str = "E0090";

// ---- P0001–P0099: p-project (Project manifest & file discovery) ----
pub const P_INVALID_XML: &str = "P0001";
pub const P_MISSING_PATH: &str = "P0002";
pub const P_INCLUDE_CYCLE: &str = "P0003";
pub const P_UNSUPPORTED_FOREIGN: &str = "P0004";
/// A `p.toml` that is not TOML, or has an unknown key or a wrong value.
pub const P_INVALID_TOML: &str = "P0005";
/// A `.p` file next to `p.toml`, outside of the folders of the project.
pub const P_FILE_OUTSIDE: &str = "P0006";
/// A project cannot use another one that it lists.
pub const P_DEPENDENCY: &str = "P0007";

// ---- E0100–E0149: p-sema (Name resolution & declarations) ----
pub const E_DUP_DECL: &str = "E0101";
pub const E_UNDEF_VAR: &str = "E0102";
pub const E_UNDEF_EVENT: &str = "E0103";
pub const E_UNDEF_TYPE: &str = "E0104";
pub const E_UNDEF_FUN: &str = "E0105";
pub const E_UNDEF_STATE: &str = "E0106";
pub const E_UNDEF_MACHINE: &str = "E0107";
pub const E_UNDEF_INTERFACE: &str = "E0108";
pub const E_UNDEF_MODULE: &str = "E0109";
pub const E_CYCLIC_TYPEDEF: &str = "E0110";
pub const E_DUP_ENUM_VALUE: &str = "E0111";
/// Code outside of `test/` uses something that is declared there.
pub const E_NAME_IN_TEST: &str = "E0112";

// ---- E0200–E0299: p-sema (Types, expressions & statements) ----
pub const E_TYPE_MISMATCH: &str = "E0201";
pub const E_ARITY_MISMATCH: &str = "E0202";
pub const E_INVALID_CAST: &str = "E0203";
pub const E_INVALID_INDEX: &str = "E0204";
pub const E_INVALID_FIELD: &str = "E0205";
pub const E_INVALID_LVALUE: &str = "E0206";
pub const E_INVALID_RETURN: &str = "E0207";
pub const E_INVALID_LOOP_CTRL: &str = "E0208";
pub const E_INVALID_FORMAT: &str = "E0209";
pub const E_FOREACH_ITERATOR: &str = "E0210";
pub const E_INVALID_COLLECTION_OP: &str = "E0211";
pub const E_INVALID_CHOOSE: &str = "E0212";
pub const E_ARGUMENT_ORDER: &str = "E0213";
pub const E_FIELD_VALUE: &str = "E0214";
pub const E_DUP_KEY: &str = "E0215";
pub const E_SWITCH: &str = "E0216";
pub const E_NULL_TARGET: &str = "E0220";

// ---- E0300–E0399: p-sema (Machines, specs, scenarios & capabilities) ----
pub const E_MISSING_START_STATE: &str = "E0302";
pub const E_MULTIPLE_START_STATES: &str = "E0303";
pub const E_DUP_HANDLER: &str = "E0304";
pub const E_INVALID_HANDLER_SIG: &str = "E0305";
pub const E_INVALID_TEMPERATURE: &str = "E0306";
pub const E_SPEC_PURITY: &str = "E0310";
pub const E_FUN_CAPABILITY: &str = "E0311";
pub const E_UNDECLARED_SEND: &str = "E0313";
pub const E_ACTION_CONDITION: &str = "E0314";
pub const E_QUERY_EFFECT: &str = "E0315";
pub const E_NEVER_TAKEN: &str = "E0316";

// ---- E0400–E0449: p-sema (Module algebra, param & twise) ----
pub const E_MODULE_ERROR: &str = "E0401";
pub const E_DUP_BINDING: &str = "E0402";
pub const E_HIDDEN_EVENT_CONFLICT: &str = "E0403";
pub const E_RENAME_ERROR: &str = "E0404";
pub const E_UNBOUND_INTERFACE: &str = "E0405";
pub const E_INVALID_MAIN: &str = "E0406";
pub const E_PARAM_ERROR: &str = "E0410";
pub const E_TWISE_ERROR: &str = "E0411";
pub const E_TEST_ARGUMENT: &str = "E0412";
pub const E_DEFINITION: &str = "E0413";
pub const E_MISSING_DEFINITION: &str = "E0414";
pub const E_EXPECTATION: &str = "E0415";

// ---- E0450–E0499: p-sema (Verification & ghost isolation) ----
pub const E_VERIF_TYPE: &str = "E0451";
pub const E_GHOST_ISOLATION: &str = "E0452";
pub const E_PURE_ERROR: &str = "E0453";
pub const E_PROOF_ERROR: &str = "E0454";
pub const E_STATE_IN_AXIOM: &str = "E0455";

// ---- E0500–E0599: p-ir (Core IR lowering) ----
pub const E_IR_LOWERING: &str = "E0501";
pub const E_IR_RECURSION: &str = "E0502";

// ---- W0100–W0299 / L0100–L0299: p-lint (Warnings & blocking lints) ----
pub const W_FOREACH_ORDER_DEP: &str = "W0101";
pub const W_ENTRY_LOOP: &str = "W0102";
pub const L_DEAD_STATE: &str = "L0101";
pub const L_COLD_SCENARIO_START: &str = "L0102";
pub const L_UNREACHABLE_HANDLER: &str = "L0103";
pub const L_UNINIT_REF: &str = "L0104";

// ---- V0100–V0199: p-plean-emit / p-backend-plean ----
pub const V_UNSUPPORTED_PLEAN: &str = "V0101";
pub const V_TOOLCHAIN_ERROR: &str = "V0102";
pub const V_VERIFY_FAILED: &str = "V0103";
pub const V_NARROWER_SPEC: &str = "V0104";

// ---- R0100–R0199: p-rust-emit ----
pub const R_UNSUPPORTED_RUST: &str = "R0101";
pub const R_UNKNOWN_MACHINE: &str = "R0102";
