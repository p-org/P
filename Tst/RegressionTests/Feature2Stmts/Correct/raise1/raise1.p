/********************
 * This example tests raise with payload on state machine
 * ******************/

 event E1: int;

 machine Main [buffer = queue] {
  start state Init {
    entry {
      raise E1, 1000;
      assert false;
    }
    on E1 do (payload: int) { 
      assert (payload == 1000), f"Expected payload to be 1000, actual payload is {payload}";
    }
  }
}