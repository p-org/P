//@ verify: pass
//@ check: pass

// Queries in invariants, about the fields of machines.

event eAdd: int;

machine Node {
    var small: set[int];
    var big: set[int];
    var seen: map[int, int];

    on eAdd do (n) {
        if (n < 10) {
            small += (n);
        } else {
            big += (n);
        }
        seen[n] = 2 * n;
    }
}

machine Main {
    entry {
        var node = new Node();
        send node, eAdd, 3;
        send node, eAdd, 12;
    }
    ignore eAdd;
}

invariant sorted: forall (n: Node) :: (forall (x in n.small) :: x < 10) && !exists (x in n.big) :: x < 10;

invariant apart: forall (n: Node) :: !exists (x in n.small) :: x in n.big;

invariant filtered: forall (n: Node) :: forall (x in {y for y in n.small if y > 5}) :: 5 < x && x < 10;

invariant inRange: forall (n: Node) :: forall (i in 10 ..< 20) :: !(i in n.small);

test tc {
    system { Main, Node };
    main Main;
}
