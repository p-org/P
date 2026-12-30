event ePriv: int; event eGo: int;
machine Srv { var h: H; start state S { entry { h = new H(); send h, ePriv, 1; } } }
machine H { start state S { on ePriv do (x: int) { } } }
machine Main { start state S { entry { new Srv(); } } }
test tc [main=Main]: hidee ePriv in {Main, Srv, H};
