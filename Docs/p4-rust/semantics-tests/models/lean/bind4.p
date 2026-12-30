event e;
machine Main { start state S { entry { new Server(); } ignore e; } }
machine Server { start state S { ignore e; } }
machine BadServer { start state S { entry { assert false; } ignore e; } }
init-condition forall (b: BadServer) :: false;
Theorem T { invariant nobad: forall (b: BadServer) :: false; }
Proof { prove T; }
test tcBad [main=Main]: { Main, BadServer -> Server };
