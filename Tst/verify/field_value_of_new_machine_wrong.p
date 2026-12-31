//@ verify: fail
//@ check: fail

// `count` starts with 1, also in a machine that `new` creates later.

event eGo;

machine Node {
    var count: int = 1;
    start state S {
        entry { assert count == 0; }
        ignore eGo;
    }
}

machine Main {
    entry { send this, eGo; }
    on eGo do { new Node(); }
}

init-condition forall (m: machine) :: m is Main;

invariant zero: forall (n: Node) :: n.count == 0;

test tc { system { Main, Node }; main Main; }
