//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=bug(InvariantViolation), perSender=bug(InvariantViolation), bag=bug(InvariantViolation)
//@ expect-message: a map literal has the key 0 twice
// What is an error in a handler leaves an invariant without a value (SEMANTICS 10.5).
machine Main { var xs: seq[int]; var n: int; start state S { } }
pure rest(xs: seq[int]): seq[int] = xs;
invariant value: forall (m: Main) :: {m.n: 1, 0: 2}.size() == 2;
test tc { system { Main }; main Main; }
