event eV; event eHi: machine;
machine W { start state S { entry (m: machine) { send m, eHi, this; } } }
machine Main { var s: set[machine]; var first: machine; start state S { entry { new W(this); new W(this); }
  on eHi do (m: machine) { var x: machine; if (first == default(machine)) first = m; s += (m); if (sizeof(s) == 2) { foreach (x in s) { assert x == first, "set order"; return; } } } } }
test tc [main=Main]: { Main, W };
