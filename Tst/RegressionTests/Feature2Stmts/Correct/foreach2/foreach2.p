/********************
 * This example explains the usage of foreach iterator with continue
 * ******************/


 machine Main {
 	var ss: set[int];

 	start state Init {
 		entry {
 			var sum: int;
 			ss.add(100);
 			ss.add(134);
 			ss.add(245);

 			for(iter in ss)
 			{
 			    print f"Iter = {iter}, Sum = {sum}";
 			    assert sum <= 345, "Incorrect sum inside loop";
 				if (iter == 134) {
 				    continue;
 				}
 				sum = sum + iter;
 			}

            print f"Final Sum = {sum}";
 			assert sum == 345, "Incorrect sum outside loop";
 		}
 	}
 }

