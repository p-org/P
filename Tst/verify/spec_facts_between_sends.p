//@ verify: pass
//@ check: pass
// What a handler checked before a send still holds after it.
event e1; event e2; event e3;

machine Sink { start state S { ignore e1, e2, e3; } }
machine A { var n: int; start state S { entry { var s: machine; s = new Sink();
      n = n + 1; if (n > 0) { send s, e1; send s, e2; assert n > 0; }
    } ignore e1, e2, e3; } }
machine B { start state S { entry { var s: machine; s = new Sink();
      send s, e3;
    } ignore e1, e2, e3; } }
spec W observes e1, e2, e3 { var c: int; start state S {
    on e1 do { c = c + 1; } on e2 do { c = c + 1; } on e3 do { assert c >= 0; } } }
invariant count: W.c >= 0;

machine TestDriver { start state S { entry { new A(); new B(); } ignore e1, e2, e3; } }
test tc {
  system { TestDriver, A, B, Sink };
  main TestDriver;
  check W;
}
