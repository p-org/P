// P semantics XYZ: one machine, "halt" is raised and unhandled

event E2;
event E1;

machine Main [buffer = queue] {
    var XYZ: bool;  //init with "false"
    start state Real1_Init {
        entry {
		    send this, E1;
			raise halt;
        }
		on E1 goto Real1_S1;
        on E2 do Action2;
        exit {  send this, E2; }   //machine Real1 is halted after sending E2
	}
	state Real1_S1 {
		entry {
			XYZ = true;
		}
    }
	fun Action2() {
		assert(XYZ == false);  //unreachable
    }
}
