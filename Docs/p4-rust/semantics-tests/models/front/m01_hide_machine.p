event priv: int; event pub: machine; event got: machine;
machine C { start state S { on priv do (x: int) { assert false, "C got hidden priv from outside"; } } }
machine W receives pub; { start state S { on pub do (m: machine) { var c: machine; c = new C(); send m, got, c; send c, priv, 0; } } }
machine D receives got; sends pub, priv; { start state S { entry { var w: machine; w = new W(); send w, pub, this; } on got do (c: machine) { send c, priv, 1; } } }
module MC = (hidee priv in { C, W });
test tc [main=D]: (compose MC, { D });
