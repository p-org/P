event priv: int; event pub;
machine C { start state S { entry (p: E1) { } ignore priv, pub; } }
machine W receives pub; { start state S { entry (p: E1) { var c: C; c = new C(p); send c, priv, 1; } } }
machine E1 { start state S { on priv do (x: int) { } } }
machine D receives pub; sends pub; { start state S { entry { var e: E1; e = new E1(); new W(e); } } }
module MC = (hidee priv in { C, W });
test tc [main=D]: (compose MC, { D, E1 });
