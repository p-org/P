event eReq; event eResp; event eSpin; event eGo;
spec Live observes eReq, eResp { start cold state Idle { on eReq goto Wait; ignore eResp; } hot state Wait { on eResp goto Idle; ignore eReq; } }
machine Spin { start state S { entry { send this, eSpin; } on eSpin do { send this, eSpin; } } }
machine Srv { start state S { on eGo do { announce eResp; } } }
machine Main { start state S { entry { var s: machine; s = new Srv(); new Spin(); announce eReq; send s, eGo; } } }
test tc [main=Main]: assert Live in { Main, Spin, Srv };
