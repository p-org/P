//@ verify: fail
//@ check: fail
// The receiver of an unobserved send answers before the sender's next send.
event eGo; event e1; event e2;

machine Child { start state S { on eGo do { announce e1; } } }
machine Main { start state S { entry { var c: machine; c = new Child(); announce e1; send c, eGo; announce e2; } } }
spec W observes e1, e2 { var n: int; start state S {
    on e1 do { n = n + 1; } on e2 do { assert n == 1; } } }

test tc {
  system { Main, Child };
  main Main;
  check W;
}
