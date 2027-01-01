const g1: int;

machine Main {
	var M: machine;
	start state Init {
		entry {
			print f"global variable g1 = {g1}";
		}
	}
}

test Test1(g1_value: int in [2, 2]) {
  system {Main};
  main Main;
  define g1 = g1_value;
}

