//@ verify: fail
//@ check: fail
// A created machine can send before its creator does.
event e1; event e2;

machine Child { start state S { entry { announce e1; } } }
machine Main { start state S { entry { new Child(); announce e2; } } }
spec W observes e1, e2 { var seen: bool; start state S {
    on e2 do { seen = true; } on e1 do { assert seen; } } }

test tc {
  system { Main, Child };
  main Main;
  check W;
}
