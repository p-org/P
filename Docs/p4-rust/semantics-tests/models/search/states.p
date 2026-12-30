event eTick;
machine Main { var n: int; start state S { entry { send this, eTick; } on eTick do { n = n + 1; assert n < 50, "bug at 50"; send this, eTick; } } }
test tc [main=Main]: { Main };
