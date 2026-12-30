enum E { A, B } enum F { C, D }
machine Main { start state S { entry { var x: any; var y: any; var z: any; x = A; y = C; z = 0; assert false, format("y {0} {1} {2}", x == y, x == z, (x as E) == A); } } }
test tc [main=Main]: {Main};
