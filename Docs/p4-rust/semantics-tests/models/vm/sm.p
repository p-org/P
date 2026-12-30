event e1; event e2; event e3; event eI: int; event ea; event eb; event ec; event eUnit;
// T1: raise halt; exit code must it run?
machine T1 { start state S { entry { raise halt; } exit { assert false, "exit ran on raise halt"; } } }
machine T2 { start state S { entry { send this, halt; } exit { assert false, "exit ran on dequeued halt"; } } }
machine T3 { start state S { entry { send this, halt; receive { case e1: {} } } on halt do { assert false, "on halt handler ran from receive"; } } }
machine T4 { start state S { entry { send this, halt; receive { case e1: {} } } exit { assert false, "exit ran on halt in receive"; } } }
machine T4b { start state S { entry { send this, halt; send this, e1; receive { case e1: { assert false, "e1 got past halt"; } } } } }
machine T5 { start state S { defer e1; entry { raise e1; } } }
machine T6 { start state S { ignore e1; entry { raise e1; } } }
machine T7 { start state S { entry { raise e1; } exit { print "exit"; } } }
fun R() { raise e1; }

machine T8 { var n: int; start state S { entry { R(); assert false, "continued after raise in fn"; } on e1 do { n = n + 5; assert n == 5, "x"; } } }
machine T9 { start state S { entry { send this, e1; goto U; } exit { send this, e2; } } state U { entry { raise e3; } on e3 goto V with { assert true; } } state V { on e1 goto W; } state W { on e2 do { assert false, "reached W e2"; } } }
machine T10 { var l: seq[int]; start state S { entry { goto A, 3; } exit { l += (sizeof(l), 1); } }
  state A { entry (x: int) { l += (sizeof(l), x); send this, eI, 7; } exit { l += (sizeof(l), 4); } on eI goto B with (y: int) { l += (sizeof(l), y+1); } }
  state B { entry (z: int) { l += (sizeof(l), z); assert l == default(seq[int]), format("trace {0} {1} {2} {3} {4}", l[0], l[1], l[2], l[3], l[4]); } } }
// raise inside a receive case
machine T11 { start state S { entry { send this, e1; receive { case e1: { raise e2; } } assert false, "continued"; } on e2 do { assert false, "e2 handled"; } } }
// ignored event while in receive: dropped or kept?
machine T12 { start state S { ignore e2; entry { send this, e2; send this, e1; receive { case e1: {} } goto U; } } state U { on e2 do { assert false, "e2 kept"; } } }
// break inside receive in loop
machine T13 { var n: int; start state S { entry { var i: int; send this, e1; send this, e1; while (i < 2) { i = i + 1; receive { case e1: { break; } } n = n + 1; } assert n == 0, format("n={0}", n); } ignore e1; } }
// return inside a receive
machine T14 { start state S { entry { send this, e1; receive { case e1: { return; } } assert false, "after return"; } } }
// goto self runs exit and entry
machine T15 { var n: int; start state S { entry { n = n + 1; if (n == 1) goto S; assert false, format("n={0}", n); } exit { n = n + 10; } } }
// unhandled after goto
machine T16 { start state S { on e1 do {} entry { send this, e1; goto U; } } state U {} }
// halt drops rest & queue
machine H { start state S { entry (c: machine) { send c, e1; raise halt; send c, e2; } } }
machine T17 { start state S { entry { new H(this); } ignore e1; on e2 do { assert false, "e2 after halt"; } } }
// receive nested in helper function, with deferred ones
fun W(): int { var r: int; receive { case eI: (x: int) { receive { case eI: (y: int) { r = x*10+y; } } } } return r; }
machine T18 { start state S { defer eI; entry { var q: int; send this, e1; send this, eI, 1; send this, eI, 2; q = W(); assert q != 12, "q12"; } ignore e1; } }
// halt stops later events
machine T19 { start state S { entry { send this, halt; send this, e1; } on e1 do { assert false, "after halt"; } } }
machine T20 { start state S { entry { send this, e1; send this, halt; } on e1 do { assert false, "before halt"; } } }
machine T21 { start state S { on halt do { assert false, "on halt"; } entry { send this, halt; } } }
machine T21b { start state S { on halt do { print "handled"; } on e1 do { assert false, "alive after handled halt"; } entry { send this, halt; send this, e1; } } }
machine T21c { start state S { ignore halt; on e1 do { assert false, "alive after ignored halt"; } entry { raise halt; } } }
machine T21d { start state S { defer halt; on e1 do { assert false, "alive after deferred halt"; } entry { send this, halt; send this, e1; } } }
machine T22 { start state S { entry { var m: machine; send m, e1; } } }
machine T23 { start state S { entry { receive { case e1: {} } } } }
machine T24 { start state S { defer e1; entry { send this, e1; } } }
machine T25 { start state S { entry { var e: event; e = e1; raise e; } on e1 do { assert false, "dyn raise"; } } }
machine T26 { start state S { entry { var e: event; raise e; } } }
machine T27 { start state S { entry { var e: event; send this, e; } } }
machine T28 { start state S { on null do { raise halt; } } }
machine T29 { var n: int; start state S { on null do { n = n+1; if (n == 3) { assert false, "null 3"; } } } }
machine T30 { start state S { entry { receive { case null: { assert false, "null case"; } case e1: {} } } } }
test tT1z [main=T1]: { T1 }; test tT2z [main=T2]: { T2 }; test tT3z [main=T3]: { T3 }; test tT4z [main=T4]: { T4 }; test tT4bz [main=T4b]: { T4b };
test tT5z [main=T5]: { T5 }; test tT6z [main=T6]: { T6 }; test tT7z [main=T7]: { T7 }; test tT8z [main=T8]: { T8 }; test tT9z [main=T9]: { T9 };
test tT10z [main=T10]: { T10 }; test tT11z [main=T11]: { T11 }; test tT12z [main=T12]: { T12 }; test tT13z [main=T13]: { T13 }; test tT14z [main=T14]: { T14 };
test tT15z [main=T15]: { T15 }; test tT16z [main=T16]: { T16 }; test tT17z [main=T17]: { T17, H }; test tT18z [main=T18]: { T18 }; test tT19z [main=T19]: { T19 };
test tT20z [main=T20]: { T20 }; test tT21z [main=T21]: { T21 }; test tT21bz [main=T21b]: { T21b }; test tT21cz [main=T21c]: { T21c }; test tT21dz [main=T21d]: { T21d };
test tT22z [main=T22]: { T22 }; test tT23z [main=T23]: { T23 }; test tT24z [main=T24]: { T24 }; test tT25z [main=T25]: { T25 }; test tT26z [main=T26]: { T26 };
test tT27z [main=T27]: { T27 }; test tT28z [main=T28]: { T28 }; test tT29z [main=T29]: { T29 }; test tT30z [main=T30]: { T30 };
