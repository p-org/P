fun P32(): int { return Pw(); }
fun Pw(): int { var x: int; x = 65536; return x * x; }
fun P1(): int { return 10001; }
fun Big(): int { var x: int; var i: int; x = 1; while (i < 62) { x = x * 2; i = i + 1; } return x - 1 + x; }
enum En { E5 = 5, E2 = 2 }
enum Em { M0, M1 }
type R = (f: int, s: seq[int]);
event eR: R; event e1; event eM: map[int, int];
machine V1 { start state S { entry { var x: int; x = Big(); x = x + 1; assert x < 0, "no wrap"; x = x / (0-1); assert false, format("v {0}", x); } } }
machine V2 { start state S { entry { var x: int; x = 0 - 7; assert false, format("{0} {1} {2}", x / 2, x % 3, 7 % (0-3)); } } }
machine V2b { start state S { entry { var x: int; x = P32()+5; assert false, format("{0}", x % 10); } } }
machine V3 { start state S { entry { var s: seq[int]; var b: bool; var f: float; var en: En; var st: set[int]; var m: map[int, bool]; s += (0, 1); s += (1, 2); f = 1.0; st += (3); m[1] = true; assert false, format("{0} {1} {2} {3} {4} {5} {6}", s, b, f, en, st, m, (1, 2)); } } }
machine V3b { start state S { entry { var f: float; f = 1.5; f = f * 100000000000000000000000.0; assert false, format("{0} {1} {2}", f, 0.1 + 0.2, 1.0 / 3.0); } } }
machine V4 { start state S { entry { var st: set[int]; var i: int; var o: seq[int]; st += (3); st += (1); st += (2); foreach (i in st) { o += (sizeof(o), i); } assert false, format("{0} {1} {2}", o[0], o[1], o[2]); } } }
machine V4b { start state S { entry { var m: map[string, int]; var k: seq[string]; m["b"] = 1; m["a"] = 2; m["c"] = 0; k = keys(m); assert false, format("{0} {1} {2} / {3}", k[0], k[1], k[2], values(m)[0]); } } }
machine V5 { start state S { entry { var a: any; var b: any; a = E2; b = 2; assert a != b, "enum==int via any"; } } }
machine V5b { start state S { entry { var a: any; var b: any; a = (x = 1, y = 2); b = (z = 1, w = 2); assert a != b, "named tuples with different names equal"; } } }
machine V5c { start state S { entry { var a: any; var b: any; a = (x = 1, y = 2); b = (1, 2); assert a != b, "named equals unnamed"; } } }
machine V5d { start state S { entry { var a: any; var b: any; a = E2; b = M1; assert a != b, "enum equal"; a = 1; b = M1; assert a != b, "enum1==int1"; } } }
machine V6 { start state S { entry { var a: any; var i: int; a = "x"; i = a as int; } } }
machine V6b { start state S { entry { var a: any; var i: seq[int]; var t: seq[string]; t += (0, "x"); a = t; i = a as seq[int]; } } }
machine V6c { start state S { entry { var a: any; var i: int; i = a as int; assert false, format("{0}", i); } } }
machine V7 { start state S { entry { var f: float; f = 0.0 - 2.7; assert false, format("{0} {1}", f to int, 3 to float); } } }
machine V7b { start state S { entry { var x: int; x = choose(0); assert false, format("c {0}", x); } } }
machine V7c { start state S { entry { var x: int; x = choose(0-3); assert false, format("c {0}", x); } } }
machine V7d { start state S { entry { var x: int; var s: seq[int]; x = choose(s); } } }
machine V7e { start state S { entry { var x: int; x = choose(P1()); } } }
machine V8 { start state S { entry { assert "a" < "B", "ordinal"; } } }
machine V8b { start state S { entry { assert "B" < "a", "culture"; } } }
machine V9 { start state S { entry { var m: map[int, int]; m -= (4); assert m[3] == 0, "x"; } } }
machine V9b { start state S { entry { var m: map[int, int]; m += (1, 1); m += (1, 2); } } }
machine V10 { start state S { entry { var s: seq[int]; s += (1, 5); } } }
machine V10b { start state S { entry { var s: seq[int]; s[0] = 5; } } }
machine V10c { start state S { entry { var s: seq[int]; s -= (0); } } }
machine V11 { var s: seq[int]; start state S { entry { var x: int; var n: int; s += (0, 1); s += (1, 2); foreach (x in s) { n = n + 1; if (n < 5) { s += (sizeof(s), x); } } assert false, format("n {0} sz {1}", n, sizeof(s)); } } }
machine V13 { start state S { entry { var en: En; assert en == E2, "default is not lowest"; } } }
machine V14 { start state S { entry { var m: machine; var e: event; var a: any; assert m == null && e == null && a == null, "not null"; assert m == default(machine), "d"; } } }
machine V15 { var s: seq[seq[int]]; start state S { entry { var i: seq[int]; var t: seq[seq[int]]; i += (0, 1); s += (0, i); i[0] = 9; t = s; t[0][0] = 7; assert s[0][0] == 1, format("alias {0}", s[0][0]); } } }
fun Mut(r: R): int { r.s += (0, 4); r.f = 3; return r.f; }
machine V16 { var r: R; start state S { entry { Mut(r); assert r.f == 0 && sizeof(r.s) == 0, "param alias"; send this, eR, r; r.s += (0, 1); } on eR do (q: R) { assert sizeof(q.s) == 0, "send alias"; q.s += (0, 1); q.s += (0, 1); assert sizeof(r.s) == 1, "recv alias"; } } }
machine V17 { start state S { entry { var f: float; var g: float; f = 0.0; g = f / f; assert !(g == g), "nan==nan"; } } }
machine V17b { start state S { entry { var x: int; x = 1 / x; } } }
machine V17c { start state S { entry { var x: float; x = 1.0 / x; assert false, format("{0}", x); } } }
machine V18 { start state S { entry { var x: int; x = 0 - Big(); x = x - 1; assert x < 0, "neg"; x = x / (0 - 1); } } }
machine V19 { start state S { entry { assert false, format("{0} {1}", this, e1); } } }
machine V20 { start state S { entry { var st: set[int]; var i: int; i = 3; st += (5); st += (1); assert st[0] == 5, format("st0 {0}", st[0]); } } }
machine V21 { start state S { entry { var s: seq[int]; s += (0, 1); assert !(1 in s) || (2 in s), "in"; } } }
machine V22 { start state S { entry { var s: string; s = "a"; s = s + "b"; assert s != "ab", format("{0} {{x}}", s); } } }
test tV1z [main=V1]: { V1 }; test tV2z [main=V2]: { V2 }; test tV2bz [main=V2b]: { V2b }; test tV3z [main=V3]: { V3 }; test tV3bz [main=V3b]: { V3b };
test tV4z [main=V4]: { V4 }; test tV4bz [main=V4b]: { V4b }; test tV5z [main=V5]: { V5 }; test tV5bz [main=V5b]: { V5b }; test tV5cz [main=V5c]: { V5c }; test tV5dz [main=V5d]: { V5d };
test tV6z [main=V6]: { V6 }; test tV6bz [main=V6b]: { V6b }; test tV6cz [main=V6c]: { V6c }; test tV7z [main=V7]: { V7 }; test tV7bz [main=V7b]: { V7b }; test tV7cz [main=V7c]: { V7c }; test tV7dz [main=V7d]: { V7d }; test tV7ez [main=V7e]: { V7e };
test tV8z [main=V8]: { V8 }; test tV8bz [main=V8b]: { V8b }; test tV9z [main=V9]: { V9 }; test tV9bz [main=V9b]: { V9b }; test tV10z [main=V10]: { V10 }; test tV10bz [main=V10b]: { V10b }; test tV10cz [main=V10c]: { V10c };
test tV11z [main=V11]: { V11 }; test tV13z [main=V13]: { V13 }; test tV14z [main=V14]: { V14 }; test tV15z [main=V15]: { V15 }; test tV16z [main=V16]: { V16 };
test tV17z [main=V17]: { V17 }; test tV17bz [main=V17b]: { V17b }; test tV17cz [main=V17c]: { V17c }; test tV18z [main=V18]: { V18 }; test tV19z [main=V19]: { V19 }; test tV20z [main=V20]: { V20 }; test tV21z [main=V21]: { V21 }; test tV22z [main=V22]: { V22 };
