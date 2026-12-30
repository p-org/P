event eA: (key: string, amt: int); event eB: (key: string, amt: int); event eReq: (id: int, node: machine); event eResp: (id: int, node: machine); event eU; event eStr: string;
spec Balance observes eA, eB {
  var bal: map[string, int];
  start state S {
    on eA do (x: (key: string, amt: int)) { if (!(x.key in bal)) bal[x.key] = 0; bal[x.key] = bal[x.key] + x.amt; }
    on eB do (x: (key: string, amt: int)) { assert x.key in bal, "withdraw from unknown"; assert bal[x.key] >= x.amt, format("overdraft {0} {1}", bal[x.key], x.amt); bal[x.key] = bal[x.key] - x.amt; }
  }
}
spec Resp observes eReq, eResp {
  var who: map[int, machine];
  start cold state Idle { on eReq goto Wait with (x: (id: int, node: machine)) { who[x.id] = x.node; } }
  hot state Wait { on eReq do (x: (id: int, node: machine)) { who[x.id] = x.node; } on eResp goto Idle with (x: (id: int, node: machine)) { assert who[x.id] == x.node, "wrong node"; } }
}
spec Str observes eStr { start state S { on eStr do (s: string) { assert s == "123" || s == "ok", "bad str"; } } }
machine Main { start state S { entry { } } }
test tc [main=Main]: assert Balance, Resp, Str in { Main };
