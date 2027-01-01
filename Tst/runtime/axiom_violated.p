//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=bug(AxiomViolation), perSender=bug(AxiomViolation), bag=bug(AxiomViolation)
//@ expect-message: b = {N(2)}, all = {N(1), N(2)}. This test sets up a system that `p verify` does not cover, because the proof assumes this fact
//@ expect-property: axiom majority: VIOLATED, evaluated once
// Half of the machines are not a quorum: the other half shares no machine with them.
machine N { start state S {} }
machine Main {
  start state S { entry { new N(); new N(); } }
}
pure isQuorum(s: set[N], all: set[N]): bool =
  2 * s.size() >= all.size() && (forall (n: N) :: n in s ==> n in all);
axiom majority: forall (a: set[N], b: set[N], all: set[N]) ::
  all.size() > 0 && isQuorum(a, all) && isQuorum(b, all) ==> (exists (n: N) :: n in a && n in b);
test tc {
  system { Main, N };
  main Main;
}
