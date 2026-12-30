machine Main { start state S { entry { var x: any; var y: (a: int, b: int); x = (1, 2); y = x as (a: int, b: int); assert false, format("y {0}", y.b); } } }
test tc [main=Main]: {Main};
