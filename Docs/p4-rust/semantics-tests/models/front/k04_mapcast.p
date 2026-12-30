machine Main { start state S { entry { var m: map[any, int]; var s: set[any]; m[1] = 1; m[1.0] = 2; m["1"] = 3; m[true] = 4; m[null] = 5; m[(1,2)] = 6; m[(a=1,b=2)] = 7; assert false, format("{0} {1}", sizeof(m), m[(1,2)]); } } }
test tc [main=Main]: {Main};
