//@ verify: pass
//@ check: pass
// 'new' returns the machine it creates.
event e: int;

machine Child { var n: int; start state S { entry (k: int) { n = k; } on e do (k: int) { n = n + k; } } }
machine Main { start state S { entry { var c: machine; c = new Child(3); send c, e, 2; assert c != null; } ignore e; } }

test tc [main=Main]: { Main, Child };
