---
name: p4-workflow
description: Runbook for developing the P 4.0 clean-room Rust rewrite on p4-rust, running differential tests against master, verifying PLean integrations, and maintaining PHASE_STATUS.md.
---
# P 4.0 (`p4-rust`) Development Workflow

Use this skill when implementing milestones on the `p4-rust` branch of `p-org/P`.

## 1. Before Starting Any Milestone
1. Read `Docs/p4-rust/PHASE_STATUS.md` and `Docs/p4-rust/IMPLEMENTATION_PLAN.md`.
2. Verify baseline green state:
   ```bash
   cargo fmt --all -- --check
   cargo clippy --workspace --all-targets -- -D warnings
   cargo test --workspace
   ```

## 2. Consulting Legacy `master` Without Switching Branches
All legacy `.NET`/Java sources and deleted unit tests remain intact on `master` (`05038c89`):
```bash
git show master:Src/PCompiler/CompilerCore/Parser/PLexer.g4
git show master:Src/PCompiler/CompilerCore/Parser/PParser.g4
git show master:Tst/UnitTests/TypeChecker/MultiErrorAcceptanceTest.cs
git show master:Src/PObserve/PObserveRegressionTesting/src/main/java/pobserve/testing/parsers/
```

## 3. Running Differential Verification Against `.NET` P
If the legacy `.NET` `p` binary is installed (e.g. `~/.dotnet/tools/p`):
```bash
p compile --strict-errors   # legacy single-error oracle
p compile                   # legacy multi-error oracle
```

## 4. Running `PLean` Verification (Priority #1 Integration)
Ensure `/home/antigravity/p-org/PLean/.lake/build/bin` (bundled `z3` 4.15.4 and `cvc5` 1.3.4) is first on `PATH`:
```bash
cd /home/antigravity/p-org/PLean
lake build PLean
lake build Tests.Verify.DLockE2E
lake env leanchecker PLean.Semantics.Log
```

## 5. Closing a Milestone
1. Ensure zero warnings (`cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace`).
2. Update `Docs/p4-rust/PHASE_STATUS.md` with completed gates and exact next steps.
3. Commit cleanly on `p4-rust`.
