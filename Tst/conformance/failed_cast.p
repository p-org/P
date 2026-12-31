//@ mode: conformance
//@ expect: bug(AssertionFailure)
//@ engines: pex, rust-emit

// A cast from 'any' to the wrong type is an error, also inside a collection.

event ePut: seq[any];
event eSum: int;

machine Summer {
    var total: int;

    start state Ready {
        on ePut do (items: seq[any]) {
            var v: any;
            var xs: seq[int];
            var x: int;
            v = items;
            xs = v as seq[int];
            foreach (x in xs) { total = total + x; }
            send this, eSum, total;
        }
        on eSum do (n: int) { assert n == total; }
    }
}

machine Main {
    start state S {
        entry {
            var s: machine;
            var good: seq[any];
            var bad: seq[any];
            s = new Summer();
            good += (0, 1);
            good += (1, 2);
            send s, ePut, good;
            bad += (0, 1);
            bad += (1, true);
            send s, ePut, bad;
        }
    }
}

test tcCast [main=Main]: { Main, Summer };
