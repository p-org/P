//@ mode: check
//@ expect: pass
//@ engines: bugfinding, pex, pex+dpor, pex+bfs

// Declarations in 'receive' cases, and what a case sees of the variables around it.

event eAsk: (from1: machine, n: int);
event eAnswer: int;
event eStop;

fun Double(n: int): int {
    var r = n + n;
    return r;
}

machine Server {
    start state S {
        on eAsk do (q: (from1: machine, n: int)) {
            var answer = Double(q.n);
            send q.from1, eAnswer, answer;
        }
    }
}

machine Main {
    var rounds: int = 2;
    start state Init {
        entry {
            var server = new Server();
            var sum = 0;
            var i = 0;
            while (i < rounds) {
                var asked = i + 1;
                send server, eAsk, (from1 = this, n = asked);
                receive {
                    case eAnswer (n: int) {
                        var got: int;
                        assert got == 0, "a variable of a case starts anew";
                        got = n;
                        var expected = 2 * asked;
                        assert got == expected;
                        {
                            var twice = got * 2;
                            sum = sum + twice;
                        }
                    }
                    case eStop {
                        var got = "never";
                        assert got == "";
                    }
                }
                i = i + 1;
            }
            assert sum == 12, f"{sum}";
            // The names of the cases can be used again.
            var got = sum;
            var n = got;
            assert n == 12;
        }
    }
}

test tcReceive {
  system { Main, Server };
  main Main;
}
