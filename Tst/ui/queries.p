//@ mode: compile-pass
//@ verify-fmt: true
//@ verify-lsp: true

// Every place and form of a query. 'for' is not a reserved word.

enum tPhase { PREPARE, COMMIT }

event eStart;
event ePing: int;

const LIMIT = 3;

pure even(n: int): bool = n % 2 == 0;
pure allEven(s: set[int]): bool = forall (x in s) :: even(x);
pure squares(n: int): seq[int] = [i * i for i in 0 ..< n];

fun yes(votes: map[machine, bool]): set[machine] {
    return {v for v in votes if votes[v]};
}

fun positive(all: seq[int]): seq[int] {
    return [for for for in all if for > 0];
}

machine Main {
    var nums: seq[int];
    var ages: map[string, int];
    var nodes: set[machine];
    var votes: map[machine, bool];
    var names: set[string];
    var far: set[float];
    var few: set[option[int]];
    var phases: seq[tPhase];
    var ok: bool;

    start state Idle {
        entry {
            // In conditions and arguments.
            if (forall (n in nodes) :: n in votes) {
                goto Busy;
            }
            while (exists (x in nums) :: x > LIMIT) {
                nums = [x for x in nums if x <= LIMIT];
            }
            send this, ePing, {x for x in nums if even(x)}.size();
            assert allEven({2, 4}), f"{ {x + 1 for x in nums} } is wrong";

            // Two variables go through a map, also inside another query.
            ok = exists (k, v in ages) :: v > 18 && k != "";
            ok = forall (k, v in ages, x in nums, i in 0 ..< x) :: v > i;
            ok = forall (x in nums) :: exists (y in nums) :: x + y == 0;
            nodes = {n for n in yes(votes) if n != this};

            // The element says what type the collection has.
            names = {f"node {x}" for x in nums};
            far = {1.5 for x in nums};
            few = {x for x in nums};
            few = {none for x in nums if x > 0};
            phases = [COMMIT for x in nums];
            nums = [x for x in squares(4) if x in {y - 1 for y in nums}];

            // The side that says what it holds comes first.
            ok = {} == {x for x in nums} && [] == [x for x in nums];
            ok = {} == {1} && [none] == [ages.get(k) for k in ["a"]];
            ok = 1 in (if (ok) {} else {x for x in nums});
            ok = [1] == [ages.get(k) for k in ["a"]];
            ok = [none for x in nums] == [ages.get(k) for k in ["a"]];
            ok = [{} for x in nums] == [{1}];

            // A loop variable of the same name is over by now.
            for (x in nums) {
                ok = ok && x > 0;
            }
            nums = [x for x in nums];
        }
        ignore ePing;
    }

    state Busy {
        on ePing do (n: int) {
            ok = n in [i for i in n ..< n + 3 if i != n];
        }
        ignore eStart;
    }
}

machine Named {
    var for: int;
    var all: seq[int];

    start state S {
        entry {
            for = 1;
            all = [for, for];
            all = [for];
        }
    }
}

invariant allPositive: forall (m: Main, x in m.nums) :: x > 0;
invariant some: forall (m: Main) :: exists (x in m.nums, y in m.nums) :: x == y;

test tcMain {
    system { Main };
    main Main;
}
