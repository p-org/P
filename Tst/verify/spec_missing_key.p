//@ verify: fail
//@ check: fail
// A lookup in a spec can fail.
event e1: int;

machine Main { start state S { entry { announce e1, 3; } } }
spec W observes e1 { var m: map[int, int]; start state S { on e1 do (k: int) { m[k] = m[k] + 1; } } }

test tc {
  system { Main };
  main Main;
  check W;
}
