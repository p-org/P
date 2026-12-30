machine Main { start state S { entry { var z: int; z = 2147483647; z = z + 1; assert z > 0, "wrap32"; z = z * z * 2; assert false, format("{0}", z); } } }
test tc [main=Main]: {Main};
