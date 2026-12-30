event eA: int;
fun mkH(): machine creates H;
machine H { start state S { entry { send this, eA, 1; } ignore eA; } }
machine Main { start state S { entry { new H(); } } }
test tc [main=Main]: {Main};
