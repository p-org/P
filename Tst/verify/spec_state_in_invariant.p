//@ verify: fail
//@ check: skip
// An invariant reads the variables of the running spec.
event e1; event e2; event e3;

machine Sink { start state S { ignore e1, e2, e3; } }
machine A { start state S { entry { var s: machine; s = new Sink();
      send s, e1;
    } ignore e1, e2, e3; } }
machine B { start state S { entry { var s: machine; s = new Sink();
      send s, e1;
    } ignore e1, e2, e3; } }
spec W observes e1 { var n: int; start state S { on e1 do { n = n + 1; } } }
invariant never: W.n == 0;

machine TestDriver { start state S { entry { new A(); new B(); } ignore e1, e2, e3; } }
test tc {
  system { TestDriver, A, B, Sink };
  main TestDriver;
  check W;
}
