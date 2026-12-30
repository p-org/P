event e1: int; event eGo;
machine A receives e1; sends e1; { start state S { ignore e1; } }
machine B receives e1; sends e1; { start state S { entry { new A(); } ignore e1; } }
machine Main receives eGo; sends e1, eGo; { start state S { entry { new C(); } ignore eGo; } }
machine C receives eGo; sends eGo; { start state S { entry { new A(); } ignore eGo; } }
module M1 = hidee e1 in {C, A};
test tcCompose [main=Main]: compose M1, {Main};
test tcUnion [main=Main]: union M1, {Main};
