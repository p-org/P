/********************
 * This example tests raise with payload on monitor
 * ******************/

 event E1;

 machine Main [buffer = queue] {
  start state Init {
    entry {
      send this, E1;
    }
    on E1 do {
    }
  }
}
 spec M observes E1 {
  start state Init {
    on E1 do {
      testFunc();
      assert false;
    }
  }
  state S {
    entry (payload: int) {
      assert (payload == 1000), f"Expected payload to be 1000, actual payload is {payload}";
    }
  }
  fun testFunc() {
    goto S, 1000;
  }
}

test DefaultImpl {
  system { Main };
  main Main;
  check M;
}