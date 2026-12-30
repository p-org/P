event eDone; event eT;
spec Live observes eDone { start hot state A { on eDone goto Good; } cold state Good { ignore eDone; } }
machine Main { var p: bool; start state S { entry { send this, eT; } on eT do { p = !p; if ($$) { if (p) announce eDone; } send this, eT; } } }
test tc [main=Main]: assert Live in { Main };
