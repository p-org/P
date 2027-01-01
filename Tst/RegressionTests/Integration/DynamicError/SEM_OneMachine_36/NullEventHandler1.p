// P semantics XYZ, one machine: "null" handler semantics
// XYZing that null handler is enabled in the simplest case

event E1;
event unit;

machine Main [buffer = queue] {
    var XYZ: bool;  //init with "false"
    start state Real1_Init {
        entry {
			raise unit;
        }
		on unit do { send this, E1; }
        on E1 do Action2;
        on idle goto Real1_S2;
        exit {   }
	}
	
	state Real1_S2 {
		entry { assert(XYZ == false);}  //reachable
	}
	fun Action2() {
		XYZ = true;
		assert(XYZ == true);  //reachable
    }
	
}
