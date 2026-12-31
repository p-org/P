//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=not-reached, perSender=not-reached, bag=not-reached
//@ expect-property: reachable full: reached
//@ expect-property: reachable changed: reached
//@ expect-property: reachable listed: reached
//@ expect-property: reachable only_second: reached
//@ expect-property: reachable both: NOT REACHED
// `if`, `with`, constants and `!in`, and instances of a spec that see one module each. No instance
// sees the numbers of both modules.
const MOST = 2;
const DONE = (n = MOST, name = "b");
event eReq: (n: int, name: string);
machine Server(most: int) {
  var last: (n: int, name: string);
  var log: map[int, string];
  on eReq do (r: (n: int, name: string)) { last = r; log[r.n] = r.name; }
}
machine First(server: Server) { entry { send server, eReq, (n = 1, name = "a"); } }
machine Second(server: Server) { entry { send server, eReq, DONE; } }
machine Driver { entry { var server = new Server(MOST); new First(server); new Second(server); } }
spec Seen observes eReq { var all: set[int]; on eReq do (r: (n: int, name: string)) { all.add(r.n); } }
reachable full: exists (s: Server) :: if (s.log.size() == s.most) s.log[1] == "a" else false;
reachable changed: exists (s: Server) :: s.last with (name = "a") == DONE with (name = "a");
reachable listed: exists (s: Server, k: int) :: (if (s.last == DONE) k in s.log else k == 5) && k != MOST;
reachable only_second: Seen.all == {MOST};
reachable both: Seen.all == {1, MOST};
test tc {
  system { Driver, Server, First, Second };
  main Driver;
  check Seen in { First };
  check Seen in { Second };
}
