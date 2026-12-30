event eReq; event eResp; event eNext: int;
spec Live observes eReq, eResp { start cold state Idle { on eReq goto Wait; } hot state Wait { on eResp goto Idle; } }
machine Main { start state S { entry { announce eReq; send this, eNext, 0; } on eNext do (n: int) { if (n < 1500) send this, eNext, n+1; else announce eResp; } } }
test tc [main=Main]: assert Live in { Main };
