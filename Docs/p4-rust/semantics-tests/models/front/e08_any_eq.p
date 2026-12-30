machine Main { start state S { entry { var x: any; var y: any; var m: machine; var n: Main; var s: seq[any]; x = 1; y = 1.0; m = this; n = this;
 s += (0, 1); s += (1, "a"); s += (2, null);
 assert false, format("{0} {1} {2} {3} {4} {5}", x == y, x == 1, m == n, 1 in s, "a" in s, s[2] == null); } } }
test tc [main=Main]: {Main};
