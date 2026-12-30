machine Main { start state S { entry { var z: seq[int]; var x: int; x = choose(z); assert false, format("{0}", x); } } }
test tc [main=Main]: {Main};
