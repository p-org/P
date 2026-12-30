event eReq; event eGo;
machine Srv { start state S { defer eReq; on eGo goto T; } state T { on eReq do { assert false, "handled"; } } }
machine Main { start state S { entry { var s: machine; s = new Srv(); send s, eReq; } } }
test tc [main=Main]: { Main, Srv };
