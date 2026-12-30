event eReq; event eMid; event eResp; event eSpin;
spec Live observes eReq, eMid, eResp { start cold state Idle { on eReq goto Wait; ignore eResp; } hot state Wait { on eMid goto Mid; on eResp goto Idle; ignore eReq; } state Mid { on eReq goto Wait; } }
machine Main { start state S { entry { announce eReq; send this, eSpin; } on eSpin goto T; } state T { entry { announce eMid; send this, eSpin; } on eSpin goto S; } }
test tc [main=Main]: assert Live in { Main };
