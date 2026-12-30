//@ verify: incomplete
//@ check: skip
// An 'announce' in a loop is not supported with specs, and is reported.
event e1;

machine Main { start state S { entry { var i: int; var q: seq[int]; foreach (i in q) { announce e1; } } ignore e1; } }
spec W observes e1 { var n: int; start state S { on e1 do { n = n + 1; assert n < 2; } } }
