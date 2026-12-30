event f: (a: int, b: int); event g: int;
machine Main { var c: int; start state S { entry { var ev: event; ev = f; send this, ev, 1; ev = g; send this, ev, "str"; ev = g; send this, ev; } on f do (x: (a: int, b: int)) { c = c + 1; } on g do (y: int) { print format("{0}", y); } } }
test tc [main=Main]: {Main};
