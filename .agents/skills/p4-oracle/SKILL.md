---
name: p4-oracle
description: Run legacy .NET P compiler and PLean verification oracles safely without dirtying the repository.
---

# P 4.0 Differential Oracle Runbook

## 1. Legacy `.NET` P Oracle (`$HOME/.dotnet/tools/p`)
- **NEVER** run legacy `.NET` `p compile` without `-o <scratch_dir>` — by default it writes `PGenerated/` directly into `Tst/` or `Tutorial/`.
- **NEVER** run legacy `.NET` `p check` without `--outdir <scratch_dir>` (or `-o <scratch_dir>`) — by default it writes `PCheckerOutput/` directly into the working directory and dirties the repository.
- All 424 `Tst/RegressionTests/` directories contain zero `.pproj` files; invoke the oracle with explicit `-pf` and `-o`:
  ```bash
  "$HOME/.dotnet/tools/p" compile -pf <sorted *.p files> -pn <test_name> -o <scratch_dir>
  "$HOME/.dotnet/tools/p" check <scratch_dir>/CSharp/net8.0/<test_name>.dll --outdir <scratch_dir>/out -s 100
  ```
- The models in `Tutorial/` are written in P 4, which the legacy `p` cannot read. Take the P 3 ones from `master`: `git archive origin/master Tutorial | tar -x -C <scratch_dir>`.
- Read the cached 424-case golden verdict manifest at `crates/p-driver/tests/golden_424.json` for fast (<2s) CI parity tests.

## 2. `PLean` Verification Oracle (`${PLEAN_ROOT:-$HOME/p-org/PLean}`)
- Always prepend bundled solvers first on `PATH`:
  ```bash
  export PLEAN_ROOT="${PLEAN_ROOT:-$HOME/p-org/PLean}"
  export PATH="$PLEAN_ROOT/.lake/build/bin:$PATH"
  ```
- Never run two `lake build` processes concurrently inside `$PLEAN_ROOT`.
- Cap `PVERIFY_JOBS=1` (or `2`) for `lake build` on 2-vCPU hosts; never pass `-Dweak.pverify.jobs=...` to `lake build` (use it only on direct `lake env lean` or in `lakefile.lean` `leanOptions`).
- Always include a `lean-toolchain` (`leanprover/lean4:v4.36.0`) or invoke via `elan run leanprover/lean4:v4.36.0 lake ...`.
- Always finish verification with `lake env leanchecker <Module>`.
