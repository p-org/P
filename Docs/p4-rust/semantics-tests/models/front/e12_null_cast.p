machine Main { start state S { entry { var x: any; var y: int; y = x as int; assert false, format("y {0}", y); } } }
test tc [main=Main]: {Main};
