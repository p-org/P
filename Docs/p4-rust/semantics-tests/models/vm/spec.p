event a: int; event b; event c; event x1;
// goto in entry, raise, exit, order; state after one event
spec P1 observes a, b { var l: seq[int]; start state S { entry { l += (sizeof(l), 0); goto T; } exit { l += (sizeof(l), 1); } }
 state T { entry { l += (sizeof(l), 2); } on a do (n: int) { l += (sizeof(l), n); raise b; } on b goto V with { l += (sizeof(l), 3); } exit { l += (sizeof(l), 4); } }
 state V { entry { l += (sizeof(l), 5); goto W; } on b do { l += (sizeof(l), 99); } }
 state W { on b do { assert false, format("{0} {1} {2} {3} {4} {5} {6}", l[0], l[1], l[2], l[3], l[4], l[5], sizeof(l)); } } }
machine W1 { start state S { entry { announce a, 7; announce b; } } }
// unhandled in spec
spec P2 observes a, b { start state S { on a do {} } }
machine W2 { start state S { entry { announce b; } } }
// raise unhandled in spec / raise ignored
spec P3 observes a { start state S { on a do { raise b; } ignore b; } }
spec P3b observes a { start state S { on a do { raise b; } } }
machine W3 { start state S { entry { announce a, 1; } } }
// two specs same event, both run
spec Q1 observes b { start state S { on b goto T; } hot state T { } }
spec Q2 observes b { start state S { on b do { assert false, "Q2"; } } }
// attached only to one module
machine K { start state S { entry { announce b; } } }
machine W4 { start state S { entry { new K(); } } }
machine W5 { start state S { entry { announce b; new K(); } } }
// hot
spec Hot observes b, c { start state S { on b goto H; ignore c; } hot state H { on c goto S; ignore b; } }
machine W6 { start state S { entry { announce b; } } }
machine W7 { start state S { entry { announce b; } on null do { } } }
machine W8 { start state S { entry { announce b; receive { case x1: {} } } } }
machine W9 { start state S { entry { announce b; raise halt; } } }
spec Loop observes b { start state S { on b goto T; } state T { entry { raise b; } on b goto S; } }
spec HotStart observes b { start hot state S { on b do {} } }
spec Assgn observes a { var m: map[int, int]; start state S { on a do (n: int) { m[n] = 1; assert m[n + 1] == 1; } } }
test tW1z [main=W1]: assert P1 in { W1 }; test tW2z [main=W2]: assert P2 in { W2 }; test tW3z [main=W3]: assert P3 in { W3 }; test tW3bz [main=W3]: assert P3b in { W3 };
test tW4z [main=W4]: (union (assert Q2 in { W4 }), { K }); test tW4bz [main=W4]: (union { W4 }, (assert Q2 in { K }));
test tW5z [main=W5]: (union (assert Q2 in { W5 }), { K }); test tW5bz [main=W5]: (union { W5 }, (assert Q2 in { K }));
test tW5cz [main=W5]: assert Q1, Q2 in { W5, K };
test tW6z [main=W6]: assert Hot in { W6 }; test tW7z [main=W7]: assert Hot in { W7 }; test tW8z [main=W8]: assert Hot in { W8 }; test tW9z [main=W9]: assert Hot in { W9 };
test tWLz [main=W6]: assert Loop in { W6 };
test tWHz [main=W2]: assert HotStart in { W2 };
test tWAz [main=W3]: assert Assgn in { W3 };
