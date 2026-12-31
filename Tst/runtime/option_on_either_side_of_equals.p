//@ mode: check
//@ expect: pass
//@ engines: bugfinding, pex
//@ verify-fmt: true

// `==` and `in` take the type of a tuple or an `if` from the other side, whichever side that is.

enum A { RED, GREEN }
enum B { RED, BLUE }

machine Main {
    entry {
        var t: (option[int], int) = (3, 4);
        var r: (a: option[int], b: A) = (a = none, b = RED);
        var s: set[(option[int], int)] = {(3, 4)};
        var o: option[int] = 3;
        var x = 3;
        assert (3, 4) == t && t == (3, 4) && (none, 4) != t && t != (none, 4);
        assert (3, 4) in s && !((none, 4) in s) && (none, 4) !in s;
        assert (a = none, b = RED) == r && r == (a = none, b = RED);
        assert (if (x == 3) 3 else none) == o && o == (if (x == 3) 3 else none);
        assert (if (x == 3) none else 3) != o && o != (if (x == 3) none else 3);
        assert (if (x == 3) o else none) == x && x == (if (x == 3) o else none);
        assert x == (if (x == 3) 3 else none) && x != (if (x == 3) none else 3);
        assert (if (x == 3) none else 3) != x && (if (x != 3) none else 3) == x;
        assert x == (if (x == 4) none else if (x == 5) none else 3);
        assert (3, 4) == (x, 4) && (x, 4) == (3, 4);
        assert (r.b, 1) == (RED, 1) && (RED, 1) == (r.b, 1);
        assert (3, 4) in {(3, 4)} && (x, 4) in {(3, 4)} && (1, x) in [(1, 3)];
    }
}

test tcSides { system { Main }; main Main; }
