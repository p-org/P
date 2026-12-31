//@ mode: check
//@ expect: pass
//@ engines: bugfinding, pex, pex+bfs, pex+iddfs, pex+exact, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, observe

// What an option holds: from fields, constants, functions, payloads, maps and sequences.

event eOpt: option[int];
event eWho: (who: option[machine], note: option[string]);

enum Color { RED, GREEN }

const NOBODY: option[int] = none;
const SEVEN: option[int] = 7;

fun half(n: int): option[int] {
    if (n % 2 == 0) { return n / 2; }
    return none;
}

machine Main {
    var empty: option[int];
    var three: option[int] = 3;
    var written: option[int] = none;
    var color: option[Color] = GREEN;
    var rows: map[string, option[int]] = {"a": 1, "b": none};
    var who: option[machine];
    var got: int;

    start state S {
        entry {
            var local: option[int];
            assert empty == none && written == none && local == none && who == none, "defaults";
            assert three == 3 && 3 == three && three != none && none != three && three != 4, "field";
            assert color == GREEN && color != RED, "enum";
            assert NOBODY == none && SEVEN == 7, "constants";
            assert half(4) == 2 && half(3) == none, "functions";

            who = this;
            assert who == this && this == who && who.value() == this, "machine";
            who = none;
            assert who == none && who != this, "no machine";

            // An option is a value: changing one changes no other.
            local = three;
            three = none;
            assert local == 3 && three == none, "copy";

            assert rows == {"a": 1, "b": none}, "map";
            assert rows["a"] == 1 && rows["b"] == none && rows.get("c", 5) == 5, "get";
            rows["b"] = 2;
            rows["a"] = none;
            assert rows == {"b": 2, "a": none} && sizeof(rows) == 2, "a key without a value";

            var tags: set[option[int]] = {none, 1, 2};
            tags.add(none);
            tags.add(2);
            tags.remove(1);
            assert tags == {2, none} && none in tags && 2 in tags && !(1 in tags), "set";

            var ages = {"ann": 30};
            assert ages.get("ann") == 30 && ages.get("bob") == none, "find";
            assert ages.get("bob").getOr(1) == 1 && ages.get("ann").getOr(1) == 30, "getOr";
            assert sizeof(ages) == 1, "looking adds nothing";

            assert (if (sizeof(ages) == 1) none else local) == none, "if";

            send this, eOpt, none;
            send this, eOpt, 4;
            send this, eOpt, half(8);
            send this, eWho, (who = this, note = none);
            send this, eWho, (who = none, note = "x");
        }
        on eOpt do (n) {
            assert n == none || n == 4, "payload";
            got += 1;
            Check();
        }
        on eWho do (w) {
            assert (w.who == this && w.note == none) || (w.who == none && w.note == "x"), "record";
            assert w == (who = w.who, note = w.note);
            got += 1;
            Check();
        }
    }

    fun Check() {
        if (got == 5) { announce eOpt, 5; }
    }
}

spec AllCame observes eOpt {
    var last: option[int] = 0;

    start hot state Waiting {
        on eOpt do (n) {
            assert last == 0 || last == none || last.value() < 6;
            last = n;
            if (n == 5) { goto Done; }
        }
    }

    state Done { ignore eOpt; }
}

test tcOptions { system { Main }; main Main; check AllCame; }
