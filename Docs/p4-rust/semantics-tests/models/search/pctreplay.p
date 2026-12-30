event eT: int; 
machine C { var l: seq[int]; start state S { on eT do (x: int) { l += (sizeof(l), x); if (sizeof(l) == 6) { assert l != default(seq[int]); assert !(l[0]==2 && l[1]==1 && l[2]==3 && l[3]==2 && l[4]==1 && l[5]==3), "213213"; } } } }
machine A { start state S { entry (p: (c: machine, i: int)) { if ($) {} send p.c, eT, p.i; if ($) {} send p.c, eT, p.i; } } }
machine Main { start state S { entry { var c: machine; c = new C(); new A((c=c, i=1)); new A((c=c, i=2)); new A((c=c, i=3)); } } }
test tc [main=Main]: { Main, A, C };
