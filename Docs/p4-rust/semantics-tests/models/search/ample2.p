event eGo;
machine W { start state Poll { entry { if ($) goto Poll; else goto Poll2; } } state Poll2 { entry { if ($) goto Poll; else goto Poll2; } } }
machine Main { start state S { entry { new W(); send this, eGo; } on eGo do { assert false, "main bug"; } } }
test tc [main=Main]: { Main, W };
