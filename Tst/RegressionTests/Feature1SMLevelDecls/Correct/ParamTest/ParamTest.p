const g1: int;
const g2: int;
const g3: int;
const g4: int;
const g5: bool;

machine Main {
		var M: machine;
		start state Init {
				entry {
						print f"global variable g1 = {g1}";
						print f"global variable g2 = {g2}";
						print f"global variable g3 = {g3}";
						print f"global variable g4 = {g4}";
						print f"global variable g5 = {g5}";
				}
		}
}


test BasicNonParametricTest {
  system {Main};
  main Main;
}

test FullCartesianProductParametricTest(g1_value: int in [-1, 2, 5], g2_value: int in [3, 4], g3_value: int in [5, 6], g4_value: int in [7, 8], g5_value: bool in [true, false]) {
  system {Main};
  main Main;
  define g1 = g1_value;
  define g2 = g2_value;
  define g3 = g3_value;
  define g4 = g4_value;
  define g5 = g5_value;
}

test ParametricTestWithAssumption(g1_value: int in [1, -2], g2_value: int in [3, 4, 2], g3_value: int in [5, 6], g4_value: int in [7, 8], g5_value: bool in [true, false]) where g1_value + g2_value < g3_value + g4_value {
  system {Main};
  main Main;
  define g1 = g1_value;
  define g2 = g2_value;
  define g3 = g3_value;
  define g4 = g4_value;
  define g5 = g5_value;
}

const b1: bool;

test ParametricTestWithBoolAssumption(g1_value: int in [1, 2], g2_value: int in [-3, 4], g3_value: int in [5, 6], g4_value: int in [7, 8], b1_value: bool in [true, false], g5_value: bool in [true, false]) where b1_value == (g1_value + g2_value > g3_value + g4_value) {
  system {Main};
  main Main;
  define g1 = g1_value;
  define g2 = g2_value;
  define g3 = g3_value;
  define g4 = g4_value;
  define b1 = b1_value;
  define g5 = g5_value;
}

test TWise1CoverageTest(g1_value: int in [1, 2], g2_value: int in [3, -4], g3_value: int in [5, 3, 20], g4_value: int in [7, 8], b1_value: bool in [true, false], g5_value: bool in [true, false]) cover 1 {
  system {Main};
  main Main;
  define g1 = g1_value;
  define g2 = g2_value;
  define g3 = g3_value;
  define g4 = g4_value;
  define b1 = b1_value;
  define g5 = g5_value;
}

test TWise2CoverageTest(g1_value: int in [1, 2], g2_value: int in [3, 4], g3_value: int in [-5, 6], g4_value: int in [7, 8, 10], b1_value: bool in [true, false], g5_value: bool in [true, false]) cover 2 {
  system {Main};
  main Main;
  define g1 = g1_value;
  define g2 = g2_value;
  define g3 = g3_value;
  define g4 = g4_value;
  define b1 = b1_value;
  define g5 = g5_value;
}

test TWise3CoverageTest(g1_value: int in [1, 2], g2_value: int in [3, 4], g3_value: int in [5, -6], g4_value: int in [7, 8], b1_value: bool in [true, false], g5_value: bool in [true, false]) cover 3 {
  system {Main};
  main Main;
  define g1 = g1_value;
  define g2 = g2_value;
  define g3 = g3_value;
  define g4 = g4_value;
  define b1 = b1_value;
  define g5 = g5_value;
}