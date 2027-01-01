//@ mode: check
//@ expect: pass
//@ engines: bugfinding, pex, pex+dpor, pex+bfs

// Methods and written-out collections inside 'receive', where the function waits in between.

event ePart: (id: int, parts: map[int, seq[int]]);
event eDone: set[int];

machine Main {
    var seen: map[int, int];
    start state S {
        entry {
            var worker = new Worker(start_boss = this, start_todo = [2, 1, 2]);
            var log: seq[int] = [0];
            var last = {-1};
            while (!(3 in last)) {
                receive {
                    case ePart (p: (id: int, parts: map[int, seq[int]])) {
                        var all = {p.id: p.parts[p.id], -p.id: []};
                        log.append(all[p.id].last());
                        seen[p.id] = seen.get(p.id, 0) + 1;
                        last = {p.id};
                        send worker, eDone, {log.last(), 0};
                    }
                    case eDone (ids: set[int]) {
                        last = ids;
                        last.add(3);
                    }
                }
            }
            assert log == [0, 20, 10, 20] && seen == {2: 2, 1: 1} && last == {3, 7};
        }
    }
}

machine Worker(start_boss: machine, start_todo: seq[int]) {
    var boss: machine;
    start state S {
        entry {
            var todo = start_todo;
            boss = start_boss;
            while (!todo.isEmpty()) {
                var id = todo.popFront();
                send boss, ePart, (id = id, parts = {id: [id, id * 10]});
                receive {
                    case eDone (ids: set[int]) { assert ids == {0, id * 10}; }
                }
            }
            send boss, eDone, {7};
        }
    }
}

test tc {
  system { Main, Worker };
  main Main;
}
