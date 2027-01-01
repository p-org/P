//@ verify: pass
//@ check: pass
// A handler with one send.
event e1; event e2; event e3;

machine Sink { start state S { ignore e1, e2, e3; } }
machine A { start state S { entry { var s: machine; s = new Sink();
      send s, e1;
    } ignore e1, e2, e3; } }
machine B { start state S { entry { var s: machine; s = new Sink();
      send s, e3;
    } ignore e1, e2, e3; } }
spec W observes e1, e3 { var n: int; start state S {
    on e1 do { n = n + 1; } on e3 do { n = n + 2; assert n >= 2; } } }
invariant count: W.n >= 0;

machine TestDriver { start state S { entry { new A(); new B(); } ignore e1, e2, e3; } }
test tc {
  system { TestDriver, A, B, Sink };
  main TestDriver;
  check W;
}
