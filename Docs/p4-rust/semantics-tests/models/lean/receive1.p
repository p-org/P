event eGo: int; event eAck;
machine Main {
  var a: int;
  start state S { entry { 
     send this, eGo, 3;
     receive { case eGo: (x: int) { a = x; } }
     send this, eAck;
     receive { case eAck: { a = a + 1; } }
     assert a > -100;
  } }
}
test tc [main=Main]: { Main };
