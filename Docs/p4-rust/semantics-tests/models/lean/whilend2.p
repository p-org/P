event e;
machine Main { var i: int;
  start state S { entry {
     i = 0;
     while (i < 3 && $) invariant ok: i <= 3; decreasing 3 - i; { i = i + 1; }
     assert i == 0 || i == 3;
  } on e do { } } }
test tc [main=Main]: { Main };
