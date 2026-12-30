event go;
fun mk(i: int): string { return format("k{0}", i); }
machine A1 { var m: map[string, int]; start state S { entry { var a: string; var b: string; if ($) { a = mk(1); b = mk(2); } else { b = mk(2); a = mk(1); } m[a] = 1; m[b] = 2; goto U; } }
 state U { entry { send this, go; } on go do { assert values(m)[0] == 1, format("first is {0}", values(m)[0]); } } }
machine A2 { var m: map[string, int]; start state S { entry { var a: string; var b: string; if ($) { a = mk(1); b = mk(2); } else { b = mk(2); a = mk(1); } m[a] = 1; m[b] = 2; goto U; } }
 state U { entry { send this, go; } on go do { assert values(m)[0] == 2, format("first is {0}", values(m)[0]); } } }
machine A3 { var m: map[string, int]; start state S { entry { var a: string; var b: string; if ($) { b = mk(2); a = mk(1); } else { a = mk(1); b = mk(2); } m[a] = 1; m[b] = 2; goto U; } }
 state U { entry { send this, go; } on go do { assert values(m)[0] == 1, format("first is {0}", values(m)[0]); } } }
test tA1z [main=A1]: { A1 }; test tA2z [main=A2]: { A2 }; test tA3z [main=A3]: { A3 };
