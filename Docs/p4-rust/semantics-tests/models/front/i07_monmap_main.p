event e: int;
interface I() receives e;
machine Main { start state S { entry { send this, e, 1; } on e do (x: int) { } } }
spec Sp observes e { start state S { on e do (x: int) { assert false, "spec"; } } }
test tc [main=Main]: assert Sp in {Main -> I};
