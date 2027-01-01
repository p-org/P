//@ verify: pass
//@ check: pass
// A spec's states, 'goto' and entry code.
event e1; event e2; event e3;

machine Sink { start state S { ignore e1, e2, e3; } }
machine A { start state S { entry { var s: machine; s = new Sink();
      send s, e1;
    } ignore e1, e2, e3; } }
machine B { start state S { entry { var s: machine; s = new Sink();
      send s, e1;
    } ignore e1, e2, e3; } }
spec W observes e1 { var n: int;
  start state Even { on e1 do { goto Odd, 1; } }
  state Odd { entry (k: int) { n = n + k; } on e1 goto Even with { n = n + 1; } } }
invariant count: W.n >= 0;
invariant start_even: W.n == 0 ==> W is Even;

machine TestDriver { start state S { entry { new A(); new B(); } ignore e1, e2, e3; } }
test tc {
  system { TestDriver, A, B, Sink };
  main TestDriver;
  check W;
}
