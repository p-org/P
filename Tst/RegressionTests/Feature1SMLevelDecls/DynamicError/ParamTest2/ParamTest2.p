const g1: int;
const g2: int;


machine Main {
	var M: machine;
	start state Init {
		entry {
			print f"global variable g1 = {g1}";
      print f"global variable g2 = {g2}";
			assert g1 != -1 && g2 != 3 ;
		}
	}
}


test TestParam(g1_value: int in [-1], g2_value: int in [3]) {
  system {Main};
  main Main;
  define g1 = g1_value;
  define g2 = g2_value;
}