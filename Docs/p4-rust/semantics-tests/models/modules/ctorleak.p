event ePriv: int; event eGo;
machine Srv receives eGo; sends ePriv; { var h: H;
  start state S { entry { h = new H(); send h, ePriv, 1; new Cl(h as machine); } ignore eGo; } }
machine H receives ePriv; sends ePriv; { start state S { on ePriv do (x: int) { assert x == 1, "private event sent from outside the module"; } } }
machine Cl receives eGo; sends eGo; { start state S { entry (m: machine) { go(m, ePriv); } } fun go(t: machine, ev: event) { send t, ev, 99; } }
machine Main receives eGo; sends eGo; { start state S { entry { new Srv(); } } }
module M1 = hidee ePriv in {Srv, H};
test tc [main=Main]: union M1, {Cl}, {Main};
