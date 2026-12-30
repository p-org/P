event eLeader: (term: int, node: machine); event eT: int; event eDef;
spec OneLeader observes eLeader { var seen: map[int, machine]; start state S { on eLeader do (x: (term: int, node: machine)) { assert !(x.term in seen) || seen[x.term] == x.node, "two leaders"; seen[x.term] = x.node; } } }
machine A { start state S { entry { announce eLeader, (term = 1, node = this); } } }
machine B { start state S { entry { announce eLeader, (term = 1, node = this); } } }
machine L { start state S { entry { raise eDef; } defer eDef; on eT do { goto X; } } state X { on eDef do { assert false, "raised deferred event delivered later"; } } }
machine Main { start state S { entry { new A(); new B(); } } }
machine Main2 { start state S { entry { var l: machine; l = new L(); send l, eT, 0; } } }
module MA = { A }; module MB = { B };
test tcScoped [main=Main]: (union (assert OneLeader in MA), MB, { Main });
test tcAll [main=Main]: assert OneLeader in (union MA, MB, { Main });
test tcRaise [main=Main2]: { Main2, L };
