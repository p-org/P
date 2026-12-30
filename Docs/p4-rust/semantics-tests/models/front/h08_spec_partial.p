event e: int;
machine B { start state S { on e do (x: int) { if (x < 3) { send this, e, x+1; } } } }
machine Main { start state S { entry { var b: machine; b = new B(); send b, e, 0; } } }
module MB = assert Sp in {B};
spec Sp observes e { var c: seq[int]; start state S { on e do (x: int) { c += (0, x); assert sizeof(c) < 3, format("{0}", c); } } }
test tc [main=Main]: (union MB, {Main});
