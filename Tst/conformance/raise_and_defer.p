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
            for (i in ids) { items[i] = default(set[string]); }
            Enter("opened");
            assert false, "not reached";
        }
        on eClose do (why: string) {
            log.append(why);
            goto Open, log.size();
        }
    }

    state Open {
        entry (n: int) {
            log.append(f"open {n}");
        }
        on eItem do (it: (id: int, tags: set[string])) {
            if (!(it.id in items)) { raise eClose, f"no item {it.id}"; }
            for (t in it.tags) { items[it.id].add(t); }
            send this, eDone;
        }
        on eDone do { log.append("done"); }
        on eClose goto Closed with (why: string) { log.append(why); }
        exit { log.append("exit"); }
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
            tags.add("b");
            tags.add("a");
            send s, eItem, (id = 1, tags = tags);
            ids.insert(0, 1);
            send s, eOpen, ids;
            send s, eItem, (id = 2, tags = tags);
            send s, eItem, (id = 1, tags = tags);
            send s, eOpen, ids;
        }
    }
}

test tcSession {
  system { Main, Session };
  main Main;
}
