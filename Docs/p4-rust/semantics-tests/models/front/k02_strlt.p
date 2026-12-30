machine Main { start state S { entry { var x: string; var y: string; var i: string; i = "1"; x = "b" + i; y = "a" + i; assert false, format("{0} {1} {2} {3}", y < x, "B" < "a", "Z" < "a", "a" < "ab"); } } }
test tc [main=Main]: {Main};
