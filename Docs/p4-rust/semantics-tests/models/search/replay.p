machine Main { start state S { entry { var i: int; i = 0; while (i < 6) { if (!$) return; i = i + 1; } assert false, "six trues"; } } }
test tc [main=Main]: { Main };
