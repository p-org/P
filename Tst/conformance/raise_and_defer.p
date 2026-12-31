//@ mode: conformance
//@ expect: pass
//@ engines: pex, rust-emit

// 'raise' ends the handler and runs the handler of the event at once, from a function too.
// Deferred messages wait for the next state that takes them. A machine can send to itself.

event eOpen: seq[int];
event eItem: (id: int, tags: set[string]);
event eClose: string;
event eDone;

machine Session {
    var items: map[int, set[string]];
    var log: seq[string];

    start state Closed {
        defer eItem;
        ignore eDone;
        on eOpen do (ids: seq[int]) {
            var i: int;
            foreach (i in ids) { items[i] = default(set[string]); }
            Enter("opened");
            assert false, "not reached";
        }
        on eClose do (why: string) {
            log += (sizeof(log), why);
            goto Open, sizeof(log);
        }
    }

    state Open {
        entry (n: int) {
            log += (sizeof(log), format("open {0}", n));
        }
        on eItem do (it: (id: int, tags: set[string])) {
            var t: string;
            if (!(it.id in items)) { raise eClose, format("no item {0}", it.id); }
            foreach (t in it.tags) { items[it.id] += (t); }
            send this, eDone;
        }
        on eDone do { log += (sizeof(log), "done"); }
        on eClose goto Closed with (why: string) { log += (sizeof(log), why); }
        exit { log += (sizeof(log), "exit"); }
    }

    fun Enter(why: string) { raise eClose, why; }
}

machine Main {
    start state S {
        entry {
            var s: machine;
            var ids: seq[int];
            var tags: set[string];
            s = new Session();
            tags += ("b");
            tags += ("a");
            send s, eItem, (id = 1, tags = tags);
            ids += (0, 1);
            send s, eOpen, ids;
            send s, eItem, (id = 2, tags = tags);
            send s, eItem, (id = 1, tags = tags);
            send s, eOpen, ids;
        }
    }
}

test tcSession [main=Main]: { Main, Session };
