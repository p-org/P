event e: int;
interface I(int) receives e;
machine C { start state S { entry (x: any) { assert false, format("{0}", x); } on e do (x: int) { } } }
machine Main { start state S { entry { new I(4); } } }
test tc [main=Main]: {Main, C -> I};
