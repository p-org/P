//@ mode: compile-fail
//@ verify-lsp: true

// A test must give a value to every global `param` that its machines and specs read.

param nodes: int;
param retries: int;
param strict: bool;
param unusedHere: int;

event eStart: int;

pure limit(): int = retries + 1;

fun checkStrict() {
    assert strict;
}

machine Main {
    start state Init {
        entry {
            var i: int;
            while (i < nodes) {
                new Node();
                i = i + 1;
            }
        }
    }
}

machine Node {
    start state Init {
        entry {
            announce eStart, limit();
        }
    }
    // Nothing calls it.
    fun unused(): int {
        return unusedHere;
    }
}

// No test creates it, although all of them contain it.
machine Spare {
    start state Init {
        entry {
            print format("{0}", unusedHere);
        }
    }
}

spec Starts observes eStart {
    start state S {
        on eStart do (n: int) {
            checkStrict();
        }
    }
}

module System = { Main, Node, Spare };

test param (nodes in [1, 2], retries in [0], strict in [true]) tcAll [main=Main]:
    assert Starts in System;

test param (retries in [0]) tcNoSpec [main=Main]: System; //~ ERROR E0410: test 'tcNoSpec' gives no value to global param 'nodes', which 'Main' reads

test param (nodes in [1, 2]) tcCreated [main=Main]: System; //~ ERROR E0410: test 'tcCreated' gives no value to global param 'retries', which 'Node' reads

test param (nodes in [1], retries in [0]) tcSpec [main=Main]: //~ ERROR E0410: test 'tcSpec' gives no value to global param 'strict', which 'Starts' reads
    assert Starts in System;

test tcNothing [main=Node]: System; //~ ERROR E0410: test 'tcNothing' gives no value to global param 'retries', which 'Node' reads
