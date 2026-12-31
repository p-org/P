//@ mode: conformance
//@ expect: bug(AssertionFailure)
//@ engines: pex, rust-emit
//@ expect-message: over the limit: 7

// What a handler did before it failed has happened: the messages it sent, the machines it created.

event eAdd: (from: machine, n: int);
event eTotal: int;

machine Child {
    start state Ready { ignore eTotal; }
}

machine Adder {
    var total: int;
    var child: machine;

    start state Ready {
        on eAdd do (p: (from: machine, n: int)) {
            total = total + p.n;
            child = new Child();
            send child, eTotal, total;
            send p.from, eTotal, total;
            print format("total {0}", total);
            assert total < 5, format("over the limit: {0}", total);
            send p.from, eTotal, total + 1;
        }
    }
}

machine Main {
    start state S {
        entry {
            var a: machine;
            a = new Adder();
            send a, eAdd, (from = this, n = 3);
            send a, eAdd, (from = this, n = 4);
        }
        on eTotal do (n: int) { assert n > 0; }
    }
}

test tcFail [main=Main]: { Main, Adder, Child };
