enum E { A, B } enum F { C, D }
machine Main { start state S { entry { var x: any; x = D; assert false, format("y {0}", x as E); } } }
test tc [main=Main]: {Main};
