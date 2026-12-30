event eGo;
machine Main {
  var a: string; var b: string;
  start state S { entry { a = format("{0}", 1); b = format("{0}", 2); assert a == b; } on eGo do { } }
}
test tc [main=Main]: { Main };
