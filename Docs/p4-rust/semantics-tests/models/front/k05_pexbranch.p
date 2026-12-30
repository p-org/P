event chk;
machine Main { var s: seq[string]; start state S { entry { var x: string; var y: string; var i: string; i = "1";
  if ($) { x = "a" + i; y = "b" + i; } else { y = "b" + i; x = "a" + i; }
  s += (0, x); s += (1, y); if (x > y) { s += (0, "z"); } x = ""; send this, chk; }
  on chk do { var t: set[string]; t += (s[0]); t += (s[1]); assert t[0] > t[1], format("first is {0}", t[0]); } } }
test tc [main=Main]: {Main};
