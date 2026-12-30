param n : int;
machine Main { start state S { entry { assert n > 0, format("n is {0}", n); } } }
test param (n in [1, 2]) assume (n > 5) tc [main=Main]: {Main};
