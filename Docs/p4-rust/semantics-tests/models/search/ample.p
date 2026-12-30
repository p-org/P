machine W { start state S { entry { if ($) goto T; else goto S; } } state T { entry { if ($) goto S; else goto T; } } }
machine Main { start state S { entry { var x: int; new W(); x = choose(1); assert x == 0, "main bug"; } } }
test tc [main=Main]: { Main, W };
