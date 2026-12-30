event a; event b; event tick; event busy;
spec Hot observes a, b { start state S { on a goto H; ignore b; } hot state H { on b goto S; ignore a; } }
// terminates cold after 2000 steps
machine Y1 { var n: int; start state S { entry { announce a; send this, tick; } on tick do { n = n + 1; if (n < 1500) { send this, tick; } else { announce b; } } } }
// two machines; one spins 3000 times then stops; the other finishes: PCT starvation
machine Spin { var n: int; start state S { entry { send this, tick; } on tick do { n = n + 1; if (n < 1500) { send this, tick; } } } }
machine Y2 { start state S { entry { announce a; new Spin(); send this, tick; } on tick do { announce b; } } }
// unfair $ retry
machine Y3 { start state S { entry { announce a; send this, tick; } on tick do { if ($) { announce b; } else { send this, tick; } } } }
// hot -> neutral -> stays: P3 neutral does not reset?
spec Warm observes a, b { start hot state S { on a goto N; ignore b; } state N { ignore a, b; } }
machine Y4 { var n: int; start state S { entry { announce a; send this, tick; } on tick do { n = n + 1; if (n < 1500) send this, tick; } } }
// many hot<->warm alternations
spec Alt observes a, b { start hot state S { on a goto N; ignore b; } state N { on b goto S; ignore a; } }
machine Y5 { var n: int; start state S { entry { announce a; send this, tick; } on tick do { n = n + 1; announce b; announce a; if (n < 1500) send this, tick; } } }
machine Y6 { var n: int; start state S { entry { var i: int; while (i < 200000) { i = i + 1; } } } }
test tY1z [main=Y1]: assert Hot in { Y1 }; test tY2z [main=Y2]: assert Hot in { Y2, Spin }; test tY3z [main=Y3]: assert Hot in { Y3 };
test tY4z [main=Y4]: assert Warm in { Y4 }; test tY5z [main=Y5]: assert Alt in { Y5 }; test tY6z [main=Y6]: { Y6 };
