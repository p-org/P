event eGo;
machine Main {
  var s: seq[int]; var i: int;
  start state S { entry { i = -3; s += (i, 1); i = 0; assert s[i] == 1; } on eGo do { } }
}
test tc [main=Main]: { Main };
