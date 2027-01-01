//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=bug(InvariantViolation), perSender=bug(InvariantViolation), bag=bug(InvariantViolation)
//@ expect-message: Invariant 'all_reachable' is false for a = N(
//@ expect-property: invariant steps_down: held
// A ring of three machines. A pure function may call itself.
event eNext: N;
machine N {
  var next: N;
  start state S { entry { next = this; } on eNext do (n: N) { next = n; } }
}
machine Main {
  start state S {
    entry {
      var a: N; var b: N; var c: N;
      a = new N(); b = new N(); c = new N();
      send a, eNext, b; send b, eNext, c; send c, eNext, a;
    }
  }
}
pure reaches(a: N, b: N, steps: int): bool = a == b || (steps > 0 && reaches(a.next, b, steps - 1));
invariant steps_down: forall (a: N, k: int) :: 0 <= k && k < 9 && reaches(a, a.next, k) ==> reaches(a, a.next, k + 1);
invariant all_reachable:
  (forall (a: N) :: a.next != a) ==> forall (a: N, b: N) :: reaches(a, b, 1);
test tc {
  system { Main, N };
  main Main;
}
