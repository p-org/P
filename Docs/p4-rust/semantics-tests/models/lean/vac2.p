event e: (k: int);
machine Main { var t: int; start state S { entry { assert false; } on e do (x: (k: int)) { } } }
machine Env { start state S { on e do (x: (k: int)) { } } }
init-condition !(exists (m: Main) :: true);
test tc [main=Main]: {Main};
