event eGo;
machine Main {
  var a: int;
  start state S { entry { send this, halt; } on eGo do { } }
}
test tc [main=Main]: { Main };
