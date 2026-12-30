event eReq; event eResp; event eSpin;
spec Live observes eReq, eResp { start cold state Idle { on eReq goto Wait; ignore eResp; } hot state Wait { on eResp goto Idle; ignore eReq; } }
machine W { start state S { } }
machine Main { start state S { entry { new W(); new W(); announce eReq; send this, eSpin; } on eSpin do { send this, eSpin; } } }
test tc [main=Main]: assert Live in { Main, W };
