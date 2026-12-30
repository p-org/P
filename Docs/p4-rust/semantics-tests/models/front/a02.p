machine Main { start state S { entry {
 var a: int; var x: float;
 x = 1 + 2 to float;
 a = 2 * 7 to int;
 assert false, format("{0} {1} {2} {3} {4}", x, a, 3.7 to int, -3.7 to int, (0.0-3.7) to int);
} } }
test tc [main=Main]: {Main};
