//@ verify: pass
//@ check: pass
// The entry code of a spec's start state runs first.
event e1; event e2; event e3;

machine Sink { start state S { ignore e1, e2, e3; } }
machine A { start state S { entry { var s: machine; s = new Sink();
      send s, e1;
    } ignore e1, e2, e3; } }
machine B { start state S { entry { var s: machine; s = new Sink();
      send s, e1;
    } ignore e1, e2, e3; } }
spec W observes e1 { var n: int; start state S { entry { n = 5; } on e1 do { n = n + 1; assert n > 5; } } }
invariant big: W.n >= 5;

machine TestDriver { start state S { entry { new A(); new B(); } ignore e1, e2, e3; } }
test tc {
  system { TestDriver, A, B, Sink };
  main TestDriver;
  check W;
}
