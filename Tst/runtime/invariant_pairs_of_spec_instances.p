//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=bug(InvariantViolation), perSender=bug(InvariantViolation), bag=bug(InvariantViolation)
//@ expect-message: Invariant 'apart' is false for A(1).n = 2, B(3).n = 2
// Each of A(1), A(2) goes together with each of B(3), B(2).
event eGo;
spec A(n: int) observes eGo { start state S { ignore eGo; } }
spec B(n: int) observes eGo { start state S { ignore eGo; } }
machine Main { start state S { entry { announce eGo; } } }

pure differ(a: int, b: int): bool = a != b && A.n != B.n;
invariant apart: differ(A.n, B.n);

test tc {
  system { Main };
  main Main;
  check A(1), A(2), B(3), B(2);
}
