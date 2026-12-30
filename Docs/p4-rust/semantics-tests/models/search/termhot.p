event eReq; event eResp;
spec Live observes eReq, eResp { start cold state Idle { on eReq goto Wait; ignore eResp; } hot state Wait { on eResp goto Idle; ignore eReq; } }
machine Main { start state S { entry { announce eReq; } } }
test tc [main=Main]: assert Live in { Main };
