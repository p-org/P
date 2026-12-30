event eReq; event eResp; event eNext;
spec Live observes eReq, eResp { start cold state Idle { on eReq goto Wait; } hot state Wait { on eResp goto Idle; } }
machine Main { start state S { entry { announce eReq; send this, eNext; } on eNext do { announce eResp; announce eReq; send this, eNext; } } }
test tc [main=Main]: assert Live in { Main };
