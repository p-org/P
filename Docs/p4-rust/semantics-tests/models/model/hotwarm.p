event a; event b;
machine Main { start state S { entry { announce a; send this, b; } on b do { announce b; announce a; send this, b; } } }
spec L observes a, b { start state W { on a goto H; ignore b; } hot state H { on b goto W; ignore a; } }
test tc [main=Main]: assert L in { Main };
