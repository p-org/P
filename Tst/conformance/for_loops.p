//@ mode: conformance
//@ expect: pass
//@ engines: bugfinding, pex, pex+dpor, rust-emit, observe

// 'for' over sequences, sets, maps and ranges.

event eRun: machine;
event eItem: int;
event eDone;

machine Worker {
    var calls: int;
    var limit: int;
    var nums: seq[int];
    var ages: map[string, int];
    var out: machine;

    start state Ready {
        on eRun do (back: machine) {
            out = back;
            nums += (0, 30);
            nums += (1, 10);
            nums += (2, 20);
            ages["b"] = 2;
            ages["a"] = 1;
            ages["c"] = 3;

            Collections();
            Ranges();
            Copies();
            assert Find(20) == 2 && Find(5) == -1;
            assert Primes(20) == 77, format("{0}", Primes(20));

            for (x in nums) send out, eItem, x;
            for (i in 0 ..< 3) {
                announce eItem, nums[i];
            }
            send out, eDone;
        }
    }

    fun Collections() {
        var text = "";
        for (x in nums) {
            text += format("{0} ", x);
        }
        assert text == "30 10 20 ", text;

        var ids: set[int];
        ids += (3);
        ids += (1);
        ids += (2);
        text = "";
        for (x in ids) text += format("{0} ", x);
        assert text == "1 2 3 ", text;

        // One variable goes through the keys of a map, two through its keys and values.
        text = "";
        for (name in ages) text += name;
        assert text == "abc", text;
        text = "";
        var sum = 0;
        for (name, age in ages) {
            text += name;
            sum += age;
            if (age == 2) continue;
            sum += 10 * age;
        }
        assert text == "abc" && sum == 6 + 40, format("{0} {1}", text, sum);

        // Nothing to go through.
        for (x in default(seq[int])) assert false;
        for (x in default(set[string])) assert false;
        for (k, v in default(map[int, bool])) assert v && !v;

        // The same names again, with other types.
        var pairs: map[(int, bool), seq[int]];
        pairs[(1, true)] = nums;
        for (name, x in pairs) {
            assert name.0 == 1 && x == nums;
            for (n in x) sum += n;
        }
        assert sum == 106;

        // An expression that is evaluated once.
        calls = 0;
        for (x in Count(nums)) sum += 1;
        for (k, v in CountMap(ages)) sum += 1;
        assert calls == 2 && sum == 112;
    }

    fun Ranges() {
        var text = "";
        for (i in 0 ..< 3) text += format("{0}", i);
        for (i in 3..<5) { text += format("{0}", i); }
        for (i in -2 ..< 0) text += format("{0}", i);
        assert text == "01234-2-1", text;

        for (i in 0 ..< 0) assert false;
        for (i in 5 ..< 2) assert false;

        // Both ends are evaluated once, from left to right, before the first round.
        calls = 0;
        var rounds = 0;
        for (i in Next() ..< Next() + 3) {
            rounds += 1;
            Next();
        }
        assert rounds == 4 && calls == 6, format("{0} {1}", rounds, calls);

        // The body can change what the end was made of.
        limit = 3;
        rounds = 0;
        for (i in 0 ..< limit) {
            limit += 1;
            rounds += 1;
        }
        assert rounds == 3 && limit == 6;

        // 'continue' goes to the next number, 'break' leaves only its own loop.
        text = "";
        for (i in 0 ..< 10) {
            if (i % 2 == 0) continue;
            if (i > 7) break;
            for (j in i ..< i + 5) {
                if (j == i + 2) break;
                if (j == i) continue;
                text += format("{0},", j);
            }
        }
        assert text == "2,4,6,8,", text;
    }

    // A loop goes through what was there when it began.
    fun Copies() {
        var seen = 0;
        for (x in nums) {
            nums -= (0);
            seen += x;
        }
        assert seen == 60 && sizeof(nums) == 0;
        nums += (0, 30);
        nums += (1, 10);
        nums += (2, 20);

        seen = 0;
        for (name, age in ages) {
            ages -= ("c");
            ages["b"] = 100;
            ages["z"] = 100;
            seen += age;
            if ("c" in ages) seen += 1000;
        }
        assert seen == 6 && sizeof(ages) == 3 && ages["b"] == 100, format("{0} {1}", seen, ages);
    }

    fun Find(x: int): int {
        for (i in 0 ..< sizeof(nums)) {
            if (nums[i] == x) return i;
        }
        return -1;
    }

    // The sum of the primes below 'n'.
    fun Primes(n: int): int {
        var sum = 0;
        for (i in 2 ..< n) {
            var prime = true;
            for (j in 2 ..< i) {
                if (i % j == 0) {
                    prime = false;
                    break;
                }
            }
            if (prime) sum += i;
        }
        return sum;
    }

    fun Next(): int {
        calls += 1;
        return calls;
    }

    fun Count(s: seq[int]): seq[int] {
        calls += 1;
        return s;
    }

    fun CountMap(m: map[string, int]): map[string, int] {
        calls += 1;
        return m;
    }
}

machine Main {
    start state S {
        entry {
            send new Worker(), eRun, this;
        }
        ignore eItem, eDone;
    }
}

spec Items observes eItem {
    var seen: seq[int];
    start state W {
        on eItem do (n: int) {
            var before = 0;
            for (x in seen) before += x;
            for (i in 0 ..< sizeof(seen)) before -= seen[i];
            assert before == 0;
            seen += (sizeof(seen), n);
            assert sizeof(seen) <= 6;
        }
    }
}

test tcLoops [main=Main]: assert Items in { Main, Worker };
