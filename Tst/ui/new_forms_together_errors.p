//@ mode: compile-fail

// Collections written out as arguments of machines, drivers and specs, and names that parameters
// already have.

event eWork: (ids: set[int], names: seq[string]);

machine Node(peers: set[int], names: seq[string]) {
    ignore eWork;
}

spec Seen(ids: set[int]) observes eWork {
    ignore eWork;
}

machine Driver(xs: seq[int], m: map[int, seq[int]]) {
    var n: Node;
    var first: int;

    entry {
        n = new Node([1], []); //~ ERROR E0201: expected 'set[int]', found 'seq[int]'
        n = new Node({}, {}); //~ ERROR E0201: '{}' is a set or a map, but the type here is 'seq[string]'
        n = new Node(names = {}, peers = {1}); //~ ERROR E0201: '{}' is a set or a map
        n = new Node(peers = {}, nams = []); //~ ERROR E0102: machine 'Node' has no parameter 'nams'
        n = new Node({}, [], []); //~ ERROR E0202: expected 2, found 3
        send n, eWork, (ids = {}, names = []);
        xs.append(1); //~ ERROR E0206: 'xs' is a parameter of machine 'Driver'
        xs.insert(0, 1); //~ ERROR E0206: 'xs' is a parameter of machine 'Driver'
        xs[0] *= 2; //~ ERROR E0206: 'xs' is a parameter of machine 'Driver'
        first = xs.popFront(); //~ ERROR E0206: 'xs' is a parameter of machine 'Driver'
        var m = 1; //~ ERROR E0101: 'm' is already a parameter
        for (xs in [1]) { //~ ERROR E0101: 'xs' is already a parameter
        }
    }
}

machine Main {
    var open: seq[int];

    start state S {
        action wrong when open.append(1) { //~ ERROR E0211: 'append' changes the collection and gives no value
        }
    }
}

test tcArguments(n: int in [1]) {
    system { Node };
    main Driver([1].last(), {n: []}); //~ ERROR E0201: expected 'seq[int]', found 'int'
    check Seen({n}), Seen([]); //~ ERROR E0201: '[]' is a sequence, but the type here is 'set[int]'
}

test tcElements(n: int in [1]) {
    system { Node };
    main Driver([], {1: n}); //~ ERROR E0201: expected 'seq[int]', found 'int'
    check Seen(ids = {n, true}); //~ ERROR E0201: expected 'int', found 'bool'
}
