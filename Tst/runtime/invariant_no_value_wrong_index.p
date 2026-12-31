//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=bug(InvariantViolation), perSender=bug(InvariantViolation), bag=bug(InvariantViolation)
//@ expect-message: `m.xs` has no index 2
// What is an error in a handler leaves an invariant without a value (SEMANTICS 10.5).
machine Main { var xs: seq[int] = [4, 5]; var n: int = 2; start state S { } }
invariant value: forall (m: Main) :: m.xs[m.n - 1] == 5 && m.xs[m.n] == 0;
test tc { system { Main }; main Main; }
