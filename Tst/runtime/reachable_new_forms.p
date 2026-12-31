//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=pass, perSender=pass, bag=pass
//@ expect-property: reachable all_named: reached
//@ expect-property: reachable late: reached
//@ expect-property: reachable swapped: reached
// Parameters of machines, methods and literals, in models with actions.
event eName: string;
machine Collector(limit: int) {
  var names: seq[string] = [];
  var rounds: int = 0;
  start state S {
    on eName do (name: string) { names.append(name); }
    action close when names.size() == limit && rounds == 0 { rounds += 1; }
  }
}
machine Client(to_tell: Collector, name: string) {
  start state S { entry { send to_tell, eName, name; } }
}
machine Main {
  start state S {
    entry {
      var c = new Collector(2);
      new Client(c, "a");
      new Client(c, "b");
    }
  }
}
reachable all_named: exists (c: Collector) :: c.names.size() == c.limit && c.rounds == 0;
reachable late: forall (c: Collector) :: c.rounds > 0;
reachable swapped: exists (c: Collector) :: c.names == ["b", "a"];
test tc { system { Main, Collector, Client }; main Main; }
