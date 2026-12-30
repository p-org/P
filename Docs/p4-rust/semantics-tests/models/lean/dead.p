event e;
machine Main { var i: int; var n: int;
  start state S { entry {
     i = 0; n = 0;
     while ($ && i < 1) { i = i + 1; n = 2; }
     assert i == 0 || n == 2;
  } on e do { } } }
test tc [main=Main]: { Main };
