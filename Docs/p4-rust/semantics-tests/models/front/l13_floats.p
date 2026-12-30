machine Main { start state S { entry { var f: float; f = 1.5; assert false, format("{0} {1} {2} {3} {4}", f, 2.0, 1.0/3.0, 5.5 % 2.0, 1000000000000000000000.0); } } }
test tc [main=Main]: {Main};
