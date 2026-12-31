//@ verify: pass
//@ check: pass

// The payload is a record in a variable, and one of its fields is itself called `payload`.

event eRecord: (payload: int, extra: int);

type tRecord = (payload: int, extra: int);

machine Main {
    var nodes: set[machine];

    start state Tell {
        entry {
            nodes = {this};
            var record: tRecord;
            record = (payload = 1, extra = 2);
            send all nodes, eRecord, record;
        }
        on eRecord do (r) {
            if (r.payload < 3) {
                send all nodes, eRecord, (payload = r.payload + 1, extra = 2);
            }
        }
    }
}

invariant real: forall (m: Main) :: !(null in m.nodes);
invariant records: forall (e: eRecord) :: sent e || unsent e ==> e.payload > 0 && e.extra == 2;

test tc { system { Main }; main Main; }
