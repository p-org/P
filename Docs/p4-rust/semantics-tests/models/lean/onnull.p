event eGo;
machine Main {
  var a: int;
  start state S { on null do { assert false; } on eGo do { } }
}
test tc [main=Main]: { Main };
