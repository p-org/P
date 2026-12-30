event ePriv: int; event eOut: machine; event eGo: machine;
machine Srv receives eGo; sends ePriv, eOut; { var h: H;
  start state S { entry { h = new H(); send h, ePriv, 1; } on eGo do (c: machine) { send c, eOut, h as machine; } } }
machine H receives ePriv; sends ePriv; { start state S { on ePriv do (x: int) { assert x == 1, "private event sent from outside the module"; } } }
machine Main receives eOut; sends eGo; { start state S { entry { var s: Srv; s = new Srv(); send s, eGo, this as machine; }
   on eOut do (m: machine) { go(m, ePriv); } }
   fun go(t: machine, ev: event) { send t, ev, 99; } }
module M1 = hidee ePriv in {Srv, H};
test tc [main=Main]: compose M1, {Main};
test tcU [main=Main]: union M1, {Main};
