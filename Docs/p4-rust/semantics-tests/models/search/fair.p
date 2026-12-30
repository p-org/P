event eDone; event ePhA; event ePhB; event eT;
spec Live observes eDone, ePhA, ePhB {
  start hot state A { on eDone goto Good; on ePhB goto B; ignore ePhA; }
  hot state B { on ePhA goto A; ignore eDone, ePhB; }
  cold state Good { ignore eDone, ePhA, ePhB; }
}
machine X { start state S { entry { while (true) { if ($$) announce eDone; } } } }
machine Main { var p: bool; start state S { entry { new X(); send this, eT; } on eT do { p = !p; if (p) announce ePhB; else announce ePhA; send this, eT; } } }
test tc [main=Main]: assert Live in { Main, X };
