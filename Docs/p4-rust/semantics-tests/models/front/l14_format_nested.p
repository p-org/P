machine Main { start state S { entry { var s: seq[string]; var m: map[int,(a:int,b:string)]; s += (0,"x"); m[1] = (a=1,b="q"); assert false, format("{0} {1} {{x}} {2} {3}", s, m, this, format("{0}", "i{n}")); } } }
test tc [main=Main]: {Main};
