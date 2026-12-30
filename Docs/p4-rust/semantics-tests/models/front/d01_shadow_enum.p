enum E { A, B }
event ev: int;
machine Main { var A: int; start state S { entry { var B: int; var ev: int; A = 7; B = 9; ev = 3; assert false, format("{0} {1} {2}", A, B, ev); } } }
test tc [main=Main]: {Main};
