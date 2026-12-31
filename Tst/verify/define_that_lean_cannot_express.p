//@ verify: pass
//@ check: pass
// The proof ignores what a definition says, so it can use text, any kind of collection and the
// variables of the driver.
event eAdd: int;

enum Color { RED, GREEN }

const members: set[Counter];
const first: Color;
pure name(c: Counter): string;
pure isQuorum(s: set[Counter]): bool;

axiom quorums_meet: forall (a: set[Counter], b: set[Counter]) :: isQuorum(a) && isQuorum(b) ==> exists (c: Counter) :: c in a && c in b;

machine Counter {
    var others: set[Counter];
    var done: bool;

    start state Init {
        on eAdd do (n: int) {
            if (first == RED) {
                done = isQuorum(others);
            }
        }
    }
}

machine Driver {
    var made: map[int, Counter];

    start state Init {
        entry {
            var c = new Counter();
            var d = new Counter();
            var all_of_them = {c, d};
            made[0] = c;
            define members = all_of_them;
            define name(x) = if (x in made.values()) f"{x} and {made}" else "nobody";
            define isQuorum(s) = {{x} for x in s}.size() > 2 || s.size() > 1;
            send c, eAdd, 3;
        }
        ignore eAdd;
    }
}

init-condition forall (c: Counter) :: !c.done;
invariant done_with_quorum: forall (c: Counter) :: c.done ==> isQuorum(c.others);

test tc {
    system { Driver, Counter };
    main Driver;
    define first = GREEN;
}
