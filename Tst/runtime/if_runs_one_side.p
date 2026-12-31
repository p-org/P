//@ mode: check
//@ expect: pass
//@ engines: bugfinding, pex, pex+dpor, pex+bfs

// Of the two values of an 'if', only one is computed. The parts of a 'with' are computed once, from
// left to right.
type tPair = (a: int, b: int);

event eEven;
event eOdd;

machine Main {
    var steps: seq[int];
    var items: seq[int];
    var pair: tPair;
    var made: int;

    entry {
        assert (if (Step(1) == 1) Step(2) else Step(3)) == 2 && steps == [1, 2];
        assert (if (Step(4) == 1) Step(5) else Step(6)) == 6 && steps == [1, 2, 4, 6];

        // An error in the other value does not happen.
        assert (if (items.size() > 0) items[0] else -1) == -1;
        assert (if (pair.a == 0) 0 else 1 / pair.a) == 0;
        assert (if (true) 1 else Fails()) == 1;

        steps = [];
        pair = Pair() with (b = Step(2), a = Step(3));
        assert steps == [1, 2, 3] && pair == (a = 3, b = 2);
        // The old value of 'pair' is read before the call changes it.
        pair = pair with (a = Change());
        assert pair == (a = 7, b = 2), f"{pair}";

        steps = [];
        assert f"{Step(1)}{Step(2)} {Step(3)}" == "12 3" && steps == [1, 2, 3];

        // Only the chosen side makes a choice or creates a machine.
        var n = if ($) choose(2) else 10;
        assert n == 10 || n <= 2;
        var other = if (n == 10) this else new Child();
        send this, if (other == this) eOdd else eEven;
        made = if (other == this) 0 else 1;
    }
    on eEven do {
        assert made == 1;
    }
    on eOdd do {
        assert made == 0;
    }

    fun Step(n: int): int {
        steps.append(n);
        return n;
    }

    fun Fails(): int {
        assert false;
        return 0;
    }

    fun Pair(): tPair {
        steps.append(1);
        return (a = 0, b = 0);
    }

    fun Change(): int {
        pair.b = 100;
        return 7;
    }
}

machine Child {
    entry {}
}

test tcOneSide {
    system { Main, Child };
    main Main;
}
