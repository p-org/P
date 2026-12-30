event e1; event e2; event eI: int; event eN: (f: int, g: machine); event a; event b; event c;
type NT = (f: int, g: machine);
machine Z1 { var x: int; fun inc(): int { x = x + 10; return x; } start state S { entry { var r: int; x = 1; r = x + inc(); assert false, format("{0}", r); } } }
machine Z2 { var s: seq[int]; fun f(): int { s[0] = 5; return 7; } start state S { entry { s += (0, 1); s += (1, 2); s[1] = f(); assert false, format("{0} {1}", s[0], s[1]); } } }
machine Z2b { var s: seq[int]; fun f(): int { s = default(seq[int]); s += (0, 8); s += (1, 9); return 7; } start state S { entry { s += (0, 1); s += (1, 2); s[1] = f(); assert false, format("{0} {1}", s[0], s[1]); } } }
machine Z3 { var x: int; fun g(p: int, q: int, r: int): int { return p * 100 + q * 10 + r; } fun inc(): int { x = x + 1; return x; } start state S { entry { var r: int; r = g(inc(), x, inc()); assert false, format("{0}", r); } } }
machine Z4 { var s: seq[int]; fun g(): int { s += (0, 4); return 0; } start state S { entry { var r: int; s += (0, 1); r = s[g()]; assert false, format("{0}", r); } } }
machine Z5 { var n: int; fun t(): bool { n = n + 1; return true; } start state S { entry { var q: bool; q = false && t(); q = true || t(); assert n == 0, format("{0}", n); } } }
machine Z6 { var n: int; fun Loop(): int { var i: int; var s: seq[int]; s += (0, 1); s += (1, 2); s += (2, 3); foreach (i in s) { if (i == 2) { return i; } n = n + 1; } return 9; } start state S { entry { var r: int; r = Loop(); assert false, format("{0} {1}", r, n); } } }
machine Z7 { start state S { entry { var i: int; var j: int; var o: int; while (i < 3) { i = i + 1; j = 0; while (true) { j = j + 1; if (j == 2) { break; } if (j < 2) { continue; } o = o + 100; } if (i == 2) { continue; } o = o + 1; } assert false, format("{0}", o); } } }
// on e goto S with handler entry has no param; entry with event payload
machine Z8 { start state S { entry { raise eI, 4; } on eI goto T; } state T { entry { goto U, 5; } } state U { entry (x: int) { assert false, format("{0}", x); } } }
// stale goto payload: goto to state whose entry takes no parameter is a type error; so use event payload to goto after goto payload consumed by entry
machine Z9 { start state S { entry { send this, eI, 9; goto T, 3; } } state T { entry (y: int) { print format("{0}", y); } on eI goto U; } state U { entry (x: int) { assert false, format("{0}", x); } } }
// null in containers, any
machine Z10 { start state S { entry { var s: seq[machine]; var m: map[any, int]; var a: any; s += (0, null as machine); m[a] = 3; assert s[0] == null; assert m[null] == 3, "null key"; } } }
machine Z11 { start state S { entry { var n: NT; var m: NT; assert n == m; n.g = this; assert n != m, "eq"; send this, eN, n; } on eN do (p: NT) { assert p.g == this; assert p == (f = 0, g = this); assert false, "end"; } } }
// new: child id used before child runs; child sends to creator before creator finishes
machine Ch { start state S { entry (p: machine) { send p, e1; } } }
machine Z12 { start state S { entry { var c: machine; c = new Ch(this); send this, e2; } on e1 goto A; on e2 goto B; } state A { ignore e2; } state B { on e1 do { assert false, "e2 first"; } } }
machine Z12b { start state S { entry { var c: machine; c = new Ch(this); send this, e2; } on e1 goto A; on e2 goto B; } state A { on e2 do { assert false, "e1 first"; } } state B { ignore e1; } }
// receive in exit code and in transition function
machine Z13 { start state S { entry { send this, e1; goto T; } exit { receive { case e1: { } } } } state T { on e1 do { assert false, "dup"; } entry { assert false, "in T"; } } }
// machine send in receive etc. defer in state but receive takes deferred
machine Z14 { var n: int; start state S { defer e1; entry { send this, e1; send this, e1; receive { case e1: { n = n + 1; } } goto T; } } state T { on e1 do { n = n + 1; assert n != 2, "n=2"; } } }
// ignored event ahead of deferred etc.
machine Z15 { start state S { defer e1; ignore e2; on eI goto T; entry { send this, e1; send this, e2; send this, eI, 1; } } state T { on e1 do { } on e2 do { assert false, "ignored e2 survived"; } } }
// goto during null
machine Z16 { var n: int; start state S { on null goto T; } state T { entry { n = n + 1; assert n < 3, "3"; } on null goto S; } }
// choose over set and map domain; all values reachable
machine Z17 { start state S { entry { var s: set[int]; var x: int; s += (7); s += (9); x = choose(s); assert x != 9, "9"; } } }
machine Z18 { start state S { entry { var s: map[int, int]; var x: int; s[7] = 1; s[9] = 1; x = choose(s); assert x != 7, "7"; } } }
machine Z19 { start state S { entry { var x: int; x = choose(3); assert x != 3 , "3"; } } }
machine Z20 { start state S { entry { var x: int; x = choose(3); assert x != 4 , "4"; } } }
// halt in receive case; halted state then queue
machine Z21 { start state S { entry { send this, e1; receive { case e1: { raise halt; } } assert false, "after"; } } }
// event values compare
machine Z23 { start state S { entry { var e: event; var f: event; e = e1; f = e1; assert e == f, "ev"; assert e != e2; f = halt; assert f == halt; assert false, "end"; } } }
// send dynamic halted event
machine Z24 { start state S { entry { var e: event; e = halt; send this, e; send this, e1; } on e1 do { assert false, "alive"; } } }
// unhandled event consumed after defer list state change
machine Z25 { start state S { entry { send this, e1; receive { case e2: {} } } on e1 do {} } }
// recursion depth
machine Z26 { fun r(n: int): int { if (n == 0) { return 0; } return 1 + r(n - 1); } start state S { entry { var x: int; x = r(1500); } } }
test tZ1z [main=Z1]: { Z1 }; test tZ2z [main=Z2]: { Z2 }; test tZ2bz [main=Z2b]: { Z2b }; test tZ3z [main=Z3]: { Z3 }; test tZ4z [main=Z4]: { Z4 }; test tZ5z [main=Z5]: { Z5 }; test tZ6z [main=Z6]: { Z6 }; test tZ7z [main=Z7]: { Z7 };
test tZ8z [main=Z8]: { Z8 }; test tZ9z [main=Z9]: { Z9 }; test tZ10z [main=Z10]: { Z10 }; test tZ11z [main=Z11]: { Z11 }; test tZ12z [main=Z12]: { Z12, Ch }; test tZ12bz [main=Z12b]: { Z12b, Ch }; test tZ13z [main=Z13]: { Z13 }; test tZ14z [main=Z14]: { Z14 };
test tZ15z [main=Z15]: { Z15 }; test tZ16z [main=Z16]: { Z16 }; test tZ17z [main=Z17]: { Z17 }; test tZ18z [main=Z18]: { Z18 }; test tZ19z [main=Z19]: { Z19 }; test tZ20z [main=Z20]: { Z20 }; test tZ21z [main=Z21]: { Z21 };
test tZ23z [main=Z23]: { Z23 }; test tZ24z [main=Z24]: { Z24 }; test tZ25z [main=Z25]: { Z25 }; test tZ26z [main=Z26]: { Z26 };
