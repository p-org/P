event eGo;
machine Main {
  var a: int; var b: int;
  start state S {
    entry {
      a = -7;
      b = a / 2;
      assert b == -4;
      b = a % 2;
      assert b == 1;
      a = 0;
      b = 5 / a;
      assert b == 0;
    }
    on eGo do { }
  }
}
test tc [main=Main]: { Main };
