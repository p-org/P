# P 4.0 (`p4-rust`) Diagnostic Error-Code Registry

Source of truth: [`crates/p-diag/src/codes.rs`](../../crates/p-diag/src/codes.rs).

| Band | Owner Crate | Codes |
|---|---|---|
| `E0001–E0099` | `p-syntax` | `E0001` invalid char, `E0002` unterminated block comment, `E0003` unterminated string, `E0010` generic syntax error, `E0011` missing semicolon, `E0012` unbalanced braces, `E0013` `var` outside a block, `E0090` deprecated P 2.0 syntax (`refines`, `float(b, e)`). |
| `P0001–P0099` | `p-project` | `P0001` invalid `.pproj` XML, `P0002` missing path, `P0003` `<IncludeProject>` cycle, `P0004` unsupported `.cs`/`.java` foreign file. |
| `E0100–E0149` | `p-sema` | `E0101` duplicate declaration, `E0102` undefined variable, `E0103` undefined event, `E0104` undefined type, `E0105` undefined function, `E0106` undefined state, `E0107` undefined machine, `E0108` undefined interface, `E0109` undefined module, `E0110` cyclic `typedef`, `E0111` duplicate enum value. |
| `E0200–E0299` | `p-sema` | `E0201` type mismatch, `E0202` arity mismatch, `E0203` invalid cast, `E0204` invalid index, `E0205` invalid field, `E0206` invalid l-value, `E0207` invalid return, `E0208` `break`/`continue` outside loop, `E0209` invalid format string, `E0210` `foreach` iterator error, `E0211` invalid collection op, `E0212` invalid `choose`, `E0213` named arguments out of order, `E0214` value of a field that is not a constant, `E0215` the same key twice in a map literal, `E0220` static `null` target. |
| `E0300–E0399` | `p-sema` | `E0302` missing `start` state, `E0303` multiple `start` states, `E0304` duplicate handler, `E0305` invalid handler signature, `E0306` invalid state temperature (`hot`/`cold` outside `spec`/`scenario`), `E0310` `spec`/`scenario` purity violation, `E0311` function capability violation, `E0313` a `send` or `announce` outside the machine's `sends` list, or a `send` outside the target's `receives` list, `E0314` the `when` condition of an action does more than read the machine's own fields. |
| `E0400–E0449` | `p-sema` | `E0401` module algebra error, `E0402` duplicate interface binding, `E0403` hidden event conflict, `E0404` rename error, `E0405` unbound interface, `E0406` invalid `main` machine, `E0410` `param` error, `E0411` `twise` error, `E0412` wrong argument in a `test` block (for its driver or a spec). |
| `E0450–E0499` | `p-sema` | `E0451` verification expression type error, `E0452` `ghost` isolation violation, `E0453` `pure` function error, `E0454` `Proof` block error. |
| `E0500–E0599` | `p-ir` | `E0501` Core IR lowering error, `E0502` uninlineable recursion in verifiable subset. |
| `W0100–W0299` / `L0100–L0299` | `p-lint` | `W0101` order-dependent `foreach` in verifiable subset, `W0102` entry code that can lead back to its own state without taking a message, `L0101` dead state, `L0102` trivially cold `scenario` start state, `L0103` unreachable handler, `L0104` uninitialized machine ref. |
| `V0100–V0199` | `p-plean-emit` / `p-backend-plean` | `V0101` unsupported construct in `PLean` subset, `V0102` Lean/Lake toolchain error, `V0103` `#pverify` failure. |
| `R0100–R0199` | `p-rust-emit` | `R0101` construct that generated Rust cannot run (`$`, `choose`, `receive`, foreign functions, functions without a body, proof-only expressions, `assume` in a spec), `R0102` unknown machine in `--machine`. |
