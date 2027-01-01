//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex
//@ buffer: queue=invariants-not-checked, perSender=invariants-not-checked, bag=invariants-not-checked
//@ expect-property: invariant late: not checked: `i` can have too many values
//@ expect-property: invariant early: held
// `i == m.log[9]` would leave one value for `i`, but it is an error, and the part before it is
// false for every number. So the invariant is true, and evaluating the limit first would be wrong.
machine Main { var log: map[int, int]; start state S { entry { log[1] = 1; } } }
invariant late: forall (m: Main, i: int) :: i * i < 0 && i == m.log[9] ==> false;
invariant early: forall (m: Main, i: int) :: i == m.log[1] && i * i < 0 ==> false;
test tc {
  system { Main };
  main Main;
}
