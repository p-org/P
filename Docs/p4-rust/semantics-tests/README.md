# Tests for the execution rules

Material from the review of `../SEMANTICS.md`. It is raw evidence, not yet part of the test suite (fix F48 in the language update plan, not published yet).

- `models/`: small P models, one folder per review area. Several use P 3 syntax that P 4 will drop. Run one with `p check -pf <file> -tc <test>`. `f20.p` is the `e1, e3, e2` example: P 3 finds the bug, today's P 4 reports PASS.
- `reference_interpreter.py`: explores every interleaving of tiny programs written as Python dictionaries. `python3 -I reference_interpreter.py cases` replays the counterexamples to the first draft of the rules; its rule numbers refer to that draft. `fuzz T1-order,T1-faults,T1-assume 200` tests Theorem 1 of `FORMAL_SEMANTICS.md`; `fuzz SETUP,SETUP-verdict,SETUP-assume 200` tests the rule for the setup (2.1a). Claims that start with `X-` use a rule known to be wrong and must fail. Run it with no argument for help.
- `lean/`: the machine and spec rules of `../FORMAL_SEMANTICS.md` in Lean 4, with proofs of Theorems 1 to 3 and 6. Run `lake build` there.
- `scripts/`: the random comparisons. `reference_vs_check.py` compares `p check` with the reference interpreter, for programs with actions, `receive`, `raise`, `goto` and all three buffer kinds. `setup_vs_p.py` does so for programs whose main machine creates the system. `fuzz.py` and `sym.py` compare `p` with a separate explorer (set `P_BIN`). `thm.py`, `thm_sender.py`, `sim.py` and `sim_s.py` test refinement and composition. `red.py`, `ex.py` and `ex2.py` compare one step per handler, the outbox and full interleaving. `verify_vs_check.py`, `verify_formulas.py` and `verify_expressions.py` compare the Lean text of `p export --lean` with `p check` or with known results (they need PLean).

