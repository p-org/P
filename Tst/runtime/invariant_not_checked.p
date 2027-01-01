//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=invariants-not-checked, perSender=invariants-not-checked, bag=invariants-not-checked
//@ expect-property: invariant fine: held
//@ expect-property: invariant no_body: not checked: it uses `rank`, which neither the test nor its driver defines
//@ expect-property: invariant through_a_pure: not checked: it uses `rank`, which neither the test nor its driver defines
//@ expect-property: invariant other_spec: not checked: it reads spec `Other`, which test `tc` does not check
//@ expect-property: invariant no_limit: not checked: `i` can have too many values
//@ expect-property: invariant state_number: not checked: it uses a state as a number
//@ expect-property: invariant ghosts: not checked: it reads the ghost variable
//@ expect-property: invariant only_unsent: not checked: it only speaks of `unsent` messages
//@ expect-note: 7 invariant(s) were not checked, so this is not a pass
// Each property that cannot be evaluated is named with the reason, and the check is then no pass.
event eGo: int;
machine Main {
  var x: int;
  ghost var g: int;
  start state S { entry { send this, eGo, 1; } on eGo do (n: int) { x = n; } }
}
spec Other observes eGo { var seen: int; start state S { on eGo do (n: int) { seen = n; } } }
pure rank(n: int): int;
pure ranked(n: int): bool = rank(n) > 0;
invariant fine: forall (m: Main) :: m.x < 2;
invariant no_body: forall (m: Main) :: rank(m.x) >= 0;
invariant through_a_pure: forall (m: Main) :: ranked(m.x);
invariant other_spec: Other.seen < 2;
invariant no_limit: forall (i: int, m: Main) :: i + 1 > m.x || i < 9;
invariant state_number: forall (m: Main) :: stateOf(m) + 1 > 0;
invariant ghosts: forall (m: Main) :: m.g == 0;
invariant only_unsent: forall (e: eGo) :: unsent e ==> e.payload == 1;
test tc {
  system { Main };
  main Main;
}
