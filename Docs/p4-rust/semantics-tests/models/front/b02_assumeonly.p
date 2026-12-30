param n : int;
machine Main { start state S { entry { assert n > 0, format("n is {0}", n); } } }
test param (n in [0, 1, 2]) assume (n > 0) tc [main=Main]: {Main};
test assume (false) tcB [main=Main]: {Main};
