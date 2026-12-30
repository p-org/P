event eGo;
machine Main {
  var s: seq[int];
  start state S { entry { s += (9, 1); assert sizeof(s) == 0; } on eGo do { } }
}
test tc [main=Main]: { Main };
