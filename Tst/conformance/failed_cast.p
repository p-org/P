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
            v = items;
            xs = v as seq[int];
            for (x in xs) { total = total + x; }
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
            good.insert(0, 1);
            good.insert(1, 2);
            send s, ePut, good;
            bad.insert(0, 1);
            bad.insert(1, true);
            send s, ePut, bad;
        }
    }
}

test tcCast {
  system { Main, Summer };
  main Main;
}
