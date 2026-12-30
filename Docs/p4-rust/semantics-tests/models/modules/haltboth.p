event eA; event eB;
machine A receives eA; { start state S { entry { send this, halt; } ignore eA; } }
machine Main sends eA, halt; receives eB; { start state S { entry { new A2(); send this, halt; } ignore eB; } }
machine A2 receives eA; sends eB, halt; { start state S { entry { send this, halt; } ignore eA; } }
test tc [main=Main]: compose {Main}, {A2};
