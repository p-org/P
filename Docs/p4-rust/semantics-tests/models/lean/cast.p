event eGo;
machine Other { start state S { on eGo do { } } }
machine Main {
  var m: machine; var n: Other;
  start state S { entry { m = this; n = m as Other; } on eGo do { } }
}
test tc [main=Main]: { Main, Other };
