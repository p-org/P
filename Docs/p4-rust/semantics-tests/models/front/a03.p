machine Main { start state S { entry {
 var p: bool; var q: bool;
 assert (false ==> false ==> false) == ((false ==> false) ==> false), "assoc-left";
 assert false, format("{0} {1} {2}", (false ==> false ==> false), (true ==> false <==> false), (false <==> false <==> false));
} } }
test tc [main=Main]: {Main};
