//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex
//@ buffer: queue=invariants-not-checked, perSender=invariants-not-checked, bag=invariants-not-checked
//@ expect-property: invariant first: held
//@ expect-property: invariant sets: not checked:
// Thirteen machines have 8192 sets. The invariant could be checked in a smaller test.
machine N { start state S { } }
machine Main {
  start state S { entry { var i: int; while (i < 13) { new N(); i = i + 1; } } }
}
invariant first: exists (n: N) :: n is S;
invariant sets: forall (s: set[N]) :: s.size() <= 13;
test tc {
  system { Main, N };
  main Main;
}
