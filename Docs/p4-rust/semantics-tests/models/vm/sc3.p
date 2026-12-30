event e; event idle; event got; event z;
machine I { start state S { on null do { announce idle; } on e do { announce got; raise halt; } } }
spec IdleSp observes e, z, idle, got { start state S { ignore idle, z; on e goto Sent; } state Sent { ignore idle; on z goto Z; on got goto D; } state Z { on idle do { assert false, "e z idle got"; } on got goto D; } state D { ignore idle, e, got, z; } }
machine U16 { start state S { entry { send new I(), e; announce z; } } }
test tU16z [main=U16]: assert IdleSp in { U16, I };
