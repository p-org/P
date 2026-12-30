event chk;
machine Main { var s: set[string]; start state S { entry { var x: string; var i: string; i = "1";
  if ($) { x = "a" + i; s += (x); x = "b" + i; s += (x); } else { x = "b" + i; s += (x); x = "a" + i; s += (x); }
  x = ""; send this, chk; }
  on chk do { assert s[0] == "a1", format("first is {0}", s[0]); } } }
test tc [main=Main]: {Main};
