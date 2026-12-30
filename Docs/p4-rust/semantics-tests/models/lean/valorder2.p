event e;
machine Main { var m: map[int,int]; var v: seq[int];
  start state S { entry { m = default(map[int,int]); m[1] = 10; m[2] = 20; v = values(m); assert v[0] == 20; } on e do { } } }
test tc [main=Main]: { Main };
