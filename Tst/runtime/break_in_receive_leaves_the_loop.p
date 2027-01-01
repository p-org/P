//@ mode: check
//@ expect: pass
//@ engines: bugfinding, pex, pex+dpor, pex+bfs

// 'break' and 'continue' in a case of 'receive' work on the loop around the 'receive'.

event eAsk: (from1: machine, n: int);
event eMore: int;
event eSkip;
event eEnd;

machine Server {
    start state S {
        on eAsk do (q: (from1: machine, n: int)) {
            if (q.n == 1) {
                send q.from1, eSkip;
            } else if (q.n == 3) {
                send q.from1, eEnd;
            } else {
                send q.from1, eMore, q.n;
            }
        }
    }
}

machine Main {
    start state Init {
        entry {
            var server = new Server();
            var text = "";
            for (i in 0 ..< 10) {
                send server, eAsk, (from1 = this, n = i);
                receive {
                    case eMore (n: int) { text += f"{n} "; }
                    case eSkip { continue; }
                    case eEnd { break; }
                }
                text += "after ";
            }
            assert text == "0 after 2 after ", text;

            // Also from a loop inside the case, and in the older loops.
            text = "";
            var i = 0;
            while (true) {
                send server, eAsk, (from1 = this, n = i);
                i += 1;
                receive {
                    case eMore (n: int) {
                        for (j in 0 ..< 5) {
                            if (j == 1) break;
                            text += "in ";
                        }
                        text += "out ";
                    }
                    case eSkip { text += "skip "; }
                    case eEnd { if (i > 0) { break; } }
                }
            }
            assert text == "in out skip in out ", text;

            var names: seq[int];
            names.insert(0, 0);
            names.insert(1, 3);
            names.insert(2, 2);
            var rounds = 0;
            for (n in names) {
                send server, eAsk, (from1 = this, n = n);
                receive {
                    case eMore (m: int) { rounds += 1; }
                    case eSkip, eEnd { break; }
                }
            }
            assert rounds == 1;
        }
    }
}

test tcReceive {
  system { Main, Server };
  main Main;
}
