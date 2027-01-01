//@ verify: unsupported
//@ check: pass
// The sequence is read before 'choose' runs, which PLean cannot say in one expression.
event e;
machine Main {
    var logs: map[int, seq[int]];
    start state S {
        entry {
            logs[0] = default(seq[int]);
            logs[0].append(1);
            logs[1] = logs[0];
            if (logs[choose(1)].last() == 1) { send this, e; }
        }
        ignore e;
    }
}
test tc {
  system { Main };
  main Main;
}
