event S;
machine Main { start state S { entry { send this, S; } on S goto T; } state T { entry { assert false, "T"; } } }
test tc [main=Main]: {Main};
