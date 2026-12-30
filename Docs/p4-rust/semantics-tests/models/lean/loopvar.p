event eGo;
machine Main {
  var s: set[int]; var y: int;
  start state S { entry { var x: int; s += (7); foreach (x in s) { y = y; } assert x == 0; } on eGo do { } }
}
test tc [main=Main]: { Main };
