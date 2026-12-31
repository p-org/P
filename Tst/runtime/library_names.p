//@ mode: check
//@ expect: pass
//@ engines: bugfinding, pex
//@ verify-lsp: true

// A model can have its own functions, variables and fields with the names of the library. Its own
// function, with or without `pure`, is the one that a call finds.

fun abs(n: int): string {
    return f"|{n}|";
}

pure max(a: int, b: int): bool = a > b;

machine Main {
    var sum: int = 2;
    var slice: int = 3;

    entry {
        var min = 4;
        var max = (min = 1, max = 2, union = 3);
        assert min(min, 9) == 13, "the function of this machine";
        assert max(9, min) && !max(min, 9), "the pure function";
        assert abs(-3) == "|-3|";
        assert max.min == 1 && max.max == 2 && max.union == 3;
        assert [sum, slice].sum() == 5 && {sum}.union({slice}).size() == 2;
        assert Other() == 7;
    }

    fun min(a: int, b: int): int {
        return a + b;
    }

    fun Other(): int {
        return min(3, 4);
    }
}

machine Second {
    entry {
        assert min(3, 4) == 3 && !max(3, 4) && abs(3) == "|3|";
    }
}

test tcOwn {
    system { Main };
    main Main;
}

test tcLibrary {
    system { Second };
    main Second;
}
