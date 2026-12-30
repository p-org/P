event eA; fun ext(i: int) : int;
machine Main { start state S { entry { print format("{0}", ext(1)); } } }
test tc [main=Main]: { Main };
