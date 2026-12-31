//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=pass, perSender=pass, bag=pass
//@ expect-property: invariant only_its_module: held
//@ expect-property: invariant only_sent: held
//@ expect-property: init-condition 1: held
// An invariant has to hold for each instance, also for those of a group and those with `in M`.
event eReq: int;
machine Server { ignore eReq; }
machine First(server: Server) { entry { send server, eReq, 1; } }
machine Second(server: Server) { entry { send server, eReq, 2; } }
machine Driver { entry { var server = new Server(); new First(server); new Second(server); } }
spec Seen(least: int, most: int) observes eReq {
  var all: set[int];
  on eReq do (n: int) { all.add(n); }
}
init-condition Seen.least <= Seen.most;
invariant only_its_module: forall (n: int) :: n in Seen.all ==> Seen.least <= n && n <= Seen.most;
invariant only_sent: forall (n: int) :: n in Seen.all ==> exists (e: eReq) :: e.payload == n;
specs Ones = Seen(1, 1), Seen(1, 5);
test tc {
  system { Driver, Server, First, Second };
  main Driver;
  check Ones in { First };
  check Seen(2, 2) in { Second };
  check Seen(1, 2);
}
