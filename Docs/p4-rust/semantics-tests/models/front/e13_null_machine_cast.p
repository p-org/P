machine Main { start state S { entry { var x: any; var y: machine; y = x as machine; assert false, format("y {0}", y == null); } } }
test tc [main=Main]: {Main};
