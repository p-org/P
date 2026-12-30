event eReq; event eResp; event eTick;
spec Live observes eReq, eResp { start cold state Idle { on eReq goto Wait; ignore eResp; } hot state Wait { on eResp goto Idle; ignore eReq; } }
machine T { start state S { entry { send this, eTick; } on eTick do { send this, eTick; } } }
machine Main { start state S { entry { new T(); announce eReq; receive { case eResp: { } } } } }
test tc [main=Main]: assert Live in { Main, T };
