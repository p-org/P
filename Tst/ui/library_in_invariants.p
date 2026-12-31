//@ mode: compile-fail
//@ flags: --collecting

// An invariant can use the operations that always have a value.

event eIds: set[int];

machine Node {
    var log: seq[int];
    var ids: set[int];
    var top: int;

    on eIds do (more) {
        ids = ids.union(more);
    }
}

invariant fine: forall (n: Node) :: n.ids.sum() >= 0 && n.log.indexOf(3) == none && n.ids.isSubsetOf(n.ids.union({n.top})) && min(n.top, 0) == 0 && abs(n.top) <= 5 && n.log + [1] != n.log;
invariant least: forall (n: Node) :: n.top <= n.ids.min(); //~ ERROR E0211: 'min' fails if there are no elements, so it cannot be used here
//~ HELP say what holds for each element: 'forall (x: int) :: x in c ==> limit <= x'
invariant most: forall (n: Node) :: n.log.max() <= n.top; //~ ERROR E0211: 'max' fails if there are no elements, so it cannot be used here
//~ HELP say what holds for each element: 'forall (x: int) :: x in c ==> x <= limit'
invariant place: forall (n: Node) :: n.log.indexOf(n.top) != -1; //~ ERROR E0201: 'indexOf' never gives a number below 0
//~ HELP it gives 'none' for a missing element: write 's.indexOf(x) == none', or 'x in s'
