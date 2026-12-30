event e: int;
interface I() receives e;
machine Main { start state S { entry { assert false, "main runs"; } on e do (x: int) { } } }
test tc [main=Main]: {Main -> I};
