// Single-decree Paxos, with a proof that at most one value is chosen.
//
// Each proposer runs one round, under a proposal id of its own. Messages can overtake each other.

// ---- Types and events ----

// `id == 0` means that nothing has been accepted yet. Proposal ids are positive.
type tProposal = (id: int, value: int);
type tPrepareReq = (proposalId: int, proposer: Proposer);
type tPromiseResp = (proposalId: int, acceptedId: int, acceptedValue: int, acceptor: Acceptor);
type tAcceptReq = (proposalId: int, value: int, proposer: Proposer);
type tAcceptedResp = (proposalId: int, value: int, acceptor: Acceptor);

// Phase 1: Prepare/Promise
event ePrepare: tPrepareReq;
event ePromise: tPromiseResp;
event eReject: (proposalId: int, acceptor: Acceptor);

// Phase 2: Accept/Accepted
event eAccept: tAcceptReq;
event eAccepted: tAcceptedResp;

// Learning and coordination
event eChosen: (value: int, proposalId: int, proposer: Proposer);
event ePropose: (value: int);

// ---- System configuration ----

pure proposers(): set[machine];
pure acceptors(): set[machine];
pure learners(): set[machine];
pure isQuorum(s: set[machine]): bool;
pure proposalId(p: machine): int;
// The value that a proposer would like to have chosen.
pure inputValue(p: machine): int;

init-condition forall (m: machine) :: m in proposers() == m is Proposer;
init-condition forall (m: machine) :: m in acceptors() == m is Acceptor;
init-condition forall (m: machine) :: m in learners() == m is Learner;

init-condition forall (p: Proposer) :: proposalId(p) > 0;
init-condition forall (p1: Proposer, p2: Proposer) :: proposalId(p1) == proposalId(p2) ==> p1 == p2;

// Any two quorums share an acceptor.
init-condition forall (q1: set[machine], q2: set[machine]) ::
    isQuorum(q1) && isQuorum(q2) ==> exists (a: Acceptor) :: a in q1 && a in q2;

// How the machines start.
init-condition forall (p: Proposer) ::
    p.promiseSet == default(set[machine]) && p.acceptSet == default(set[machine]) && p.highestAcceptedId == 0;
init-condition forall (a: Acceptor) ::
    a.highestPrepare == 0 && a.acceptedProposal.id == 0 && a.acceptedIds == default(set[int]);
init-condition forall (l: Learner) :: !l.learned;

// ---- Machines ----

machine Proposer {
    var proposedValue: int;
    var promiseSet: set[machine];
    var acceptSet: set[machine];
    var highestAcceptedId: int;
    var highestAcceptedValue: int;

    start state Idle {
        entry {
            send this, ePropose, (value = inputValue(this),);
        }
        on ePropose do (payload: (value: int)) {
            var a: machine;
            proposedValue = payload.value;

            // Phase 1: send prepare to all acceptors
            foreach (a in acceptors())
                invariant forall new (e: event) :: e is ePrepare;
                invariant forall new (e: ePrepare) :: e.proposalId == proposalId(this) && e.proposer == this;
                invariant forall new (e: event) :: forall (m: machine) :: e targets m ==> m in acceptors();
            {
                send a, ePrepare, (proposalId = proposalId(this), proposer = this);
            }
            goto Preparing;
        }
        ignore ePromise, eReject, eAccepted, eChosen;
    }

    state Preparing {
        on ePromise do (resp: tPromiseResp) {
            var a: machine;
            promiseSet += (resp.acceptor);

            // Track the highest accepted proposal
            if (resp.acceptedId > highestAcceptedId) {
                highestAcceptedId = resp.acceptedId;
                highestAcceptedValue = resp.acceptedValue;
            }

            // With promises from a quorum, move to phase 2
            if (isQuorum(promiseSet)) {
                if (highestAcceptedId > 0) {
                    proposedValue = highestAcceptedValue;
                }

                // Phase 2: send accept to all acceptors
                foreach (a in acceptors())
                    invariant forall new (e: event) :: e is eAccept;
                    invariant forall new (e: eAccept) :: e.proposalId == proposalId(this) && e.value == proposedValue && e.proposer == this;
                    invariant forall new (e: event) :: forall (m: machine) :: e targets m ==> m in acceptors();
                {
                    send a, eAccept, (proposalId = proposalId(this), value = proposedValue, proposer = this);
                }
                goto Proposing;
            }
        }

        on eReject do (resp: (proposalId: int, acceptor: Acceptor)) {
            goto Done;
        }

        ignore eAccepted, eChosen, ePropose;
    }

    state Proposing {
        on eAccepted do (resp: tAcceptedResp) {
            var l: machine;
            acceptSet += (resp.acceptor);

            // Once a quorum has accepted, tell the learners
            if (isQuorum(acceptSet)) {
                foreach (l in learners())
                    invariant forall new (e: event) :: e is eChosen;
                    invariant forall new (e: eChosen) :: e.value == proposedValue && e.proposalId == proposalId(this) && e.proposer == this;
                    invariant forall new (e: event) :: forall (m: machine) :: e targets m ==> m in learners();
                {
                    send l, eChosen, (value = proposedValue, proposalId = proposalId(this), proposer = this);
                }
                goto Chosen;
            }
        }

        ignore ePromise, eReject, ePropose;
    }

    state Chosen {
        ignore ePromise, eReject, eAccepted, eChosen, ePropose;
    }

    state Done {
        ignore ePromise, eReject, eAccepted, eChosen, ePropose;
    }
}

machine Acceptor {
    var highestPrepare: int;
    var acceptedProposal: tProposal;
    // The id of every proposal this acceptor has accepted. Only the proof uses it.
    ghost var acceptedIds: set[int];

    start state Waiting {
        on ePrepare do (req: tPrepareReq) {
            if (req.proposalId > highestPrepare) {
                highestPrepare = req.proposalId;
                send req.proposer, ePromise, (
                    proposalId = req.proposalId,
                    acceptedId = acceptedProposal.id,
                    acceptedValue = acceptedProposal.value,
                    acceptor = this
                );
            } else {
                send req.proposer, eReject, (proposalId = req.proposalId, acceptor = this);
            }
        }

        on eAccept do (req: tAcceptReq) {
            if (req.proposalId >= highestPrepare) {
                // Accepting is also a promise. Without this line a late `eAccept` with a lower id
                // could replace a value that is already chosen.
                highestPrepare = req.proposalId;
                acceptedProposal = (id = req.proposalId, value = req.value);
                acceptedIds += (req.proposalId);
                send req.proposer, eAccepted, (
                    proposalId = req.proposalId,
                    value = req.value,
                    acceptor = this
                );
            }
        }

        ignore eChosen, ePropose;
    }
}

machine Learner {
    var learned: bool;
    var chosenValue: int;

    start state Learning {
        on eChosen do (payload: (value: int, proposalId: int, proposer: Proposer)) {
            learned = true;
            chosenValue = payload.value;
            goto Learned;
        }

        ignore ePrepare, ePromise, eReject, eAccept, eAccepted;
    }

    state Learned {
        ignore ePrepare, ePromise, eReject, eAccept, eAccepted, eChosen;
    }
}

// ---- Configuration and message routing ----

Lemma system_config {
    invariant proposer_set: forall (m: machine) :: m in proposers() == m is Proposer;
    invariant acceptor_set: forall (m: machine) :: m in acceptors() == m is Acceptor;
    invariant learner_set: forall (m: machine) :: m in learners() == m is Learner;
}

Lemma ids {
    invariant ids_positive: forall (p: Proposer) :: proposalId(p) > 0;
    invariant ids_unique:
        forall (p1: Proposer, p2: Proposer) :: proposalId(p1) == proposalId(p2) ==> p1 == p2;
}

Lemma quorums {
    invariant quorum_intersection: forall (q1: set[machine], q2: set[machine]) ::
        isQuorum(q1) && isQuorum(q2) ==> exists (a: Acceptor) :: a in q1 && a in q2;
}

Lemma routing {
    invariant propose_target: forall (e: ePropose, m: machine) :: e targets m ==> m is Proposer;
    invariant prepare_target: forall (e: ePrepare, m: machine) :: e targets m ==> m is Acceptor;
    invariant accept_target: forall (e: eAccept, m: machine) :: e targets m ==> m is Acceptor;
    invariant chosen_target: forall (e: eChosen, m: machine) :: e targets m ==> m is Learner;

    // Requests carry the id of their sender.
    invariant prepare_id:
        forall (e: ePrepare) :: e.proposer is Proposer && e.proposalId == proposalId(e.proposer);
    invariant accept_id:
        forall (e: eAccept) :: e.proposer is Proposer && e.proposalId == proposalId(e.proposer);
    invariant chosen_id:
        forall (e: eChosen) :: e.proposer is Proposer && e.proposalId == proposalId(e.proposer);

    // Answers go to the proposer with that id.
    invariant promise_target: forall (e: ePromise, m: machine) :: e targets m ==>
        m is Proposer && e.proposalId == proposalId(m);
    invariant reject_target: forall (e: eReject, m: machine) :: e targets m ==> m is Proposer;
    invariant accepted_target: forall (e: eAccepted, m: machine) :: e targets m ==>
        m is Proposer && e.proposalId == proposalId(m);
    invariant promise_from: forall (e: ePromise) :: e.acceptor is Acceptor;
    invariant accepted_from: forall (e: eAccepted) :: e.acceptor is Acceptor;
}

// ---- Proposals ----

Lemma proposals {
    // A proposer sends one value, and keeps it.
    invariant accept_value: forall (e: eAccept) :: e.value == e.proposer.proposedValue;
    invariant proposed_highest: forall (p: Proposer) ::
        (p is Proposing || p is Chosen) && p.highestAcceptedId > 0 ==> p.proposedValue == p.highestAcceptedValue;
    invariant accept_state:
        forall (e: eAccept) :: e.proposer is Proposing || e.proposer is Chosen;
}

// ---- Acceptors ----

Lemma acceptor_order {
    // An acceptor never goes back to a lower id.
    invariant latest_is_highest:
        forall (a: Acceptor, i: int) :: i in a.acceptedIds ==> i <= a.acceptedProposal.id;
    invariant latest_below_promise: forall (a: Acceptor) ::
        0 <= a.acceptedProposal.id && a.acceptedProposal.id <= a.highestPrepare;
}

Lemma recorded {
    invariant answer_is_recorded: forall (e: eAccepted) :: e.proposalId in e.acceptor.acceptedIds;
}

Lemma promise_order {
    invariant promise_kept: forall (e: ePromise) :: e.proposalId <= e.acceptor.highestPrepare;
    invariant promise_reports_lower:
        forall (e: ePromise) :: 0 <= e.acceptedId && e.acceptedId < e.proposalId;
    // A promise reports the highest id below its own that its acceptor will ever accept under.
    invariant promise_reports_highest: forall (e: ePromise, i: int) ::
        i in e.acceptor.acceptedIds && i < e.proposalId ==> i <= e.acceptedId;
}

// ---- What a proposer knows from the promises it has collected ----

Lemma collected {
    invariant promised: forall (p: Proposer, a: Acceptor) ::
        a in p.promiseSet ==> proposalId(p) <= a.highestPrepare;
    invariant highest_is_lower: forall (p: Proposer) ::
        0 <= p.highestAcceptedId && p.highestAcceptedId < proposalId(p);
    invariant highest_is_highest: forall (p: Proposer, a: Acceptor, i: int) ::
        a in p.promiseSet && i in a.acceptedIds && i < proposalId(p) ==>
            i <= p.highestAcceptedId;
}

// ---- The heart of Paxos ----

// Take a proposer and one with a lower id, `low`. Once the first has promises from a quorum, either
// both propose the same value, or `low` can no longer get its value chosen: every quorum has an
// acceptor that has moved past its id without accepting from it. There are two cases.

// 1. `low` is above every proposal that the promises report. Every quorum shares an acceptor with
//    the promises (`overlap`). That acceptor has promised (`promised`), and it has not accepted from
//    `low` (`highest_is_highest`).
// 2. `low` is not above the highest reported proposal. Then what was true of that one is still true,
//    which the three lemmas below say of what an acceptor accepted last, of what a promise
//    reports, and of the highest proposal a proposer has heard of.

Lemma overlap {
    invariant quorum_meets_promises: forall (p: Proposer, q: set[machine]) ::
        (p is Proposing || p is Chosen) && isQuorum(q) ==>
            exists (a: Acceptor) :: a in q && a in p.promiseSet;
}

Lemma safe_latest {
    invariant latest_is_safe: forall (b: Acceptor, low: Proposer, q: set[machine]) ::
        isQuorum(q) && proposalId(low) <= b.acceptedProposal.id ==>
            ((low is Proposing || low is Chosen) && low.proposedValue == b.acceptedProposal.value)
            || exists (a: Acceptor) :: a in q && proposalId(low) < a.highestPrepare
                && !(proposalId(low) in a.acceptedIds);
}

Lemma safe_promises {
    invariant reported_is_safe: forall (e: ePromise, low: Proposer, q: set[machine]) ::
        isQuorum(q) && proposalId(low) <= e.acceptedId ==>
            ((low is Proposing || low is Chosen) && low.proposedValue == e.acceptedValue)
            || exists (a: Acceptor) :: a in q && proposalId(low) < a.highestPrepare
                && !(proposalId(low) in a.acceptedIds);
}

Lemma safe_highest {
    invariant highest_is_safe: forall (p: Proposer, low: Proposer, q: set[machine]) ::
        isQuorum(q) && proposalId(low) <= p.highestAcceptedId ==>
            ((low is Proposing || low is Chosen) && low.proposedValue == p.highestAcceptedValue)
            || exists (a: Acceptor) :: a in q && proposalId(low) < a.highestPrepare
                && !(proposalId(low) in a.acceptedIds);
}

Lemma choices {
    invariant counted: forall (p: Proposer, a: Acceptor) ::
        a in p.acceptSet ==> proposalId(p) in a.acceptedIds;
    invariant count_state: forall (p: Proposer) ::
        p is Idle || p is Preparing ==> p.acceptSet == default(set[machine]);
    invariant chosen_by_quorum: forall (e: eChosen) ::
        isQuorum(e.proposer.acceptSet) && e.proposer is Chosen && e.value == e.proposer.proposedValue;
}

// ---- At most one value is chosen ----

Theorem unique_chosen_value {
    invariant one_value: forall (e1: eChosen, e2: eChosen) :: e1.value == e2.value;
}

Theorem learners_agree {
    invariant learned_was_chosen: forall (l: Learner) :: l.learned ==>
        exists (e: eChosen) :: e.value == l.chosenValue;
    invariant same_learned_value: forall (l1: Learner, l2: Learner) ::
        l1.learned && l2.learned ==> l1.chosenValue == l2.chosenValue;
}

Proof PaxosSafety {
    prove system_config;
    prove ids;
    prove quorums;
    prove routing using system_config;
    prove proposals using ids, routing;
    prove acceptor_order using ids, routing;
    prove recorded using routing;
    prove promise_order using ids, routing, acceptor_order;
    prove collected using ids, routing, acceptor_order, promise_order;
    prove overlap using quorums;
    prove safe_latest using ids, routing, proposals, acceptor_order, overlap, collected, safe_highest;
    prove safe_promises using ids, routing, acceptor_order, safe_latest;
    prove safe_highest using routing, collected, safe_promises;
    prove choices using ids, routing, recorded;
    prove unique_chosen_value using ids, routing, recorded, proposals, overlap, collected, safe_highest,
        choices;
    prove learners_agree using unique_chosen_value;
    prove default using system_config, routing;
}
