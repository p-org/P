param n : int; param k : int;
machine Main { start state S { entry { assert k > 0, format("k is {0}", k); } } }
test param (n in [1, 2]) tc [main=Main]: {Main};
