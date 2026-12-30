machine Main { var s: set[string]; var t: map[any,int]; start state S { entry { s += ("b"); s += ("a"); s += ("c"); t[1] = 1; assert false, format("{0} {1}", s, s[0]); } } }
test tc [main=Main]: {Main};
