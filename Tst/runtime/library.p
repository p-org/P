//@ mode: check
//@ expect: pass
//@ engines: bugfinding, pex, pex+bfs, pex+exact, pex+dpor, pex+symmetry, pex+scalarset

// The operations of the library, with their values written out.

const BOTH: seq[int] = [1, 2] + [3];

enum Color { RED, GREEN }

machine Numbers {
    entry {
        var x = 3;
        assert min(x, 5) == 3 && min(5, x) == 3 && max(x, 5) == 5 && max(5, x) == 5;
        assert min(4, x, 9) == 3 && max(4, x, 9, 1) == 9;
        assert min(0 - 1, 1) == -1 && max(-7, -8) == -7;
        assert abs(-4) == 4 && abs(4) == 4 && abs(0) == 0;
        assert min(1.5, 0.5) == 0.5 && max(1.5, 0.5) == 1.5 && abs(-1.5) == 1.5;
        assert min("b", "a") == "a" && max("b", "ba") == "ba";
        // The largest negative number has no positive counterpart.
        var half = 1073741824 * 1073741824 * 4;
        var least = -half - half;
        assert abs(least) == least && abs(least + 1) == half - 1 + half;
        assert [half, half].sum() == least, "a sum wraps around, as `+` does";
    }
}

machine Sequences {
    entry {
        var s = [4, 7, 4];
        var none_yet: seq[int];
        assert s + [1] == [4, 7, 4, 1] && [1] + s == [1, 4, 7, 4];
        assert s + none_yet == s && none_yet + s == s && s + [] == s && [] + s == s;
        assert s == [4, 7, 4], "nothing changed s";
        assert BOTH == [1, 2, 3] && BOTH.size() == 3;
        assert s.slice(0, 3) == s && s.slice(1, 3) == [7, 4] && s.slice(1, 2) == [7];
        assert s.slice(0, 0) == [] && s.slice(3, 3) == [];
        assert s.indexOf(4) == 0 && s.indexOf(7) == 1 && s.indexOf(8) == none;
        assert none_yet.indexOf(4) == none;
        assert s.sum() == 15 && none_yet.sum() == 0;
        assert s.min() == 4 && s.max() == 7;
        assert [1.5, 0.25].sum() == 1.75 && [1.5, 0.25].min() == 0.25;
        assert ["b", "a", "c"].min() == "a" && ["b", "a", "c"].max() == "c";
        s = s + s.slice(0, 1);
        assert s == [4, 7, 4, 4];
        if (var at = s.indexOf(7)) {
            s.removeAt(at);
        }
        assert s == [4, 4, 4];
        var pairs: seq[(int, option[int])];
        pairs = [(1, none), (2, 5)] + [(3, 4)];
        assert pairs[1].1 == 5 && pairs[0].1 == none;
    }
}

// The elements can be of two types if one of them contains the other.
machine Wider {
    entry {
        var one: seq[Numbers];
        var all: seq[machine] = [this];
        var mixed: seq[any] = [1];
        one = [default(Numbers)];
        assert (one + all).size() == 2 && (all + one).size() == 2;
        assert (one + all)[1] == this && (all + one)[0] == this;
        assert ([2, 3] + mixed)[2] == 1 && (mixed + [2, 3])[0] == 1;
        assert (mixed + ["b"]).size() == 2;
    }
}

machine Sets {
    entry {
        var a = {3, 1, 2};
        var b = {2, 4};
        var empty: set[int];
        assert a.union(b) == {1, 2, 3, 4} && b.union(a) == a.union(b);
        assert a.intersect(b) == {2} && a.intersect(empty) == {};
        assert a.difference(b) == {1, 3} && b.difference(a) == {4};
        assert a.union(empty) == a && empty.union(a) == a && empty.difference(a) == {};
        assert a.union({7}).size() == 4 && a.union({}) == a;
        assert !a.isSubsetOf(b) && a.isSubsetOf(a) && empty.isSubsetOf(a) && {1, 3}.isSubsetOf(a);
        assert !a.isSubsetOf(empty);
        assert a.sum() == 6 && a.min() == 1 && a.max() == 3 && empty.sum() == 0;
        assert {RED}.union({GREEN}).size() == 2;
        assert {"b", "a"}.min() == "a";
        assert a == {1, 2, 3} && b == {2, 4}, "nothing changed a or b";
        var both = {[1], [2]}.intersect({[2], [3]});
        assert both == {[2]} && [2] in both;
    }
}

test tcNumbers {
    system { Numbers };
    main Numbers;
}

test tcSequences {
    system { Sequences };
    main Sequences;
}

test tcWider {
    system { Wider };
    main Wider;
}

test tcSets {
    system { Sets };
    main Sets;
}
