//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=bug(InvariantViolation), perSender=bug(InvariantViolation), bag=bug(InvariantViolation)
//@ expect-message: Invariant 'sees_all' is false for Seen = Seen in Firsts, e = eReq(2) to Server(2)
// `check S in M` checks an instance of `S` that knows only what the machines of `M` send. An
// invariant still speaks of all messages, so it can be false for that reason. The message says so.
event eReq: int;
machine Server { ignore eReq; }
machine First(server: Server) { entry { send server, eReq, 1; } }
machine Second(server: Server) { entry { send server, eReq, 2; } }
machine Driver { entry { var server = new Server(); new First(server); new Second(server); } }
spec Seen observes eReq { var all: set[int]; on eReq do (n: int) { all.add(n); } }
invariant sees_all: forall (e: eReq) :: e.payload in Seen.all || e.payload == 1;
module Firsts = { First };
test tc { system { Driver, Server, First, Second }; main Driver; check Seen in Firsts; }
