//@ verify: fail
//@ check: fail
// A handler can be interrupted inside an 'if'.
event e1; event e2; event e3;

machine Sink { start state S { ignore e1, e2, e3; } }
machine A { start state S { entry { var s: machine; s = new Sink();
      if ($) { send s, e1; send s, e2; }
    } ignore e1, e2, e3; } }
machine B { start state S { entry { var s: machine; s = new Sink();
      send s, e3;
    } ignore e1, e2, e3; } }
spec W observes e1, e2, e3 { var open: bool; start state S {
    on e1 do { open = true; } on e2 do { open = false; } on e3 do { assert !open; } } }

machine TestDriver { start state S { entry { new A(); new B(); } ignore e1, e2, e3; } }
test tc {
  system { TestDriver, A, B, Sink };
  main TestDriver;
  check W;
}
