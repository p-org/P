event e: int;
machine Main { start state S { entry { var v: event; v = e; send this, e, 1; if (sent v) { assert false, "sent"; } assert false, "notsent"; } on e do (x: int) { } } }
test tc [main=Main]: {Main};
