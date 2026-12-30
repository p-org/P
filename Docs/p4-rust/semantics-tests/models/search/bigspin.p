event eTick; event eBoom;
machine V { start state S { on eBoom do { assert false, "boom"; } } }
machine T { var v: machine; var n: int; start state S { entry { v = new V(); send this, eTick; } on eTick do { n = n + 1; if (n == 800) send v, eBoom; send this, eTick; } } }
test tc [main=T]: { T, V };
