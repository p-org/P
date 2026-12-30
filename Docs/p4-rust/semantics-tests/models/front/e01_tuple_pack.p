event e: (int, bool);
event f: any;
event g: (int, (int, int));
machine Main { start state S { entry { send this, e, 1, true; } on e do (p: (int, bool)) { send this, f, 1; send this, g, 1, (2, 3); }
 on f do (x: any) { assert x == 1, "any"; } on g do (z: (int, (int, int))) { assert false, format("{0}", z); } } }
test tc [main=Main]: {Main};
