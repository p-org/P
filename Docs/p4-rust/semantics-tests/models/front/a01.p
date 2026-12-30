machine Main { start state S { entry {
 var a: int; var b: bool; var c: float; var s: seq[int]; var t: (int,(int,int));
 a = 2; s += (0, 5); t = (1,(2,3));
 assert false, format("{0} {1} {2} {3} {4} {5} {6} {7} {8} {9}", -a*3+1, 7/2, -7/2, -7%3, 1 + 2*3 - 4 - 5, (1 < 2 == true), (true || false && false), (!(1 in s)), t.1.0, (10 - 3 - 2));
} } }
test tc [main=Main]: {Main};
