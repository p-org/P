//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=bug(InvariantViolation), perSender=bug(InvariantViolation), bag=bug(InvariantViolation)
//@ expect-message: has no index 0
// What is an error in a handler leaves an invariant without a value (SEMANTICS 10.5).
machine Main { var xs: seq[int]; var n: int; start state S { } }
pure rest(xs: seq[int]): seq[int] = xs;
invariant value: forall (m: Main) :: [rest(m.xs), rest(m.xs)].last()[0] == 0;
test tc { system { Main }; main Main; }
