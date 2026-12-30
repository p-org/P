machine Main { start state S { entry { var x: any; var y: any; var z: any; x = (1, 2); y = (a = 1, b = 2); z = (c = 1, d = 2); assert false, format("{0} {1} {2}", x == y, y == z, x as (int, int) == y); } } }
test tc [main=Main]: {Main};
