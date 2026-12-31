//@ verify: fail
//@ check: fail

// Only one of the two sequences is known to have an element.

event ePut: (a: seq[int], b: seq[int]);

machine Main {
    var top: int;

    entry {
        send this, ePut, (a = [1], b = []);
    }
    on ePut do (s) {
        if (s.a.size() > 0) {
            top = s.a.max();
        }
        top = s.b.max();
    }
}

test tc {
    system { Main };
    main Main;
}
