event eGo;
machine Main {
  var m: map[int,int];
  start state S { entry { print format("{0}", m[5]); } on eGo do { } }
}
test tc [main=Main]: { Main };
