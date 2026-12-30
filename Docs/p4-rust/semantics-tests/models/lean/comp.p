event e: int;
machine Main { var t: int; start state S { entry { t = 1; assert t == 2; } on e do (x: int) { } } }
test tc [main=Main]: {Main};
