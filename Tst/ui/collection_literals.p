//@ mode: compile-pass
//@ flags: --collecting
//@ verify-lsp: true
// Collections written out get their type from the place where they stand.

enum tColor { RED, GREEN }
type tIds = set[int];
type tBox = (ids: tIds, inner: (log: seq[machine], byColor: map[tColor, tIds]));

event eBox: tBox;
event eTwo: (tIds, seq[string]);

pure Small(): set[int] = {0, 1};
pure Has(s: set[int], x: int): bool = x in s || s == {} || x in Small();

machine Client {
    var known: map[tColor, tIds] = {RED: {1}, GREEN: {}};
    start state S {
        entry (box: tBox) { }
        on eBox do (box: tBox) { }
    }
}

machine Main {
    var client: machine;
    start state S {
        entry {
            client = new Client((ids = {}, inner = (log = [this, null], byColor = {})));
            send client, eBox, (ids = {1}, inner = (log = [], byColor = {RED: {}}));
            send this, eTwo, {}, ["a"];
            send this, eTwo, ({}, []);
            goto Next, [], {1: {}};
        }
        ignore eTwo;
    }
    state Next {
        entry (args: (seq[tColor], map[int, tIds])) {
            var clients = {new Client(default(tBox)), new Client(default(tBox))};
            var any1: any = [1, 2];
            var deep: map[int, map[int, seq[tIds]]] = {1: {2: [{}, {3}], 4: []}};
            var pick = choose([1, 2, 3]);
            var text = format("{0} {1}", {1, 2}, [true]);
            deep[1] = {};
            deep[1][2] = [];
            deep[1][2] += (0, {});
            deep[1].insertNew(3, [{}]);
            foreach (pick in {1, 2}) { }
            print text;
            assert Has({}, 1) && Has({1, 2,}, 2), "none";
        }
        ignore eTwo;
    }
    fun Colors(all: bool): (first: tColor, rest: set[tColor]) {
        if (all) return (first = RED, rest = {GREEN,});
        return (first = RED, rest = {});
    }
}

invariant KnownIds: forall (c: Client) :: c.known != {} && !({5} == {});
