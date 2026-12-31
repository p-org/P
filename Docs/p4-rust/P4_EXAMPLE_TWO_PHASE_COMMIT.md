# Two Phase Commit in P 4 syntax

**A preview: this does not compile yet.** It uses only syntax agreed in the review of 2026-12-30. The P 3 original is in `Tutorial/2_TwoPhaseCommit`.

## `p.toml`

```toml
[project]
name = "two_phase_commit"
```

## `src/Coordinator.p`

```
enum tTransStatus { SUCCESS, ERROR, TIMEOUT }

type tTrans = (key: string, val: int, transId: int);
type tWriteReq = (client: Client, trans: tTrans);
type tReadReq = (client: Client, key: string, transId: int);

// client and coordinator
event eWriteTransReq: tWriteReq;
event eWriteTransResp: (transId: int, status: tTransStatus);
event eReadTransReq: tReadReq;
event eReadTransResp: (transId: int, record: option[tTrans]);

// coordinator and participants
event eInformCoordinator: Coordinator;
event ePrepareReq: tTrans;
event ePrepareResp: (participant: Participant, transId: int, status: tTransStatus);
event eCommitTrans: int;
event eAbortTrans: int;

module TwoPhaseCommit = { Coordinator, Participant };

// Handles one write transaction at a time. Messages to it may arrive in any order.
machine Coordinator(participants: set[Participant]) {
  var current: tWriteReq;
  var seen: set[int];                  // transaction ids used so far
  var yesVotes: set[Participant];

  start state Init {
    entry {
      send all participants, eInformCoordinator, this;
      goto WaitForTransactions;
    }
  }

  state WaitForTransactions {
    on eWriteTransReq do (req) {
      if (req.trans.transId in seen) {
        send req.client, eWriteTransResp, (transId = req.trans.transId, status = TIMEOUT);
        return;
      }
      seen.add(req.trans.transId);
      current = req;
      yesVotes = {};
      send all participants, ePrepareReq, req.trans;
      goto WaitForPrepareResponses;
    }
    on eReadTransReq do forwardRead;
    ignore ePrepareResp;               // late votes for an earlier transaction
  }

  state WaitForPrepareResponses {
    defer eWriteTransReq;
    on eReadTransReq do forwardRead;

    on ePrepareResp do (resp) {
      if (resp.transId != current.trans.transId) { return; }
      if (resp.status == ERROR) {
        finish(ERROR);
        goto WaitForTransactions;
      }
      yesVotes.add(resp.participant);
      if (yesVotes == participants) {
        finish(SUCCESS);
        goto WaitForTransactions;
      }
    }

    fair action timeout {
      finish(TIMEOUT);
      goto WaitForTransactions;
    }
  }

  fun finish(status: tTransStatus) {
    var id = current.trans.transId;
    if (status == SUCCESS) {
      send all participants, eCommitTrans, id;
    } else {
      send all participants, eAbortTrans, id;
    }
    send current.client, eWriteTransResp, (transId = id, status = status);
  }

  fun forwardRead(req: tReadReq) {
    send choose(participants), eReadTransReq, req;
  }
}
```

## `src/Participant.p`

```
import std.{eShutDown};

// Talks to the coordinator over an ordered connection. In a bag, an abort could
// overtake the prepare before it, and the assertion below would fail.
machine Participant [buffer = perSender] {
  var kvStore: map[string, tTrans];
  var pending: map[int, tTrans];       // prepared, not yet committed or aborted
  var coordinator: Coordinator;

  start state Init {
    on eInformCoordinator goto WaitForRequests with (c) { coordinator = c; }
    defer eShutDown;
  }

  state WaitForRequests {
    on ePrepareReq do (t) {
      assert t.transId !in pending, f"duplicate transaction {t.transId}";
      pending[t.transId] = t;
      // accept only a newer transaction for the same key
      var isOld = t.key in kvStore && t.transId <= kvStore[t.key].transId;
      send coordinator, ePrepareResp,
        (participant = this, transId = t.transId, status = if (isOld) ERROR else SUCCESS);
    }

    on eCommitTrans do (id) {
      assert id in pending, f"commit for {id}, which is not pending";
      kvStore[pending[id].key] = pending[id];
      pending.remove(id);
    }

    on eAbortTrans do (id) {
      assert id in pending, f"abort for {id}, which is not pending";
      pending.remove(id);
    }

    on eReadTransReq do (req) {
      send req.client, eReadTransResp, (transId = req.transId, record = kvStore.get(req.key));
    }

    on eShutDown do { raise halt; }
  }
}
```

## `spec/Atomicity.p`

```
// A transaction is reported as committed only if every participant agreed.
spec Atomicity(numParticipants: int) observes ePrepareResp, eWriteTransResp {
  var yes: map[int, int];              // transaction id to number of votes
  var no: map[int, int];

  on ePrepareResp do (resp) {
    if (resp.status == SUCCESS) {
      yes[resp.transId] = yes.get(resp.transId, 0) + 1;
    } else {
      no[resp.transId] = no.get(resp.transId, 0) + 1;
    }
  }

  on eWriteTransResp do (resp) {
    switch (resp.status) {
      case SUCCESS {
        assert yes.get(resp.transId, 0) == numParticipants,
          f"{resp.transId} committed with {yes.get(resp.transId, 0)} yes votes";
      }
      case ERROR {
        assert no.get(resp.transId, 0) > 0, f"{resp.transId} failed without a no vote";
      }
      case TIMEOUT { }
    }
  }
}

// The same rule for the data itself: a participant stores only what everyone agreed to.
invariant storedOnlyIfAgreed:
  forall (p: Participant) :: forall (t in p.kvStore.values()) ::
    Atomicity.yes.get(t.transId, 0) == Atomicity.numParticipants;

// Some test must reach this, or `p check` fails.
reachable somethingCommits:
  exists (p: Participant) :: !p.kvStore.isEmpty();

// Every write request is eventually answered.
spec Progress observes eWriteTransReq, eWriteTransResp {
  var pending: int;

  start cold state AllAnswered {
    on eWriteTransReq goto Waiting with { pending += 1; }
  }

  hot state Waiting {
    on eWriteTransReq do { pending += 1; }
    on eWriteTransResp do {
      pending -= 1;
      if (pending == 0) { goto AllAnswered; }
    }
  }
}
```

## `test/Client.p`

```
// Issues n writes. After each successful one, it reads the key back.
machine Client(coordinator: Coordinator, n: int, id: int) {
  var issued: int;
  var current: tTrans;

  start state Writing {
    entry {
      if (issued == n) { goto Done; }
      issued += 1;
      current = (key = f"{choose(9)}", val = choose(9), transId = id * 100 + issued);
      send coordinator, eWriteTransReq, (client = this, trans = current);
    }
    on eWriteTransResp do (resp) {
      if (resp.status == SUCCESS) { goto Reading; }
      goto Writing;
    }
    ignore eReadTransResp;             // a late answer to an earlier read
  }

  state Reading {
    entry {
      send coordinator, eReadTransReq,
        (client = this, key = current.key, transId = current.transId);
    }
    on eReadTransResp do (resp) {
      if (resp.transId != current.transId) { return; }
      // another client may have replaced the value since, but only with a newer one
      assert resp.record != none, f"nothing stored for {current.key}";
      assert resp.record.value().transId >= current.transId, f"old value for {current.key}";
      goto Writing;
    }
    fair action giveUp { goto Writing; }   // the participant may have failed
  }

  state Done { ignore eReadTransResp; }
}
```

## `test/Tests.p`

```
import std.{FailureInjector};

machine TestDriver(numClients: int, numParticipants: int, numTrans: int, numFailures: int) {
  entry {
    var participants: set[Participant];
    for (i in 0 ..< numParticipants) { participants.add(new Participant()); }

    var coordinator = new Coordinator(participants);
    for (i in 0 ..< numClients) {
      new Client(coordinator = coordinator, n = numTrans, id = i + 1);
    }

    if (numFailures > 0) {
      new FailureInjector(nodes = participants, nFailures = numFailures);
    }
  }
}

module System = union TwoPhaseCommit, { Client }, FailureInjector;

test tcSingleClient {
  system System;
  main TestDriver(numClients = 1, numParticipants = 3, numTrans = 2, numFailures = 0);
  check Atomicity(3), Progress, storedOnlyIfAgreed;
}

test tcParametric(clients: int in [2, 3], participants: int in [3, 4, 5],
                  trans: int in [1, 2], failures: int in [0, 1])
  where participants > clients && failures < participants / 2
  cover 2
{
  system System;
  main TestDriver(numClients = clients, numParticipants = participants,
                  numTrans = trans, numFailures = failures);
  check Atomicity(participants), Progress, storedOnlyIfAgreed;
}
```

## What differs from the original, besides syntax

- **The participant needs `[buffer = perSender]`.** With the new default, a bag, an abort can overtake its prepare. The original asserts that this never happens.
- **`Progress` counts the open requests.** This works because the clients send finitely many. With clients that never stop, the count may never reach 0 although every request is answered.
- **Timeouts are `fair action`s**, so there is no `Timer` machine to start, cancel or ignore.
- **The client waits for its read in a state, not in `receive`,** and may give up. In the original it waits forever if the chosen participant has failed.
- **The client accepts a newer value than its own.** The original's check is wrong with two clients that write the same key. The tutorial leaves both of these client problems in on purpose, as exercises.
- **Two mistakes fixed:** the original never adds to `seenTransIds`, so its duplicate check does nothing, and its client issues `N + 1` transactions instead of `N`.
- **Transaction ids of one client now go up.** In the original they go down, so a participant rejects a client's second write to the same key.
- **`union`, not `compose`:** the client and the coordinator both send `eReadTransReq`.

## How it was checked

An equivalent model was written in today's P. It creates a small machine for each message, so messages overtake each other as in a bag, and participants still receive the coordinator's messages in order. Timeouts are messages that can arrive at any moment. It uses 2 keys and 2 values, not 10.

| Test | Result |
|---|---|
| 1 client, 2 participants, 1 transaction, exhaustive | Passes; all 15,405 states explored |
| 1 client, 3 participants, 2 transactions | Passes 10,000 random runs |
| 2 clients, 3 participants, 2 transactions each | Passes 10,000 random runs |
| The same, with one participant failing | Passes 10,000 random runs |
| Participants use a bag too | Fails: abort for a non-pending transaction |
| Commit one vote too early | Found |
| Client does not check which read an answer belongs to | Found |
| No timeout in the coordinator, one participant failing | Found (liveness) |
| Client never gives up on a read, one participant failing | **Not found**: no spec covers reads, and a machine that waits in an ordinary state is not a deadlock |

Commits, rejections and reads of a newer value were each seen to happen. The new syntax itself, including the invariant as written, has not been run, because no tool accepts it yet.
