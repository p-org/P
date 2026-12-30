event eReq: machine; event eResp;
machine Srv { start state S { on eReq do (c: machine) { if ($) send c, eResp; } } }
machine Cl { start state S { entry (s: machine) { send s, eReq, this; receive { case eResp: { } } } } }
machine Spin { start state S { entry { send this, eResp; } on eResp do { send this, eResp; } } }
machine Main { start state S { entry { var s: machine; s = new Srv(); new Cl(s); new Spin(); } } }
test tc [main=Main]: { Main, Srv, Cl, Spin };
test tcNoSpin [main=Main]: { Main, Srv, Cl, Spin };
