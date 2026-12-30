event eA: int; event eB;
spec SB observes eB { start hot state S { on eB goto D; } cold state D { ignore eB; } }
spec SA observes eB { start state S { on eB do { assert false; } } }
machine Main sends eA; { start state S { entry { send this, eA, 1; } ignore eA; } }
test tc [main=Main]: assert SA in {Main};
