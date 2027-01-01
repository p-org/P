//@ mode: check
//@ flags: --invariants
//@ engines: pex, pex+bfs, pex+iddfs
//@ buffer: queue=invariants-not-checked, perSender=invariants-not-checked, bag=invariants-not-checked
//@ expect-property: invariant sets: not checked: it has too many cases in
//@ expect-property: invariant first: held
// The sets can be listed as long as there are few machines. An exhaustive search that leaves a
// state out has not checked the invariant.
event eMore;
machine N { start state S { } }
machine Main {
  start state S {
    entry { new N(); send this, eMore; }
    on eMore do { var i: int; while (i < 12) { new N(); i = i + 1; } }
  }
}
invariant first: exists (n: N) :: n is S;
invariant sets: forall (s: set[N]) :: s.size() <= 13;
test tc {
  system { Main, N };
  main Main;
}
