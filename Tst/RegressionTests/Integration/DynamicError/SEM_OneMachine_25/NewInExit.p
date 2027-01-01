// P semantics XYZ: one machine, "new" in exit function
event E1;
event E2;
event E3;
event E4;
event unit;

machine Main [buffer = queue] {
    var ghost_machine: machine;
    var XYZ: bool;
    start state Real_Init {
        entry {			
            raise E2;	
        }
        on E2 goto Real_S1; //exit actions are performed before transition to Real_S1
        exit {
			XYZ = true;
			ghost_machine = new Ghost(this);
        }
    }

    state Real_S1 {

		entry {
			assert(XYZ == true);  //holds
			send ghost_machine, E1;
		}
    }

}

machine Ghost(real_machine: machine) [buffer = queue] {
    start state Ghost_Init {
        entry {
        }
        on E1 do {assert(false); }
    }
}
