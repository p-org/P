machine Main { start state S { entry { var x: any; var y: seq[int]; var s: seq[any]; s += (0, "str"); x = s; y = x as seq[int]; assert false, format("y {0}", y[0]); } } }
test tc [main=Main]: {Main};
