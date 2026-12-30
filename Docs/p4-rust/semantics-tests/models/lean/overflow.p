event eGo;
machine Main {
  var a: int;
  start state S { entry { a = 2147483647; assert a + 1 > a; a = a * a; a = a * a; a = a*a; assert a > 0; } on eGo do { } }
}
test tc [main=Main]: { Main };
