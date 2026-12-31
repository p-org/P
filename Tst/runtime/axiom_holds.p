//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=pass, perSender=pass, bag=pass
//@ expect-property: axiom majority: held, evaluated
//@ expect-property: axiom 2: held, evaluated
//@ expect-property: invariant leader: held
// An axiom about pure functions with a body is evaluated for the machines of this test.
machine N { start state S {} }
machine Main {
  start state S { entry { new N(); new N(); new N(); } }
}
pure isQuorum(s: set[N], all: set[N]): bool =
  2 * sizeof(s) > sizeof(all) && (forall (n: N) :: n in s ==> n in all);
axiom majority: forall (a: set[N], b: set[N], all: set[N]) ::
  isQuorum(a, all) && isQuorum(b, all) ==> (exists (n: N) :: n in a && n in b);
axiom 1 + 1 == 2;
invariant leader: forall (n: N) :: n is S;
test tc [main=Main]: { Main, N };
