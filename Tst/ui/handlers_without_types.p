//@ mode: compile-pass
//@ verify-fmt: true
//@ verify-lsp: true

// A handler gets the type of its parameter from the event.
event eReq: (from: Client, n: int);
event eBatch: seq[int];
event eResp: int;
event eAck: int;
event eGo;

spec Sums observes eReq, eResp {
    var sum: int;

    on eReq do (r) {
        sum += r.n;
    }
    on eResp do (n) {
        assert n <= sum;
    }
}

machine Server {
    var last: int;

    start state Ready {
        on eReq do (r) {
            var n = r.n;
            send r.from, eResp, n;
        }
        // Both events have the same type.
        on eResp, eAck do (x) {
            last = x;
        }
        on eBatch goto Batch with (batch) {
            last = batch[0];
        }
        on eGo do Handle;
        on halt do {}
    }

    state Batch {
        entry (ns: seq[int]) {
            receive {
                case eReq (r) { send r.from, eResp, r.n + ns[0]; }
                case eResp, eAck: (x) { last = x; }
                case eGo { last = 0; }
            }
        }
        // The type can still be there.
        on eReq do (r: (from: Client, n: int)) {}
    }

    fun Handle() {}
}

machine Client {
    entry {
        send new Server(), eReq, (from = this, n = 1);
    }
    on eResp do (_) {}
}

test tcTypes {
    system { Server, Client };
    main Client;
    check Sums;
}
