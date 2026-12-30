event eGo;
machine Main {
  var m: map[int,int]; var v: seq[int];
  start state S { entry { m[1] = 10; m[2] = 20; v = values(m); assert v[0] == 20; } on eGo do { } }
}
test tc [main=Main]: { Main };
