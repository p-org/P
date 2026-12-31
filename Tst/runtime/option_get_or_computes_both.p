//@ mode: check
//@ expect: pass
//@ engines: bugfinding, pex, pex+exact

// `x.getOr(d)` computes `x` and then `d`, even if `x` holds a value.

machine Main {
    var log: seq[string];

    start state S {
        entry {
            assert Maybe(1).getOr(Other()) == 1;
            assert log == ["maybe", "other"];
            assert Maybe(0).getOr(Other()) == 9;
            assert Table().get(Key()) == none;
            assert log == ["maybe", "other", "maybe", "other", "table", "key"];
        }
    }

    fun Maybe(n: int): option[int] {
        log.append("maybe");
        return if (n == 0) none else n;
    }
    fun Other(): int { log.append("other"); return 9; }
    fun Table(): map[int, int] { log.append("table"); return {1: 2}; }
    fun Key(): int { log.append("key"); return 5; }
}

test tcBoth { system { Main }; main Main; }
