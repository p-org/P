event eV: machine; event eDone: machine;
spec Sp observes eDone { var l: seq[machine]; start state S { on eDone do (m: machine) { l += (sizeof(l), m); if (sizeof(l) == 3) { assert !(l[0]==l[2] && l[0]!=l[1]), "aba"; } } } }
machine W { start state S { on eV do (m: machine) { announce eDone, this; } } }
machine Main { start state S { entry { var s: set[machine]; var i: int; var t: machine; while (i < 3) { s += (new W()); i = i + 1; } i = 0; while (i < 3) { t = choose(s); send t, eV, this; i = i + 1; } } } }
test tc [main=Main]: assert Sp in { Main, W };
