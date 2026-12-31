//@ mode: conformance
//@ expect: bug(AssertionFailure)
//@ expect-message: the set is empty
//@ engines: bugfinding, pex, pex+exact, rust-emit, observe

// `p check`, `p observe` and the compiled monitor agree on the library in a spec, and all of them
// fail at the smallest element of an empty set.

event eIds: seq[int];
event eText: seq[string];
event eTimes: seq[float];
event eLeft: set[int];

machine Main {
    entry {
        announce eIds, [3, -1, 3];
        announce eIds, [];
        announce eIds, [7];
        announce eText, ["b", "a", "ab"];
        announce eTimes, [0.5, -1.25, 2.0];
        announce eLeft, {3, 7};
        announce eLeft, {};
        announce eIds, [1];
    }
}

spec Totals observes eIds, eText, eTimes, eLeft {
    var ids: seq[int];
    var all: set[int];
    var least: int;
    var place: option[int];
    var last: seq[int];
    var words: string;
    var time: float;

    on eIds do (s) {
        ids = ids + s;
        place = ids.indexOf(3);
        assert place == 0 && ids.indexOf(9) == none;
        last = ids.slice(max(0, ids.size() - 2), ids.size());
        assert ids.slice(0, 1) == [3] && ids.slice(1, 1) == [];
        assert last == (if (ids.size() == 3) [-1, 3] else [3, 7]);
        for (x in s) {
            all = all.union({x});
        }
        least = min(ids.sum(), abs(-20), all.max());
        assert all.size() <= ids.size() && {3}.isSubsetOf(all);
        assert least == min(5, all.max()) || least == 3 || least == 7;
    }
    on eText do (s) {
        words = f"{s.min()} {s.max()} {min(s[0], s[1])} {s.indexOf("c") == none}";
        assert words == "a b a true";
    }
    on eTimes do (s) {
        time = abs(s.min()) + s.sum() + max(s[0], s[1]);
        assert time == 3.0;
        assert s.slice(1, 3) == [-1.25, 2.0] && s.slice(0, 1) + [1.0] == [0.5, 1.0];
    }
    on eLeft do (left) {
        all = all.intersect(left);
        assert all.difference(left) == {} && all.min() == 3;
    }
}

test tcMonitor {
    system { Main };
    main Main;
    check Totals;
}
