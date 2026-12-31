//@ verify: pass
//@ check: pass

// `min` and `max` of a collection cannot fail after a look at its size.

event ePut: (a: seq[int], b: set[int]);

machine Main {
    var top: int;
    var sum: int;

    entry {
        send this, ePut, (a = [1], b = {});
    }
    on ePut do (s) {
        if (s.a.size() > 0) {
            top = s.a.max();
        }
        if (s.b.size() > 0 && s.b.min() > top) {
            top = s.b.min();
        }
        sum = s.a.sum();
        assert s.a.sum() == sum;
    }
}

test tc {
    system { Main };
    main Main;
}
