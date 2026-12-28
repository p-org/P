---
name: p4-oracle
description: Run legacy .NET P compiler and PLean verification oracles safely without dirtying the repository.
---

# P 4.0 Differential Oracle Runbook

## 1. Legacy `.NET` P Oracle (`/home/antigravity/.dotnet/tools/p`)
- **NEVER** run `.NET` `p compile` without `-o <scratch_dir>` — by default it writes `PGenerated/` directly into `Tst/` or `Tutorial/`.
- All 424 `Tst/RegressionTests/` directories contain zero `.pproj` files; invoke the oracle with explicit `-pf` and `-o`:
  ```bash
  /home/antigravity/.dotnet/tools/p compile -pf <sorted *.p files> -pn <test_name> -o <scratch_dir>
  ```
- Read the cached 424-case golden verdict manifest at `crates/p-driver/tests/golden_424.json` for fast (<2s) CI parity tests.

## 2. `PLean` Verification Oracle (`/home/antigravity/p-org/PLean`)
- Always prepend bundled solvers first on `PATH`:
  ```bash
  PATH="/home/antigravity/p-org/PLean/.lake/build/bin:$PATH"
  ```
- Never run two `lake build` processes concurrently inside `/home/antigravity/p-org/PLean`.
- Cap `PVERIFY_JOBS=1` (or `2`) for `lake build` on 2-vCPU hosts; never pass `-Dweak.pverify.jobs=...` to `lake build` (use it only on direct `lake env lean` or in `lakefile.lean` `leanOptions`).
- Always include a `lean-toolchain` (`leanprover/lean4:v4.36.0`) or invoke via `elan run leanprover/lean4:v4.36.0 lake ...`.
- Always finish verification with `lake env leanchecker <Module>`.
