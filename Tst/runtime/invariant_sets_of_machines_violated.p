//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=bug(InvariantViolation), perSender=bug(InvariantViolation), bag=bug(InvariantViolation)
//@ expect-message: Invariant 'quorums_meet' is false for a = {
// With four machines, two halves do not meet.
machine N { start state S { } }
machine Main {
  start state S { entry { new N(); new N(); new N(); new N(); } }
}
invariant quorums_meet:
  forall (a: set[N], b: set[N]) ::
    2 * sizeof(a) >= 4 && 2 * sizeof(b) >= 4 ==> exists (n: N) :: n in a && n in b;
test tc [main=Main]: { Main, N };
