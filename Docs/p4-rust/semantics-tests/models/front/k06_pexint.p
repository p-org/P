event chk;
machine Main { var n: int; start state S { entry { if ($) { n = 1; } else { n = 2; } send this, chk; }
  on chk do { assert n == 1; } } }
test tc [main=Main]: {Main};
test tc1 [main=Main]: {Main};
