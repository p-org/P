const g1: int;

machine Main {
	var M: machine;
	start state Init {
		entry {
			print f"global variable g1 = {g1}";
		}
	}
}


test TWise0CoverageTest(g1_value: int in [1, 2]) cover 0 {
  system {Main};
  main Main;
  define g1 = g1_value;
}