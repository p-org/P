/*****************************************************************************************
The client machine below implements the client of the two-phase-commit transaction service.
Each client issues N non-deterministic write-transactions,
if the transaction succeeds then it performs a read-transaction on the same key and asserts the value.
******************************************************************************************/
machine Client(coordinator: Coordinator, n: int, id: int, chooseFrom: int) [buffer = queue] {
  // current transaction issued by the client
  var currTransaction : tTrans;
  // number of transactions to be issued
  var N: int;
  // number of data choices to choose from
  var allKeys: seq[string];

  start state Init {
    entry {
      var i: int;
      N = n;

      while(i < chooseFrom) {
        allKeys.insert(i, f"{i}");
        i = i + 1;
      }

      goto SendWriteTransaction;
    }
  }

  state SendWriteTransaction {
    entry {
      currTransaction = ChooseRandomTransaction(id * 100 + N /* hack for creating unique transaction id*/);
      send coordinator, eWriteTransReq, (client = this, trans = currTransaction);
    }
    on eWriteTransResp goto ConfirmTransaction;
  }

  state ConfirmTransaction {
    entry (writeResp: tWriteTransResp) {
      // assert that if write transaction was successful then value read is the value written.
      if(writeResp.status == SUCCESS)
      {
        send coordinator, eReadTransReq, (client= this, key = currTransaction.key);
        // await response from the participant
        receive {
          case eReadTransResp (readResp: tReadTransResp) {
            assert readResp.key == currTransaction.key && readResp.val == currTransaction.val,
              f"Record read is not same as what was written by the client:: read - {readResp.val}, written - {currTransaction.val}";
          }
        }
      }
      // has more work to do?
      if(N > 0)
      {
        N = N - 1;
        goto SendWriteTransaction;
      }
    }
  }


  /*  This is an external function (implemented in C#) to randomly choose transaction values
  In P, function declarations without body are considered as foreign functions. */
  fun ChooseRandomTransaction(uniqueId: int): tTrans {
      return (key = choose(allKeys), val = choose(chooseFrom - 1), transId = uniqueId);
  }

}

// two phase commit client module
module TwoPCClient = { Client };
