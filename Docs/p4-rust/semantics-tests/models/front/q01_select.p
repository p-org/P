param n: int;
machine Main { start state S { entry { assert n != 2, format("n {0}", n); } } }
test param (n in [1, 2]) tc [main=Main]: {Main};
test tc_n_1 [main=Main]: {Main};
