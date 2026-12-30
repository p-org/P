event eGo: int;
machine Main { start state S { entry { new Server(); } } }
machine Server { start state S { } }
machine BadServer { start state S { entry { assert false; } } }
init-condition forall (b: BadServer) :: false;
Theorem T { invariant nobad: forall (b: BadServer) :: false; }
Proof { prove T; }
test tcBad [main=Main]: { Main, BadServer -> Server };
