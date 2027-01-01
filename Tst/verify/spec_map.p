//@ verify: pass
//@ check: pass
// Lookups and updates of a spec's map.
event e1: int;

machine Main { start state S { entry { announce e1, 3; goto S; } } }
spec W observes e1 { var m: map[int, int]; start state S { on e1 do (k: int) {
    if (k in m) { assert m[k] == k; } else { m[k] = k; } } } }
invariant same: forall (k: int) :: k in W.m ==> W.m[k] == k;

test tc {
  system { Main };
  main Main;
  check W;
}
