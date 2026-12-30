//@ verify: fail
//@ check: fail
// As in 2PC: a participant serves the new value before the coordinator reports the write.
event eCommit; event eRead: machine; event eWriteResp; event eReadResp: bool;

machine Participant { var has: bool; start state S {
    on eCommit do { has = true; }
    on eRead do (c: machine) { send c, eReadResp, has; } } }
machine Client { var p: machine; start state S {
    entry (q: machine) { p = q; send p, eRead, this; }
    ignore eReadResp, eWriteResp; } }
machine Coordinator { start state S { entry { var p: machine; var c: machine;
    p = new Participant(); c = new Client(p);
    send p, eCommit;
    send c, eWriteResp; } } }
spec Consistency observes eWriteResp, eReadResp { var written: bool; start state S {
    on eWriteResp do { written = true; }
    on eReadResp do (has: bool) { if (has) { assert written; } } } }

test tc [main=Coordinator]: assert Consistency in { Coordinator, Participant, Client };
