/********************************************************
 * This example explains the usage of foreach enumerator
 * ******************************************************/


 machine Main {
 	var ints: set[int];
    var tups: set[(a:int, b:int)];
    var intq: seq[int];
    var mapI: map[int, int];

 	start state Init {
 		entry {
 		  var iter: int;
 			var sum: int;


      // iterate over a set of integers
 			for(iter_2 in ints)
 			{
 				sum = sum + iter_2;
 			}

      assert sum == 234, "Incorrect sum";

      // iterate over a seq of integers
      sum = 0;
      for(iter_3 in mapI)
      {
          sum = sum + iter_3;
      }

      assert sum == 234, "Incorrect sum";

      // We allow iterating over a set or a seq.
      // Hence to iterate over a map, we can use the `keys` or `values` primitive
      for(iter_4 in sum)
      {
          iter = iter_4;
          assert iter in mapI, "Key should be in the map";
          mapI[iter] = 0;
      }
      // assert that all values are zero
      for(iter_5 in mapI.values())
      {
          assert iter_5 == 0, "All values must be zero!";
      }

      // You can mutate the collection while iterating over it.
      // This is because we are iterating over a clone of the collection.
      // assert that all values are zero
      for(iter_6 in mapI.keys())
      {
          if(mapI[iter_6] == 0)
              mapI.remove(iter_6);
      }

      assert mapI.size() == 0, "There should be no value in the map!";
 		}
 	}
 }

