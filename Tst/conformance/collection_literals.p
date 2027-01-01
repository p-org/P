//@ mode: conformance
//@ engines: bugfinding, pex, pex+dpor, pex+bfs, rust-emit, observe
//@ expect: pass
// Collections written out, in every place where a value can stand.

enum tColor { RED, GREEN }
type tBatch = (ids: set[int], log: seq[int], names: map[string, int]);

event eBatch: tBatch;
event ePair: (seq[int], set[int]);
event eIds: set[int];
event eStart;

fun Total(xs: seq[int]): int {
    var sum: int;
    for (x in xs) { sum += x; }
    return sum;
}

fun Primes(small: bool): seq[int] {
    if (small) { return [2, 3]; }
    return [];
}

machine Worker {
    var known: set[string] = {"b", "a", "b"};
    var prices: map[tColor, float] = {RED: 1.5, GREEN: -2.0};
    var grid: seq[seq[int]] = [[1, 2], [], [3]];
    var empty: map[int, set[int]] = {};
    var record: tBatch = (ids = {}, log = [-4], names = {"x": 1});
    var letters = ["p", "q"];
    var calls: int;
    var trace: seq[int];

    start state Init {
        on eStart do {
            Fields();
            Types();
            Order();
            send this, eBatch, (ids = {3, 1, 3}, log = [], names = {"one": 1, "two": 2});
            send this, ePair, ([1], {});
            send this, ePair, ([], {4});
            goto Run, {7, 8};
        }
    }

    state Run {
        entry (ids: set[int]) {
            assert ids == {8, 7};
        }
        on eBatch do (b: tBatch) {
            assert b.ids == {1, 3} && b.log == [] && b.names == {"two": 2, "one": 1};
        }
        on ePair do (p: (seq[int], set[int])) {
            calls += 1;
            assert p == ([1], default(set[int])) || calls == 2;
            if (calls == 2) {
                assert p.0 == [] && p.1 == {4};
                raise eIds, {};
            }
        }
        on eIds do (ids: set[int]) {
            assert ids == {};
            send new Node([1, 2]), eIds, {5,};
            announce eIds, {5};
        }
    }

    fun Fields() {
        assert known.size() == 2 && known == {"a", "b"};
        assert prices[RED] == 1.5 && prices[GREEN] < 0.0;
        assert grid.size() == 3 && grid[0][1] == 2 && grid[1] == [];
        assert empty == {} && empty.isEmpty();
        assert record.log[0] == -4 && record.ids.size() == 0 && record.names["x"] == 1;
        assert letters.last() == "q";
    }

    fun Types() {
        var s: set[int] = {};
        var m: map[int, seq[int]] = {1: [], 2: [5]};
        var nodes: seq[machine] = [this, null];
        var anything: seq[any] = [1, "one", {2}];
        var nested = {1: {"a": [1]}, 2: {"b": [2, 3]}};
        var pair: (int, set[int]);
        pair = (1, {});
        assert pair.1 == s && (1, {}) == pair && pair != (1, {1});
        s = {1, 1 + 1};
        s = {};
        assert s == {};
        m[3] = [];
        m[2] = [6, 7];
        m.insertNew(4, [8]);
        assert m.get(9, []) == [] && m.get(2, []) == [6, 7] && m.size() == 4;
        assert nodes[0] == this && nodes[1] == null;
        assert (anything[0] as int) == 1 && (anything[2] as set[int]) == {2};
        assert nested[2]["b"][1] == 3;
        assert Total([1, 2, 3]) == 6 && Total([]) == 0 && Total(Primes(false)) == 0;
        assert Primes(true) == [2, 3] && [2, 3] == Primes(true) && [] != Primes(true);
        assert 2 in [1, 2] && !(2 in {1}) && 2 in {2: "x"};
        assert [4, 5].size() == 2 && [4, 5].last() == 5 && [4, 5][0] == 4 && {4: "x"}[4] == "x";
        assert {(1, 2), (1, 2), (2, 1)}.size() == 2;
        for (x in [10, 20]) { calls += x; }
        assert calls == 30;
        calls = 0;
        while (calls in [0, 1, 2]) { calls += 1; }
        assert calls == 3;
        calls = 0;
    }

    // Writes down that it ran.
    fun Next(n: int): int {
        trace.append(n);
        return n;
    }

    fun Order() {
        var m: map[int, int];
        var s: seq[int];
        s = [Next(1), trace.size(), Next(2), trace.size()];
        assert s == [1, 1, 2, 2] && trace == [1, 2];
        m = {Next(3): Next(4), Next(5): Next(6)};
        assert trace == [1, 2, 3, 4, 5, 6] && m == {3: 4, 5: 6};
        // The right side of '&&' and '||' runs only if it is needed.
        assert !(false && Next(7) in [Next(8)]);
        assert true || [Next(9)] == [];
        assert trace.size() == 6;
        trace = [];
        assert trace == [];
    }
}

machine Node(all: seq[int]) {
    start state S {
        entry { assert all == [1, 2]; }
        on eIds do (ids: set[int]) { assert ids == {5}; }
    }
}

machine Main {
    start state S {
        entry { send new Worker(), eStart; }
    }
}

spec Watch observes eIds {
    var want: seq[set[int]] = [{5}];
    var names: map[string, set[string]] = {"walrus": {"tapir", "stoat"}, "vole": {}};
    start state S {
        on eIds do (ids: set[int]) {
            var seen = {0: ids};
            assert seen[0] == want[0] || ids == {};
            assert names == {"vole": {}, "walrus": {"stoat", "tapir"}};
        }
    }
}

test tc {
  system { Main, Worker, Node };
  main Main;
  check Watch;
}
