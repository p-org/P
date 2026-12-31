//@ mode: compile-pass
//@ verify-lsp: true

// Layout and comments of method calls, and method names that are also other names.

event ePing: (size: int, items: seq[int]);

fun size(x: int): int { return x; }

machine Main {
    var nums: seq[int];
    var ages: map[string, seq[int]];
    var pair: (first: seq[int], last: int);

    start state S {
        on ePing do (p: (size: int, items: seq[int])) {
            nums /* a */ . /* b */ append /* c */ ( /* d */ 1 /* e */ ) /* f */ ; // g
            nums.insert( 0,p.size );
            pair.first.append(pair.last);
            pair.last=pair.first.popFront();
            ages["a"].append(p.items.first() + size(p.items.size()));
            ages . insertNew ( "b" , nums );
            var add = ages.get("c", nums).last();
            var names = ages.keys();
            if (!ages.keys().contains("a") && !(1 in nums) || ages.values()[0].isEmpty()) {
                print format("{0} {1}", -nums.last(), (nums).size() * 2);
            }
            add = add + names.size();
            foreach_all(ages.values() /* x */ . /* y */ last());
        }
    }

    fun foreach_all(s: seq[int]) {}
}

spec Watch observes ePing {
    ghost var history: seq[int];
    ghost var last: int;
    start state W {
        on ePing do (p: (size: int, items: seq[int])) {
            history.append(p.size);
            last = history.last();
            last = history.popFront();
        }
    }
}

invariant small: forall (m: Main) :: m.nums.size() >= 0 && m.ages.get("a", m.nums).size() >= 0;
