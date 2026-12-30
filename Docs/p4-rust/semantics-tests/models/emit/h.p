enum Col { RED = 5, GREEN = 1 }
event eV: int; event eC: (id: int, c: Col); param lim: int;
fun isBad(i: int) : bool;
spec F observes eV { start state S { on eV do (i: int) { assert !isBad(i), "bad value"; } } }
spec G observes eC { var last: Col; start state S { on eC do (x: (id: int, c: Col)) { assert x.c == last, "colour changed"; } } }
machine Main { start state S { entry { announce eV, 7; announce eC, (id = 1, c = GREEN); } } }
test tcG [main=Main]: assert G in { Main };
