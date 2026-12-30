event a; event b; event t1; event t2;
machine Main { start state S { entry { send this, t1; } on t1 do { announce a; send this, t2; } on t2 do { announce b; send this, t1; } } }
spec L observes a, b { start state W { on a goto H; ignore b; } hot state H { on b goto W; ignore a; } }
test tc [main=Main]: assert L in { Main };
