event e; event e2; event a; event b; event c; event idle; event got; event go: machine; event req; event resp;
// flags bad when it sees c between a and b
spec ACB observes a, b, c { start state S { on a goto A; ignore b, c; } state A { on b goto D; on c goto C; } state C { on b do { assert false, "a c b"; } ignore a, c; } state D { ignore a, b, c; } }
machine C0 { start state S { entry { announce c; } } }
// U1: announce a; announce b : can another machine get between?
machine U1A { start state S { entry { announce a; announce b; } } }
machine U1 { start state S { entry { new C0(); new U1A(); } } }
// U2: announce a; $ ; announce b
machine U2A { start state S { entry { announce a; if ($) { announce b; } } } }
machine U2 { start state S { entry { new C0(); new U2A(); } } }
// U3: announce a; new; announce b
machine N { start state S { } }
machine U3A { start state S { entry { announce a; new N(); announce b; } } }
machine U3 { start state S { entry { new C0(); new U3A(); } } }
// U4: announce a; send to N unobserved; announce b
machine Sink { start state S { ignore e, e2; } }
machine U4A { start state S { entry (n: machine) { announce a; send n, e; announce b; } } }
machine U4 { start state S { entry { new C0(); new U4A(new Sink()); } } }
// U5: send e to T; announce a ; T on e announces c, then U5A announces b? -> response-before-request pattern
machine Srv { start state S { on req do { announce c; } } }
spec ReqFirst observes a, c { start state S { on a goto OK; on c do { assert false, "response before request"; } } state OK { ignore a, c; } }
machine U5A { start state S { entry (n: machine) { send n, req; announce a; } } }
machine U5 { start state S { entry { new U5A(new Srv()); } } }
// U6: same, server has an on null handler in an unrelated state
machine Srv6 { start state S { on req do { announce c; } } state Never { on null do { } } }
machine U6 { start state S { entry { new U5A(new Srv6()); } } }
// U7: idle race. spec sees e sent, then idle, before got.
machine I { start state S { on null do { announce idle; } on e do { announce got; raise halt; } } }
spec IdleSp observes e, idle, got { start state S { ignore idle; on e goto Sent; } state Sent { on idle do { assert false, "idle after send, before receipt"; } on got goto D; } state D { ignore idle, e, got; } }
machine U7 { start state S { entry { send new I(), e; } } }
// U8: same, two sends (not first op)
machine U8 { start state S { entry { var i: machine; i = new I(); send i, e2x(); } } }
fun e2x(): event { return e; }
// U9: queue order differs from spec order
spec Ord observes e, e2 { start state S { on e goto E1; ignore e2; } state E1 { on e2 goto E12; ignore e; } state E12 { ignore e, e2; } }
machine Q { start state S { on e2 do { send this, a; goto T; } on e goto X; } state T { on e do { announce b; } ignore a; } state X { ignore a, e2; } }
spec Rev observes e, e2, b { start state S { on e goto E1; ignore e2, b; } state E1 { on e2 goto E12; ignore e, b; } state E12 { on b do { assert false, "spec saw e,e2; queue had e2,e"; } ignore e, e2; } }
machine S1 { start state S { entry (q: machine) { send q, e; } } }
machine S2 { start state S { entry (q: machine) { send q, e2; } } }
machine U9 { start state S { entry { var q: machine; q = new Q(); new S1(q); new S2(q); } } }
// U10: receive with message already there, between announces
machine U10A { start state S { entry { send this, e; announce a; receive { case e: {} } announce b; } } }
machine U10 { start state S { entry { new C0(); new U10A(); } } }
// U11: goto between
machine U11A { start state S { entry { announce a; goto T; } } state T { entry { announce b; } } }
machine U11 { start state S { entry { new C0(); new U11A(); } } }
// U12: raise between
machine U12A { start state S { entry { announce a; raise e; } on e do { announce b; } } }
machine U12 { start state S { entry { new C0(); new U12A(); } } }
// U13: send to self observed; two sends with c between
machine U13A { start state S { entry { send this, a; send this, b; } ignore a, b; } }
machine U13 { start state S { entry { new C0(); new U13A(); } } }
// U14 send to halted machine
machine HM { start state S { entry { raise halt; } } }
machine U14A { start state S { entry (h: machine) { send h, a; send h, b; } } }
machine U14 { start state S { entry { new C0(); new U14A(new HM()); } } }
// U15: a machine that halts mid-interleave: target alive at spec time
test tU1z [main=U1]: assert ACB in { U1, U1A, C0 };
test tU2z [main=U2]: assert ACB in { U2, U2A, C0 };
test tU3z [main=U3]: assert ACB in { U3, U3A, C0, N };
test tU4z [main=U4]: assert ACB in { U4, U4A, C0, Sink };
test tU5z [main=U5]: assert ReqFirst in { U5, U5A, Srv };
test tU6z [main=U6]: assert ReqFirst in { U6, U5A, Srv6 };
test tU7z [main=U7]: assert IdleSp in { U7, I };
test tU8z [main=U8]: assert IdleSp in { U8, I };
test tU9z [main=U9]: assert Rev in { U9, Q, S1, S2 };
test tU10z [main=U10]: assert ACB in { U10, U10A, C0 };
test tU11z [main=U11]: assert ACB in { U11, U11A, C0 };
test tU12z [main=U12]: assert ACB in { U12, U12A, C0 };
test tU13z [main=U13]: assert ACB in { U13, U13A, C0 };
test tU14z [main=U14]: assert ACB in { U14, U14A, C0, HM };
