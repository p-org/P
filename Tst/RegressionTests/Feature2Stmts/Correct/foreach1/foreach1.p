/********************
 * This example explains the usage of foreach iterator
 * ******************/


 machine Main {
 	var ss: set[int];

 	start state Init {
 		entry {
 			var sum: int;
 			ss.add(100);
 			ss.add(134);

 			for(iter in ss)
 			{
 				sum = sum + iter;
 			}

 			assert sum == 234, "Incorrect sum";
 		}
 	}
 }

