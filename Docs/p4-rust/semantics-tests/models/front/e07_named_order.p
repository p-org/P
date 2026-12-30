machine Main { var t: (a: int, b: int); start state S { entry { t = (b = 1, a = 2); } } }
test tc [main=Main]: {Main};
