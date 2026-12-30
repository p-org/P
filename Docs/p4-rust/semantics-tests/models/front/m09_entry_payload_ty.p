event e: int; 
machine Main { start state S { entry { goto T, 3; } } state T { entry (x: any) { goto U; } } state U { entry (y: int) { assert false, format("{0}", y); } } }
test tc [main=Main]: {Main};
