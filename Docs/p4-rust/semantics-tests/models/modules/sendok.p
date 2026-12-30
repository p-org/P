event e1; event e2;
machine Srv { start state S { on e1 do {} on e2 do {} } }
machine Main sends e1; { start state S { entry { var s: Srv; s = new Srv(); go(s, e2); } }
  fun go(t: machine, ev: event) { send t, ev; } }
test tc [main=Main]: {Main, Srv};
